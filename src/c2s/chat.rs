use azalea::Client;
use log::*;
use luanti_protocol::commands::client_to_server::TSChatMessageSpec;

pub fn send_message(mc_client: &Client, spec: TSChatMessageSpec) {
    debug!("Forwarding chat message sent by client");
    let TSChatMessageSpec { message } = spec;
    mc_client.chat(&message);
}
