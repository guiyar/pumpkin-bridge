use crate::c2s;
use crate::handshake;
use crate::s2c;
use crate::state;
use crate::state::world::Dimensions;
use anyhow::{Context, Result};
use azalea::protocol::address::ServerAddr;
use azalea::protocol::packets::game::ClientboundGamePacket;

use azalea::world::WorldName;
use luanti_protocol::LuantiConnection;
use luanti_protocol::commands::CommandProperties;
use luanti_protocol::commands::client_to_server::ToServerCommand;
use luanti_protocol::peer::PeerError;

use config::Config;
use log::*;
use std::time::Duration;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::IntervalStream;

pub async fn client_handler(
    luanti_conn: &mut LuantiConnection,
    settings: Config,
    upstream: ServerAddr,
    texture_resolution: crate::settings::TextureResolution,
    session: &mut handshake::UpstreamSession,
) -> Result<()> {
    // initialize global state
    let mut proxy_state = state::ProxyState::default();
    proxy_state.media.item_texture_map = s2c::media::load_item_mappings();
    proxy_state.media.nodebox_lookup = s2c::media::load_nodeboxes();
    proxy_state.media.block_texture_map =
        s2c::media::load_block_mappings(&proxy_state.media.nodebox_lookup);
    proxy_state.media.block_info = s2c::media::load_block_info();

    /*
     * The first few packets (handshake) are outside the main loop, because
     * at this point the minecraft client isn't initialized yet.
     */
    let (mut mc_client, mc_conn, player_name, early_recipes) = tokio::time::timeout(
        Duration::from_secs(120),
        handshake::handshake(luanti_conn, &settings, upstream, session),
    )
    .await
    .context("Session setup timed out")?
    .context("Session setup failed")?;
    #[cfg(feature = "profiling")]
    let trace_resources = std::env::var_os("PUMPKINBRIDGE_RUNTIME_TRACE").is_some();
    #[cfg(feature = "profiling")]
    let prioritize_chat =
        !trace_resources || std::env::var_os("PUMPKINBRIDGE_TRACE_ORDERED_CHAT").is_none();
    #[cfg(feature = "profiling")]
    let queued_terrain = std::rc::Rc::new(std::cell::Cell::new(0));
    let (mut mc_conn, mut chat_conn, mut upstream_failure) = relay_events(
        mc_conn,
        #[cfg(feature = "profiling")]
        trace_resources,
        #[cfg(feature = "profiling")]
        prioritize_chat,
        #[cfg(not(feature = "profiling"))]
        true,
        #[cfg(feature = "profiling")]
        queued_terrain.clone(),
    );
    for recipes in &early_recipes {
        s2c::containers::update_recipes(recipes, &mut proxy_state.inventory);
    }
    let media = tokio::task::spawn_blocking(s2c::media::MediaCatalog::load)
        .await
        .context("Joining media catalog task")?
        .context("Loading media catalog")?;
    luanti_conn
        .send(media.announcement())
        .context("Announcing media to Luanti")?;

    s2c::defs::register_items(luanti_conn, &proxy_state.media).await;
    s2c::defs::register_nodes(luanti_conn, &mut proxy_state.media, texture_resolution).await;
    s2c::defs::register_rules(luanti_conn);

    info!("Awaiting C2S ClientReady");
    let ready_deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let command = tokio::select! {
            failure = &mut upstream_failure => return Err(relay_failure(failure)),
            command = tokio::time::timeout_at(ready_deadline, luanti_conn.recv()) => {
                command.context("Timed out waiting for Luanti ClientReady")?
                    .context("Luanti connection ended before ClientReady")?
            }
        };
        match command {
            ToServerCommand::RequestMedia(packet) => {
                for bunch in media.response(*packet) {
                    luanti_conn
                        .send(bunch)
                        .context("Sending requested media to Luanti")?;
                }
            }
            ToServerCommand::ClientReady(_) => {
                debug!("Got C2S ClientReady");
                break;
            }
            _ => warn!(
                "Dropping unexpected C2S packet! Got serverbound \"{}\", expected \"ClientReady\"",
                command.command_name()
            ),
        }
    }

    s2c::defs::register_misc_late(luanti_conn);
    s2c::entities::add_entity(
        s2c::entities::EAddType::Player(player_name),
        luanti_conn,
        &mut proxy_state.entities,
        &mc_client,
        &proxy_state.media,
    )
    .await;
    // set dimension before parsing chunks
    let worldname = mc_client
        .query_self::<&WorldName, _>(|r| r.0.clone())
        .context("Reading Minecraft world during session setup")?;
    proxy_state.player.world_name = Some(WorldName(worldname.clone()));
    proxy_state.player.current_dimension = match worldname.path() {
        "the_end" => Dimensions::End,
        "overworld" => Dimensions::Overworld,
        "the_nether" => Dimensions::Nether,
        _ => {
            warn!("Got unknown dimension: {:?}", worldname.path());
            Dimensions::Custom
        }
    };
    /*
     * Main Loop.
     * At this point, both the luanti client and the minecraft server
     * are connected.
     * luanti_conn refers to the connection to the luanti client
     * mc_client and mc_conn refer to the minecraft client and a event receiver
     * we also run a tick function every 50ms
     */
    let mut stream = IntervalStream::new(tokio::time::interval(Duration::from_millis(50)));
    let mut acknowledged_mapblock = false;
    #[cfg(feature = "profiling")]
    let mut resource_sample = trace_resources.then(std::time::Instant::now);
    #[cfg(feature = "profiling")]
    let mut timings = ResourceTimings::default();
    let mut hold = Some(tokio::time::Instant::now() + Duration::from_secs(30));
    let mut target = None;
    let mut awaiting_position = true;
    let mut pending_terrain = None;
    #[cfg(feature = "profiling")]
    let mut credit_wait = None;
    let mut last_ack_progress = tokio::time::Instant::now();
    loop {
        let window_open =
            proxy_state.light.delivery.outstanding() < state::world::STREAMING_MAPBLOCK_WINDOW;
        let terrain_pending = pending_terrain.is_some();
        #[cfg(feature = "profiling")]
        if trace_resources {
            if terrain_pending && !window_open {
                credit_wait.get_or_insert_with(std::time::Instant::now);
            } else if let Some(started) = credit_wait.take() {
                timings.credit_wait.record(started.elapsed());
            }
        }
        if !terrain_pending || window_open {
            last_ack_progress = tokio::time::Instant::now();
        }
        tokio::select! {
            failure = &mut upstream_failure => return Err(relay_failure(failure)),
            // recieve data over the LuantiConnection
            t = luanti_conn.recv() => {
                // Check if the client disconnected
                let command = match t {
                    Ok(command) => command,
                    Err(err) => {
                        let show_err = if let Some(err) = err.downcast_ref::<PeerError>() {
                            !matches!(err, PeerError::PeerSentDisconnect)
                        } else {
                            true
                        };
                        if show_err {
                            error!("Client Disconnected: {:?}", err);
                        } else {
                            println!("Client Disconnected");
                        }
                        // Exit the client handler on client disconnect
                        break;
                    }
                };
                if !acknowledged_mapblock
                    && let ToServerCommand::GotBlocks(blocks) = &command
                    && !blocks.blocks.is_empty()
                {
                    debug!("Luanti acknowledged a MapBlock");
                    acknowledged_mapblock = true;
                }
                match &command {
                    ToServerCommand::GotBlocks(packet) => {
                        let before = proxy_state.light.delivery.outstanding();
                        for block in &packet.blocks { proxy_state.light.delivery.acknowledge(state::world::LuantiMapBlockPos::from_packet(*block)); }
                        if proxy_state.light.delivery.outstanding() < before {
                            last_ack_progress = tokio::time::Instant::now();
                        }
                    }
                    ToServerCommand::Deletedblocks(packet) => {
                        for block in &packet.blocks {
                            let pos = state::world::LuantiMapBlockPos::from_packet(*block);
                            proxy_state.light.delivery.invalidate(pos);
                            let section = pos.minecraft_section();
                            proxy_state.light.remove_section(section);
                            s2c::particles::delete_spawners(luanti_conn, proxy_state.particles.take_section(section));
                        }
                    }
                    ToServerCommand::Playerpos(_) | ToServerCommand::Interact(_) | ToServerCommand::Damage(_)
                        if hold.is_some() => continue,
                    _ => {}
                }
                #[cfg(feature = "profiling")]
                let started = (trace_resources && matches!(command,
                    ToServerCommand::Playerpos(_) | ToServerCommand::TSChatMessage(_)
                )).then(std::time::Instant::now);
                c2s::process(command, luanti_conn, &mut mc_client, &mut proxy_state).await;
                #[cfg(feature = "profiling")]
                if let Some(started) = started {
                    timings.control.record(started.elapsed());
                }
            },
            Some(relayed) = chat_conn.recv() => {
                #[cfg(feature = "profiling")]
                if let Some((queued_at, depth, _)) = relayed.timing {
                    timings.chat_queue.record(queued_at.elapsed());
                    timings.upstream_depth = timings.upstream_depth.max(depth);
                }
                #[cfg(feature = "profiling")]
                let started = trace_resources.then(std::time::Instant::now);
                s2c::process(relayed.event, luanti_conn, &mut mc_client, &mut proxy_state).await;
                #[cfg(feature = "profiling")]
                if let Some(started) = started {
                    timings.chat_dispatch.record(started.elapsed());
                }
            },
            t = mc_conn.recv(), if !terrain_pending => {
                let Some(relayed) = t else {
                    info!("Minecraft connection closed");
                    break;
                };
                let event = relayed.event;
                #[cfg(feature = "profiling")]
                let is_chat = matches!(event, azalea::Event::Chat(_));
                #[cfg(feature = "profiling")]
                if let Some((queued_at, depth, terrain_bytes)) = relayed.timing {
                    queued_terrain.set(queued_terrain.get() - terrain_bytes);
                    timings.upstream_depth = timings.upstream_depth.max(depth);
                    if is_chat {
                        timings.chat_queue.record(queued_at.elapsed());
                    } else {
                        timings.queue.record(queued_at.elapsed());
                    }
                }
                if matches!(event, azalea::events::Event::Disconnect(_)) {
                    info!("Minecraft disconnected");
                    break;
                }
                if let azalea::events::Event::Packet(packet) = &event {
                    if let ClientboundGamePacket::LevelChunkWithLight(chunk) = &**packet {
                        #[cfg(feature = "profiling")]
                        let started = trace_resources.then(std::time::Instant::now);
                        pending_terrain = s2c::world::prepare_level_chunk(
                            chunk, &mc_client, proxy_state.player.current_dimension,
                        ).map(PendingTerrain::Column);
                        #[cfg(feature = "profiling")]
                        if let Some(started) = started {
                            timings.chunk_prepare.record(started.elapsed());
                        }
                        continue;
                    }
                    if let ClientboundGamePacket::LightUpdate(packet) = &**packet {
                        pending_terrain = s2c::world::prepare_light_update(
                            packet, &mc_client, proxy_state.player.current_dimension, &mut proxy_state.light,
                        ).map(PendingTerrain::Light);
                        continue;
                    }
                    if matches!(&**packet, ClientboundGamePacket::SectionBlocksUpdate(_)) {
                        pending_terrain = Some(PendingTerrain::Section(packet.clone()));
                        continue;
                    }
                    if let ClientboundGamePacket::ForgetLevelChunk(packet) = &**packet
                        && let Some(pos) = state::world::checked_mapblock(packet.pos.x, 0, packet.pos.z)
                    {
                        proxy_state.light.delivery.forget_column(pos.into_packet().x, pos.into_packet().z);
                        let section = pos.minecraft_section();
                        proxy_state.light.forget_column(section.x, section.z);
                        s2c::particles::delete_spawners(luanti_conn, proxy_state.particles.take_column(section.x, section.z));
                    }
                    let respawn = matches!(&**packet, ClientboundGamePacket::Respawn(_));
                    let teleport = match &**packet {
                        ClientboundGamePacket::PlayerPosition(teleport) => Some(teleport),
                        _ => None,
                    };
                    if respawn || teleport.is_some() {
                        if hold.is_none() { luanti_conn.send(s2c::defs::held_movement())?; }
                        hold = Some(tokio::time::Instant::now() + Duration::from_secs(30));
                        awaiting_position = !respawn;
                        target = if respawn { None } else { s2c::player::authoritative_position(&mc_client, teleport) };
                        mc_client.walk(azalea::WalkDirection::None);
                        let _ = mc_client.set_jumping(false);
                        let _ = mc_client.set_crouching(false);
                        proxy_state.player.keys_pressed = 0;
                        proxy_state.player.is_sneaking = false;
                        if let ClientboundGamePacket::Respawn(packet) = &**packet
                            && s2c::player::update_dimension(packet, &mut proxy_state.player)
                        {
                            pending_terrain = Some(PendingTerrain::Reset(s2c::world::prepare_reset(
                                luanti_conn, &mut proxy_state.light, &mut proxy_state.particles,
                            )));
                        }
                    }
                }
                if matches!(event, azalea::events::Event::Spawn) && awaiting_position && target.is_none() {
                    target = s2c::player::authoritative_position(&mc_client, None);
                }
                #[cfg(feature = "profiling")]
                let started = (trace_resources && is_chat).then(std::time::Instant::now);
                s2c::process(event, luanti_conn, &mut mc_client, &mut proxy_state).await;
                #[cfg(feature = "profiling")]
                if let Some(started) = started {
                    timings.chat_dispatch.record(started.elapsed());
                }
            },
            _ = tokio::task::yield_now(), if terrain_pending && window_open => {
                #[cfg(feature = "profiling")]
                let started = trace_resources.then(std::time::Instant::now);
                if let Some(work) = pending_terrain.as_mut()
                    && work.send_next(luanti_conn, &mc_client, &mut proxy_state).await
                {
                    pending_terrain = None;
                }
                #[cfg(feature = "profiling")]
                if let Some(started) = started {
                    timings.terrain.record(started.elapsed());
                }
            },
            _ = tokio::time::sleep_until(last_ack_progress + Duration::from_secs(15)), if terrain_pending && !window_open => {
                anyhow::bail!("Luanti terrain acknowledgements stalled");
            },
            _ = stream.next() => {
                #[cfg(feature = "profiling")]
                if let Some(last) = resource_sample.as_mut()
                    && last.elapsed() >= Duration::from_secs(1)
                {
                    let (sections, payload_bytes) = proxy_state.light.usage();
                    info!("Resource sample: queue={} upstream_depth={} light_sections={sections} light_bytes={payload_bytes} queued_terrain_bytes={} resident_mapblocks={} ready_mapblocks={} outstanding_mapblocks={} active_spawners={}",
                        mc_conn.len() + chat_conn.len(), timings.upstream_depth, queued_terrain.get(),
                        proxy_state.light.delivery.resident_count(), proxy_state.light.delivery.ready_count(),
                        proxy_state.light.delivery.outstanding(), proxy_state.particles.active_count());
                    info!("Timing sample (ns): control={:?} relay_wait={:?} terrain_turn={:?} chat_queue={:?} chat_dispatch={:?} credit_wait={:?} chunk_prepare={:?}",
                        timings.control.bins, timings.queue.bins, timings.terrain.bins,
                        timings.chat_queue.bins, timings.chat_dispatch.bins, timings.credit_wait.bins, timings.chunk_prepare.bins);
                    *last = std::time::Instant::now();
                }
                if hold.is_none() {
                    s2c::tick(luanti_conn, &mut mc_client, &mut proxy_state).await;
                    c2s::tick(luanti_conn, &mut mc_client, &mut proxy_state).await;
                }
            }
        }
        if let Some(required) =
            terrain_requirement(hold, target.as_ref(), tokio::time::Instant::now())?
        {
            if pending_terrain.is_none()
                && window_open
                && !proxy_state.light.delivery.ready(&required)
            {
                s2c::world::resend_destination(
                    &required,
                    luanti_conn,
                    &mc_client,
                    &mut proxy_state,
                )
                .await;
            }
            if proxy_state.light.delivery.ready(&required)
                && let Some(position) = target.take()
            {
                s2c::player::release_position(position, luanti_conn, &mut proxy_state.player)?;
                hold = None;
                awaiting_position = false;
                debug!("Released player position after terrain acknowledgement");
            }
        }
    }
    Ok(())
}

