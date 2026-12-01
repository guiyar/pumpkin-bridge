use crate::utils;
use azalea::Client;
use azalea::account::Account;
use azalea::events::Event;
use azalea::protocol::address::{ResolvedAddr, ServerAddr};
use azalea::protocol::packets::game::ClientboundGamePacket;
use azalea::protocol::packets::game::c_update_recipes::ClientboundUpdateRecipes;
use bevy_ecs::prelude::{IntoScheduleConfigs, Query, With};
use config::Config;
use glam::Vec3 as v3f;
use log::*;
use luanti_protocol::LuantiConnection;
use luanti_protocol::commands::CommandProperties;
use luanti_protocol::commands::{client_to_server, client_to_server::ToServerCommand};
use luanti_protocol::commands::{server_to_client, server_to_client::ToClientCommand};
use luanti_protocol::types;
use tokio::sync::mpsc::UnboundedReceiver;

const LUANTI_PROTOCOL: u16 = 52;
const MAP_FORMAT: u8 = 29;

fn check_wire_format(init: &client_to_server::InitSpec) -> Result<(), HandshakeError> {
    if init.serialization_ver_max >= MAP_FORMAT
        && (init.min_net_proto_version..=init.max_net_proto_version).contains(&LUANTI_PROTOCOL)
    {
        Ok(())
    } else {
        Err(HandshakeError::UnsupportedVersion)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HandshakeError {
    #[error("client does not offer Luanti protocol 52 with map format 29")]
    UnsupportedVersion,
    #[error("expected {0} from Luanti")]
    UnexpectedPacket(&'static str),
    #[error("Luanti handshake transport failed")]
    Transport(#[from] anyhow::Error),
    #[error("invalid authentication configuration")]
    AuthConfig(#[from] config::ConfigError),
    #[error("configure a Microsoft account email for online mode")]
    MissingAccount,
    #[error("Microsoft authentication failed")]
    Authentication,
    #[error("resolving the Minecraft hostname failed")]
    Resolve(#[from] std::io::Error),
    #[error("Azalea game tick schedule is missing")]
    MissingGameTick,
    #[error("Minecraft connection ended before login")]
    UpstreamClosed,
    #[error("Minecraft disconnected before login")]
    UpstreamDisconnected,
}

#[derive(Default)]
pub struct UpstreamSession {
    client: Option<Client>,
    runner: Option<tokio::sync::oneshot::Receiver<bevy_app::AppExit>>,
}

impl UpstreamSession {
    pub async fn close(&mut self) -> anyhow::Result<()> {
        use anyhow::Context;
        if let Some(client) = self.client.take() {
            client.disconnect();
            client.exit();
            if let Some(runner) = self.runner.take() {
                tokio::time::timeout(std::time::Duration::from_secs(5), runner)
                    .await
                    .context("Stopping the Minecraft session timed out")?
                    .context("Minecraft runner stopped unexpectedly")?;
            }
        }
        Ok(())
    }
}

pub async fn handshake(
    luanti_conn: &mut LuantiConnection,
    settings: &Config,
    mc_server_addr: ServerAddr,
    session: &mut UpstreamSession,
) -> Result<
    (
        azalea::Client,
        UnboundedReceiver<azalea::Event>,
        String,
        Vec<ClientboundUpdateRecipes>,
    ),
    HandshakeError,
> {
    let init_command = loop {
        match luanti_conn.recv().await? {
            ToServerCommand::Init(init) => break init,
            command => debug!("Ignoring {} before Init", command.command_name()),
        }
    };
    if let Err(error) = check_wire_format(&init_command) {
        luanti_conn.send_access_denied(
            server_to_client::AccessDeniedCode::WrongVersion,
            String::new(),
            false,
        )?;
        return Err(error);
    }

    let mut player_name = init_command.user_name.clone();

    if player_name == "random" {
        if settings.get_bool("auth.allow_random_user")? && !settings.get_bool("auth.online_mode")? {
            player_name = utils::get_random_username();
            info!("Using random username: {}", player_name);
        } else {
            warn!("Using literal username \"random\", random usernames are disabled!");
        }
    }

    // Send S->C Hello
    let hello_command = ToClientCommand::Hello(Box::new(server_to_client::HelloSpec {
        serialization_version: MAP_FORMAT,
        compression_mode: 1,
        protocol_version: LUANTI_PROTOCOL,
        auth_mechs: types::AuthMechsBitset {
            legacy_password: false,
            srp: false,
            first_srp: true,
        },
        username_legacy: init_command.user_name.clone(),
    }));
    debug!("Sending S2C Hello");
    luanti_conn.send(hello_command)?;
    loop {
        match luanti_conn.recv().await? {
            ToServerCommand::FirstSrp(_) => break,
            ToServerCommand::Init(_) => continue,
            _ => return Err(HandshakeError::UnexpectedPacket("FirstSrp")),
        }
    }
    // Send S->C AuthAccept
    let auth_accept_command =
        ToClientCommand::AuthAccept(Box::new(server_to_client::AuthAcceptSpec {
            player_pos: v3f {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            map_seed: 0,
            recommended_send_interval: 0.1,
            sudo_auth_methods: 0,
        }));
    debug!("Sending S2C AuthAccept");
    luanti_conn.send(auth_accept_command)?;
    if !matches!(luanti_conn.recv().await?, ToServerCommand::Init2(_)) {
        return Err(HandshakeError::UnexpectedPacket("Init2"));
    }
    info!("Connecting to Minecraft server");

    let mc_account: Account = match settings.get_bool("auth.online_mode")? {
        true => {
            let email = settings.get_string("auth.microsoft_email")?;
            if !email.contains('@') {
                return Err(HandshakeError::MissingAccount);
            }
            Account::microsoft(&email)
                .await
                .map_err(|_| HandshakeError::Authentication)?
        }
        false => Account::offline(player_name.as_str()),
    };

    let addresses =
        tokio::net::lookup_host((mc_server_addr.host.as_str(), mc_server_addr.port)).await?;
    let socket = addresses
        .min_by_key(|addr| addr.is_ipv6())
        .ok_or_else(|| std::io::Error::other("hostname resolved to no usable address"))?;
    let address = ResolvedAddr {
        server: mc_server_addr,
        socket,
    };
    let (send, mut mc_conn) = tokio::sync::mpsc::unbounded_channel();
    let (options, runner) =
        azalea::StartClientOpts::new_with_appexit_rx(mc_account, address, Some(send));
    session.runner = Some(runner);
    // Azalea keeps HasClientLoaded across teleports. Pausing its existing
    // physics systems in missing chunks prevents it from sending a fall to
    // Pumpkin before collision data arrives.
    options
        .ecs_lock
        .write()
        .try_schedule_scope(azalea::core::tick::GameTick, |_, schedule| {
            schedule.configure_sets(
                azalea::physics::PhysicsSystems
                    .after(azalea::entity::update_in_loaded_chunk)
                    .run_if(
                        |players: Query<
                            (),
                            (
                                With<azalea::entity::LocalEntity>,
                                With<azalea::entity::InLoadedChunk>,
                            ),
                        >| { !players.is_empty() },
                    ),
            );
        })
        .map_err(|_| HandshakeError::MissingGameTick)?;

    let client = Client::start_client(options).await;
    session.client = Some(client.clone());

    debug!("Awaiting S2C Login confirmation...");
    // A session may already be in its world before we observe Event::Login.
    let mut early_recipes = Vec::new();
    while client
        .query_self::<&azalea::world::WorldName, _>(|_| ())
        .is_err()
    {
        let t = mc_conn.recv().await;
        let command = t.ok_or(HandshakeError::UpstreamClosed)?;
        match command {
            // Recieved login packet from minecraft server
            Event::Login => break,
            Event::Disconnect(_) => return Err(HandshakeError::UpstreamDisconnected),
            Event::Packet(ref packet) => {
                if let ClientboundGamePacket::UpdateRecipes(recipes) = &**packet {
                    early_recipes.push(recipes.clone());
                } else {
                    warn!(
                        "Dropping unexpected S2C packet! Got clientbound \"{}\", expected \"Init\"",
                        utils::mc_packet_name(&command)
                    )
                }
            }
            _ => warn!(
                "Dropping unexpected S2C packet! Got clientbound \"{}\", expected \"Init\"",
                utils::mc_packet_name(&command)
            ),
        }
    }

    Ok((client, mc_conn, init_command.user_name, early_recipes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_protocol_52_and_map_format_29() {
        let mut init = client_to_server::InitSpec {
            serialization_ver_max: 29,
            supp_compr_modes: 0,
            min_net_proto_version: 37,
            max_net_proto_version: 52,
            user_name: "Test".into(),
        };
        assert!(check_wire_format(&init).is_ok());
        init.max_net_proto_version = 51;
        assert!(matches!(
            check_wire_format(&init),
            Err(HandshakeError::UnsupportedVersion)
        ));
        init.max_net_proto_version = 54;
        init.min_net_proto_version = 53;
        assert!(matches!(
            check_wire_format(&init),
            Err(HandshakeError::UnsupportedVersion)
        ));
        init.min_net_proto_version = 52;
        init.serialization_ver_max = 28;
        assert!(matches!(
            check_wire_format(&init),
            Err(HandshakeError::UnsupportedVersion)
        ));
    }
    #[test]
    fn authentication_diagnostic_has_no_provider_details() {
        let error =
            anyhow::Error::new(HandshakeError::Authentication).context("Session setup failed");
        assert_eq!(
            format!("{error:#}"),
            "Session setup failed: Microsoft authentication failed"
        );
    }
}
