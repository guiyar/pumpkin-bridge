#![feature(slice_pattern)]
#![feature(string_into_chars)]
// fuck this warning.
// sure the language doesn't need the parens, but this isn't codegolf. i need legible code
#![allow(unused_parens)]

mod handshake;
mod settings;
mod translator;
mod utils;

mod c2s;
mod s2c;
mod state;

use anyhow::{Context, Result};
use azalea::protocol::address::ServerAddr;
use log::*;
use luanti_protocol::{LuantiConnection, services::socket::LuantiSocket};

use clap::Arg;
use config::Config;
use std::fs::File;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::str::FromStr;

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::init();
    let settings: Config = load_config()?;
    start_client_handler(settings).await
}

async fn start_client_handler(settings: Config) -> Result<()> {
    let texture_resolution = settings::texture_resolution(&settings)?;
    let upstream = parse_upstream(
        &settings
            .get_string("net.mc_server")
            .context("Reading net.mc_server")?,
    )?;
    // Create a luanti server
    let mt_addr: IpAddr = match settings
        .get("net.local_only")
        .context("Reading net.local_only")?
    {
        true => Ipv4Addr::new(127, 0, 0, 1),
        false => Ipv4Addr::new(0, 0, 0, 0),
    }
    .into();
    let mt_port = settings
        .get::<u16>("net.luanti_port")
        .ok()
        .filter(|port| *port > 0)
        .unwrap_or_else(|| {
            eprintln!("net.luanti_port must be in 1..=65535");
            std::process::exit(2);
        });
    let address = SocketAddr::new(mt_addr, mt_port);
    let mut listener = LuantiSocket::new(address, true)
        .await
        .with_context(|| format!("Binding Luanti listener on {address}"))?;
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let shutdown = async {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = terminate.recv() => {},
        }
    };
    tokio::pin!(shutdown);
    loop {
        println!("Waiting for client to connect...");
        let peer = tokio::select! {
            _ = &mut shutdown => break,
            peer = listener.accept() => peer.context("Luanti listener stopped")?,
        };
        let mut conn = LuantiConnection::new(peer);
        let local = tokio::task::LocalSet::new();
        let cancelled = local
            .run_until(async {
                let mut upstream_session = handshake::UpstreamSession::default();
                let cancelled = tokio::select! {
                    _ = &mut shutdown => true,
                    result = translator::client_handler(
                        &mut conn, settings.clone(), upstream.clone(), texture_resolution, &mut upstream_session,
                    ) => {
                        if let Err(error) = result { warn!("{error:#}"); }
                        false
                    },
                };
                let ((), upstream) = tokio::join!(
                    close_downstream(&mut conn, cancelled),
                    upstream_session.close()
                );
                if let Err(error) = upstream {
                    warn!("Session cleanup: {error:#}");
                }
                cancelled
            })
            .await;
        drop(local);
        drop(conn);
        info!("Session ended");
        if cancelled {
            // The protocol library owns detached socket and peer tasks. Keep
            // the socket running while the dropped controller closes its peer.
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            break;
        }
    }
    Ok(())
}

async fn close_downstream(conn: &mut LuantiConnection, shutdown: bool) {
    use luanti_protocol::commands::server_to_client::AccessDeniedCode;
    use std::time::Duration;

    let reason = if shutdown {
        AccessDeniedCode::Shutdown(String::new(), false)
    } else {
        AccessDeniedCode::CustomString("Bridge session ended".into())
    };
    if conn
        .send_access_denied(reason, String::new(), false)
        .is_ok()
    {
        // Keep the receiver and listener alive while the peer answers the
        // denial with a disconnect. Ignore any packets already in flight.
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while conn.recv().await.is_ok() {}
        })
        .await;
    }
}

fn parse_upstream(value: &str) -> Result<ServerAddr> {
    if let Ok(address) = SocketAddr::from_str(value) {
        anyhow::ensure!(address.port() != 0, "Invalid net.mc_server port");
        return Ok(address.into());
    }
    if let Ok(ip) = value
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        && (value.starts_with('[') == value.ends_with(']'))
    {
        return Ok(SocketAddr::new(ip, 25565).into());
    }
    let (host, port) = match value.split_once(':') {
        Some((host, port)) => (
            host,
            port.parse::<u16>().context("Invalid net.mc_server port")?,
        ),
        None => (value, 25565),
    };
    anyhow::ensure!(
        port != 0
            && host.trim_end_matches('.').split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && label.as_bytes()[0].is_ascii_alphanumeric()
                    && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                    && label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
            && host.len() <= 254,
        "Invalid net.mc_server hostname or port"
    );
    Ok(ServerAddr {
        host: host.into(),
        port,
    })
}