enum PendingTerrain {
    Column(s2c::world::PendingChunk),
    Light(s2c::world::PendingLight),
    Reset(std::vec::IntoIter<state::LuantiMapBlockPos>),
    Section(std::sync::Arc<ClientboundGamePacket>),
}

impl PendingTerrain {
    async fn send_next(
        &mut self,
        conn: &mut LuantiConnection,
        client: &azalea::Client,
        proxy: &mut state::ProxyState,
    ) -> bool {
        match self {
            Self::Column(chunk) => chunk.send_next(conn, proxy).await,
            Self::Light(light) => light.send_next(conn, proxy).await,
            Self::Reset(positions) => {
                if let Some(pos) = positions.next() {
                    s2c::world::send_reset_block(pos, conn, &mut proxy.light);
                }
                positions.len() == 0
            }
            Self::Section(packet) => {
                if let ClientboundGamePacket::SectionBlocksUpdate(packet) = &**packet {
                    s2c::world::section_block_update(
                        packet,
                        conn,
                        &proxy.player,
                        client,
                        &mut proxy.light,
                        &proxy.media,
                        &mut proxy.particles,
                    )
                    .await;
                }
                true
            }
        }
    }
}

// Upper bounds in nanoseconds. The final bin holds all larger samples.
#[cfg(feature = "profiling")]
const TIMING_BOUNDS: [u128; 11] = [
    10_000,
    25_000,
    50_000,
    100_000,
    250_000,
    500_000,
    1_000_000,
    2_000_000,
    5_000_000,
    20_000_000,
    100_000_000,
];

