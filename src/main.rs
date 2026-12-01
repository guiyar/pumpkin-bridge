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
use log::*;
use luanti_protocol::LuantiServer;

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
    info!("Creating Luanti server ({}:{})...", mt_addr, mt_port);
    let mut mt_server = LuantiServer::new(SocketAddr::new(mt_addr, mt_port));

    // Wait for a client to join
    // also print some relevant info before that
    println!(
        "Luanti server listening ({}:{}), will proxy to Minecraft ({})",
        mt_addr, mt_port, upstream
    );
    println!("Waiting for client to connect...");
    tokio::select! {
        conn = mt_server.accept() => {
            println!("Client connected ({})", conn.remote_addr());
            // prevent tokio::spawn_local panicking by using a local set
            // first panic is in handshake, but just wrap the entire azalea-using part to be safe
            let local = tokio::task::LocalSet::new();
            local
                .run_until(async {
                    if let Err(error) = translator::client_handler(mt_server, conn, settings, upstream).await {
                        warn!("{error:#}");
                    }
                })
                .await;

            // The infinite loop of the client handler has returned, presumably due to a disconnect.
            // exit after this.
            debug!("Client Handler returned, exiting.");
        }
    }
    Ok(())
}

fn parse_upstream(value: &str) -> Result<SocketAddr> {
    SocketAddr::from_str(value).context("Invalid net.mc_server, expected IP:port")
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
                .value_name("SERVER IP:PORT")
                .help("IP address and port (as IP:port) of the minecraft server")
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
        let error = parse_upstream("localhost").unwrap_err();
        assert!(error.to_string().contains("net.mc_server"));
    }
}