fn load_config() -> Result<Config> {
    let command_line_matches = clap::Command::new("pumpkinbridge")
        .version("0.1.0")
        .about("Proxy between a Luanti protocol 52 client and a Minecraft Java 26.3 server")
        .arg(
            Arg::new("config")
                .long("config")
                .value_parser(clap::value_parser!(PathBuf))
                .value_hint(clap::ValueHint::FilePath)
                .help("Read settings from this TOML file"),
        )
        .arg(
            Arg::new("server")
                .short('s')
                .long("server")
                .value_name("HOST[:PORT]")
                .help("Minecraft hostname or IP address with optional port")
                .value_hint(clap::ValueHint::Other),
        )
        .arg(
            Arg::new("port")
                .short('p')
                .long("port")
                .value_name("LUANTI PORT")
                .help("Port to listen on for a luanti client")
                .value_parser(clap::value_parser!(u16).range(1..))
                .value_hint(clap::ValueHint::Other),
        )
        .arg(
            Arg::new("local")
                .long("local-only")
                .help("Make the proxy accessible only over the local loopback address")
                .value_name("LOCAL-ONLY")
                .value_parser(clap::builder::BoolishValueParser::new())
                .value_hint(clap::ValueHint::Other),
        )
        .arg(
            Arg::new("account")
                .long("account")
                .value_name("E-MAIL")
                .help("If set, use that microsoft account. Overrides address set in config file.")
                .value_hint(clap::ValueHint::EmailAddress),
        )
        .get_matches();
    let config_path = dirs::config_dir().context("Missing configuration directory")?;
    let explicit_path = command_line_matches.get_one::<PathBuf>("config");
    let config_file_path = explicit_path
        .cloned()
        .unwrap_or_else(|| config_path.join("bridgetest.toml"));
    info!("Using config file at {:?}", config_file_path);
    if explicit_path.is_none() && !Path::new(config_file_path.as_path()).exists() {
        // Create config and set defaults
        warn!(
            "Config file not found, writing defaults ({:?})",
            config_file_path
        );
        std::fs::create_dir_all(&config_path).with_context(|| {
            format!("Creating configuration directory {}", config_path.display())
        })?;
        let mut data_file = File::create(config_file_path.as_path())
            .with_context(|| format!("Creating {}", config_file_path.display()))?;
        data_file
            .write_all(settings::CONF_FALLBACK.as_bytes())
            .with_context(|| format!("Writing defaults to {}", config_file_path.display()))?;
    }
    let mut builder = Config::builder()
        .add_source(config::File::from_str(
            settings::CONF_FALLBACK,
            config::FileFormat::Toml,
        ))
        .add_source(config::File::from(config_file_path.clone()));
    if let Some(server) = command_line_matches.get_one::<String>("server") {
        builder = builder.set_override("net.mc_server", server.clone())?
    }
    // use i64 here for compat with the toml file
    if let Some(port) = command_line_matches.get_one::<u16>("port") {
        builder = builder.set_override("net.luanti_port", i64::from(*port))?
    }
    if let Some(local) = command_line_matches.get_one::<bool>("local") {
        builder = builder.set_override("net.local_only", *local)?
    }
    if let Some(email) = command_line_matches.get_one::<String>("account") {
        builder = builder.set_override("auth.online_mode", true)?;
        builder = builder.set_override("auth.microsoft_email", email.clone())?
    }
    builder
        .build()
        .with_context(|| format!("Loading configuration {}", config_file_path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_address_requires_ip_and_port() {
        assert!(parse_upstream("127.0.0.1:25565").is_ok());
        assert_eq!(parse_upstream("localhost").unwrap().port, 25565);
        assert_eq!(parse_upstream("[::1]:25566").unwrap().port, 25566);
        let error = parse_upstream("localhost:0").unwrap_err();
        assert!(error.to_string().contains("net.mc_server"));
    }
}