#[cfg(feature = "profiling")]
#[derive(Default)]
struct TimingHistogram {
    bins: [u64; TIMING_BOUNDS.len() + 1],
}

#[cfg(feature = "profiling")]
impl TimingHistogram {
    fn record(&mut self, elapsed: Duration) {
        let index = TIMING_BOUNDS.partition_point(|&bound| elapsed.as_nanos() > bound);
        self.bins[index] += 1;
    }
}

#[cfg(feature = "profiling")]
#[derive(Default)]
struct ResourceTimings {
    control: TimingHistogram,
    queue: TimingHistogram,
    terrain: TimingHistogram,
    chat_queue: TimingHistogram,
    chat_dispatch: TimingHistogram,
    credit_wait: TimingHistogram,
    chunk_prepare: TimingHistogram,
    upstream_depth: usize,
}

const MAX_UPSTREAM_EVENTS: usize = 4096;

#[derive(Debug, thiserror::Error)]
enum UpstreamRelayError {
    #[error("Minecraft bridge relay exceeded the session limit ({0} events)")]
    Overloaded(usize),
    #[error("Minecraft disconnected")]
    Disconnected,
    #[error("Minecraft event stream closed")]
    Closed,
}

struct RelayedEvent {
    event: azalea::Event,
    #[cfg(feature = "profiling")]
    timing: Option<(std::time::Instant, usize, usize)>,
}

