use crate::utils;
use azalea::Client;
use azalea::account::Account;
use azalea::events::Event;
use azalea::protocol::packets::game::ClientboundGamePacket;
use azalea::protocol::packets::game::c_update_recipes::ClientboundUpdateRecipes;
use config::Config;
use glam::Vec3 as v3f;
use log::*;
use luanti_protocol::LuantiConnection;
use luanti_protocol::commands::CommandProperties;
use luanti_protocol::commands::{client_to_server, client_to_server::ToServerCommand};
use luanti_protocol::commands::{server_to_client, server_to_client::ToClientCommand};
use luanti_protocol::types;
use std::net::SocketAddr;
use tokio::sync::mpsc::UnboundedReceiver;

const LUANTI_PROTOCOL: u16 = 52;
const MAP_FORMAT: u8 = 29;

fn supports_wire_format(init: &client_to_server::InitSpec) -> bool {
    init.serialization_ver_max >= MAP_FORMAT
        && (init.min_net_proto_version..=init.max_net_proto_version).contains(&LUANTI_PROTOCOL)
}

pub async fn handshake(
    luanti_conn: &mut LuantiConnection,
    settings: &Config,
) -> Result<
    (
        azalea::Client,
        UnboundedReceiver<azalea::Event>,
        String,
        Vec<ClientboundUpdateRecipes>,
    ),
    Box<dyn std::error::Error>,
> {
    let init_command = loop {
        match luanti_conn.recv().await? {
            ToServerCommand::Init(init) => break init,
            command => debug!("Ignoring {} before Init", command.command_name()),
        }
    };
    if !supports_wire_format(&init_command) {
        luanti_conn.send_access_denied(
            server_to_client::AccessDeniedCode::WrongVersion,
            String::new(),
            false,
        )?;
        return Err("client does not offer Luanti protocol 52 with map format 29".into());
    }

    let mut player_name = init_command.user_name.clone();

    if player_name == "random" {
        if settings.get_bool("auth.allow_random_user").unwrap()
            && !settings.get_bool("auth.online_mode").unwrap()
        {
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
            _ => return Err("expected FirstSrp from Luanti".into()),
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
        return Err("expected Init2 from Luanti".into());
    }
    info!("Connecting to Minecraft server");

    let mc_server_addr: SocketAddr = settings
        .get_string("net.mc_server")
        .unwrap()
        .parse()
        .unwrap();
    let mc_account: Account = match settings.get_bool("auth.online_mode").unwrap() {
        true => {
            let email = settings.get_string("auth.microsoft_email").unwrap();
            if !email.contains('@') {
                return Err("configure a Microsoft account email for online mode".into());
            }
            Account::microsoft(&email)
                .await
                .map_err(|_| "Microsoft authentication failed")?
        }
        false => Account::offline(player_name.as_str()),
    };

    // to_string needed, someohe had the bright idea a minecraft library should implement its own Address type
    let (client, mut mc_conn) = Client::join(mc_account, mc_server_addr.to_string())
        .await
        .map_err(|error| format!("Minecraft login failed: {error}"))?;

    debug!("Awaiting S2C Login confirmation...");
    // race condition: azalea sends Event::Login from a different system than the packet events
    // so we need to be ready to capture this as early as possible (right after Client::join)
    let mut early_recipes = Vec::new();
    loop {
        let t = mc_conn.recv().await;
        let command = t.ok_or("Minecraft connection ended before login")?;
        match command {
            // Recieved login packet from minecraft server
            Event::Login => break,
            Event::Disconnect(_) => return Err("Minecraft disconnected before login".into()),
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
        assert!(supports_wire_format(&init));
        init.max_net_proto_version = 51;
        assert!(!supports_wire_format(&init));
        init.max_net_proto_version = 54;
        init.min_net_proto_version = 53;
        assert!(!supports_wire_format(&init));
        init.min_net_proto_version = 52;
        init.serialization_ver_max = 28;
        assert!(!supports_wire_format(&init));
    }
}
