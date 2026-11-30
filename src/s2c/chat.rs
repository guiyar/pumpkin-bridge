use azalea::registry::Holder;
use log::*;
use luanti_protocol::LuantiConnection;
use luanti_protocol::commands::server_to_client;
use luanti_protocol::commands::server_to_client::ToClientCommand;

use azalea::client_chat::ChatPacket;
use azalea_language;

use azalea::protocol::packets::game::c_sound::ClientboundSound;

use crate::state;
use std::time::Instant;

pub async fn send_message(conn: &mut LuantiConnection, message: ChatPacket) {
    let text = chat_text(&message);
    if text.is_empty() {
        return;
    }
    let chat_packet =
        ToClientCommand::TCChatMessage(Box::new(server_to_client::TCChatMessageSpec {
            version: 1,               // idk what this or message_type do
            message_type: 1,          // but it works, dont touch it
            sender: String::from(""), // already in message
            message: text,
            timestamp: chrono::Utc::now().timestamp().try_into().unwrap_or(0),
        }));
    conn.send(chat_packet).unwrap();
}

fn chat_text(message: &ChatPacket) -> String {
    let text = message.message().to_string();
    if !text.is_empty() {
        return text;
    }
    // A server can provide a chat type without a decoration translation.
    let (sender, content) = message.split_sender_and_content();
    match sender {
        Some(sender) if !sender.is_empty() => format!("<{sender}> {content}"),
        _ => content,
    }
}

#[cfg(test)]
#[test]
fn chat_without_decoration_keeps_sender_and_content() {
    use azalea::protocol::packets::game::c_disguised_chat::ClientboundDisguisedChat;
    use azalea::protocol::packets::game::c_player_chat::ChatTypeBound;
    use azalea::registry::data::ChatKind;
    use std::sync::Arc;

    let message = ChatPacket::Disguised(Arc::new(ClientboundDisguisedChat {
        message: "hello".into(),
        chat_type: ChatTypeBound {
            chat_type: Holder::Reference(ChatKind::from(azalea::Identifier::new("test:plain"))),
            name: "BridgeSmoke".into(),
            target_name: None,
        },
    }));
    assert_eq!(chat_text(&message), "<BridgeSmoke> hello");
}

// can't figure out how to get "actual" subtitles, so these are just the audio keys mapped to subtitle keys
pub fn show_sound(packet_data: &ClientboundSound, chat_state: &mut state::ChatState) {
    let ClientboundSound {
        sound,
        source: _,
        x: _,
        y: _,
        z: _,
        volume: _,
        pitch: _,
        seed: _,
    } = packet_data;
    trace!("[Minetest] New Subtitle: {:?}", sound);
    let key = match sound {
        Holder::Reference(sound_ref) => sound_ref.to_string().replace("minecraft:", "subtitles."),
        Holder::Direct(_) => {
            // shouldn't happen on vanilla server i think
            String::from("custom sound (unsupported)")
        }
    };

    let Some(subtitle_str) = azalea_language::get(&key) else {
        trace!("Did not find subtitle in azalea_language, using key as value!");
        chat_state.subtitles.push((key, Instant::now()));
        return;
    };
    chat_state
        .subtitles
        .push((String::from(subtitle_str), Instant::now()));
}