// Count the large terrain buffers retained by the bridge relay.
#[cfg(feature = "profiling")]
fn terrain_payload_bytes(event: &azalea::Event) -> usize {
    use azalea::protocol::packets::game::c_light_update::ClientboundLightUpdatePacketData;

    fn light_bytes(data: &ClientboundLightUpdatePacketData) -> usize {
        data.sky_updates
            .iter()
            .chain(data.block_updates.iter())
            .map(|layer| layer.len())
            .sum()
    }

    let azalea::Event::Packet(packet) = event else {
        return 0;
    };
    match packet.as_ref() {
        ClientboundGamePacket::LevelChunkWithLight(packet) => {
            packet.chunk_data.buffer.len() + light_bytes(&packet.light_data)
        }
        ClientboundGamePacket::LightUpdate(packet) => light_bytes(&packet.light_data),
        ClientboundGamePacket::SectionBlocksUpdate(packet) => {
            std::mem::size_of_val(packet.states.as_slice())
        }
        _ => 0,
    }
}

fn relay_events(
    mut upstream: tokio::sync::mpsc::UnboundedReceiver<azalea::Event>,
    #[cfg(feature = "profiling")] trace_resources: bool,
    prioritize_chat: bool,
    #[cfg(feature = "profiling")] queued_terrain: std::rc::Rc<std::cell::Cell<usize>>,
) -> (
    tokio::sync::mpsc::Receiver<RelayedEvent>,
    tokio::sync::mpsc::Receiver<RelayedEvent>,
    tokio::sync::oneshot::Receiver<UpstreamRelayError>,
) {
    let (sender, receiver) = tokio::sync::mpsc::channel(MAX_UPSTREAM_EVENTS);
    let (chat_sender, chats) = tokio::sync::mpsc::channel(MAX_UPSTREAM_EVENTS);
    let (failure, failed) = tokio::sync::oneshot::channel();
    tokio::task::spawn_local(async move {
        loop {
            let event = tokio::select! {
                _ = sender.closed() => return,
                event = upstream.recv() => match event {
                    Some(event) => event,
                    None => return,
                },
            };
            if matches!(event, azalea::Event::Disconnect(_)) {
                let _ = failure.send(UpstreamRelayError::Disconnected);
                return;
            }
            #[cfg(feature = "profiling")]
            let upstream_depth = upstream.len() + 1;
            if matches!(event, azalea::Event::Tick) {
                continue;
            }
            // Only retained relay events consume the shared capacity.
            let depth = MAX_UPSTREAM_EVENTS - sender.capacity() + MAX_UPSTREAM_EVENTS
                - chat_sender.capacity();
            if depth >= MAX_UPSTREAM_EVENTS {
                let _ = failure.send(UpstreamRelayError::Overloaded(depth + 1));
                return;
            }
            let destination = if prioritize_chat && matches!(event, azalea::Event::Chat(_)) {
                &chat_sender
            } else {
                &sender
            };
            #[cfg(feature = "profiling")]
            let timing = trace_resources.then(|| {
                (
                    std::time::Instant::now(),
                    upstream_depth,
                    terrain_payload_bytes(&event),
                )
            });
            let relayed = RelayedEvent {
                event,
                #[cfg(feature = "profiling")]
                timing,
            };
            if let Err(error) = destination.try_send(relayed) {
                if matches!(error, tokio::sync::mpsc::error::TrySendError::Full(_)) {
                    let _ = failure.send(UpstreamRelayError::Overloaded(MAX_UPSTREAM_EVENTS));
                }
                return;
            }
            #[cfg(feature = "profiling")]
            if let Some((_, _, bytes)) = timing {
                queued_terrain.set(queued_terrain.get() + bytes);
            }
        }
    });
    (receiver, chats, failed)
}

fn relay_failure(
    failure: Result<UpstreamRelayError, tokio::sync::oneshot::error::RecvError>,
) -> anyhow::Error {
    failure.unwrap_or(UpstreamRelayError::Closed).into()
}

#[derive(Debug, thiserror::Error)]
enum TerrainError {
    #[error("Timed out waiting for destination terrain")]
    Timeout,
    #[error("Minecraft position is outside Luanti's supported world")]
    OutOfRange,
}

fn terrain_requirement(
    deadline: Option<tokio::time::Instant>,
    target: Option<&luanti_protocol::commands::server_to_client::MovePlayerSpec>,
    now: tokio::time::Instant,
) -> Result<Option<Vec<state::world::LuantiMapBlockPos>>, TerrainError> {
    let Some(deadline) = deadline else {
        return Ok(None);
    };
    if now >= deadline {
        return Err(TerrainError::Timeout);
    }
    target
        .map(|position| {
            state::world::required_blocks(state::player::LuantiWirePosition::from_packet(
                position.pos,
            ))
            .ok_or(TerrainError::OutOfRange)
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn upstream_burst_drains_without_triggering_relay_overload() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
                sender.send(azalea::Event::Init).unwrap();
                for _ in 0..=MAX_UPSTREAM_EVENTS {
                    sender.send(azalea::Event::Tick).unwrap();
                }
                sender.send(azalea::Event::Spawn).unwrap();
                let (mut events, _chats, mut failure) = relay_events(
                    receiver,
                    #[cfg(feature = "profiling")]
                    false,
                    true,
                    #[cfg(feature = "profiling")]
                    Default::default(),
                );
                assert!(matches!(
                    events.recv().await.unwrap().event,
                    azalea::Event::Init
                ));
                assert!(matches!(
                    events.recv().await.unwrap().event,
                    azalea::Event::Spawn
                ));
                assert!(matches!(
                    failure.try_recv(),
                    Err(tokio::sync::oneshot::error::TryRecvError::Empty)
                ));
                sender.send(azalea::Event::Disconnect(None)).unwrap();
                assert!(matches!(
                    failure.await.unwrap(),
                    UpstreamRelayError::Disconnected
                ));
            })
            .await;
    }

    fn chat(text: &str) -> azalea::Event {
        use azalea::client_chat::ChatPacket;
        use azalea::protocol::packets::game::c_system_chat::ClientboundSystemChat;

        azalea::Event::Chat(ChatPacket::System(std::sync::Arc::new(
            ClientboundSystemChat {
                content: text.into(),
                overlay: false,
            },
        )))
    }

    #[tokio::test]
    async fn chat_progresses_without_draining_ordered_events() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
                sender.send(azalea::Event::Init).unwrap();
                sender.send(chat("first")).unwrap();
                sender.send(azalea::Event::Spawn).unwrap();
                sender.send(chat("second")).unwrap();
                let (mut ordered, mut chats, failure) = relay_events(
                    receiver,
                    #[cfg(feature = "profiling")]
                    false,
                    true,
                    #[cfg(feature = "profiling")]
                    Default::default(),
                );
                for expected in ["first", "second"] {
                    let azalea::Event::Chat(message) = chats.recv().await.unwrap().event else {
                        panic!("expected chat event");
                    };
                    assert_eq!(message.message().to_string(), expected);
                }
                assert!(matches!(
                    ordered.recv().await.unwrap().event,
                    azalea::Event::Init
                ));
                assert!(matches!(
                    ordered.recv().await.unwrap().event,
                    azalea::Event::Spawn
                ));

                sender.send(azalea::Event::Spawn).unwrap();
                sender.send(azalea::Event::Disconnect(None)).unwrap();
                assert!(matches!(
                    failure.await.unwrap(),
                    UpstreamRelayError::Disconnected
                ));
                assert!(matches!(
                    ordered.recv().await.unwrap().event,
                    azalea::Event::Spawn
                ));
                assert!(ordered.recv().await.is_none());
                assert!(chats.recv().await.is_none());
            })
            .await;
    }

    #[tokio::test]
    async fn chat_and_world_queues_share_the_overload_limit() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
                for _ in 0..MAX_UPSTREAM_EVENTS / 2 {
                    sender.send(chat("queued")).unwrap();
                    sender.send(azalea::Event::Spawn).unwrap();
                }
                let (mut ordered, mut chats, failure) = relay_events(
                    receiver,
                    #[cfg(feature = "profiling")]
                    false,
                    true,
                    #[cfg(feature = "profiling")]
                    Default::default(),
                );
                ordered.recv().await.unwrap();
                chats.recv().await.unwrap();
                for _ in 0..3 {
                    sender.send(azalea::Event::Spawn).unwrap();
                }
                assert!(matches!(
                    failure.await.unwrap(),
                    UpstreamRelayError::Overloaded(depth) if depth == MAX_UPSTREAM_EVENTS + 1
                ));
            })
            .await;
    }

    #[test]
    fn terrain_hold_expires_even_without_a_position() {
        let now = tokio::time::Instant::now();
        assert!(matches!(
            terrain_requirement(Some(now), None, now),
            Err(TerrainError::Timeout)
        ));
        assert!(matches!(
            terrain_requirement(Some(now + Duration::from_secs(1)), None, now),
            Ok(None)
        ));
        assert!(matches!(terrain_requirement(None, None, now), Ok(None)));
    }
}
