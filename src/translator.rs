use crate::c2s;
use crate::handshake;
use crate::s2c;
use crate::state;
use crate::state::world::Dimensions;
#[cfg(feature = "profiling")]
use crate::state::world::TimingHistogram;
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
    let trace_teleport = profiling_flag("PUMPKINBRIDGE_TRACE_COLD_TELEPORT");
    #[cfg(feature = "profiling")]
    let trace_resources = trace_teleport || profiling_flag("PUMPKINBRIDGE_RUNTIME_TRACE");
    #[cfg(feature = "profiling")]
    let prioritize_chat = !trace_resources || !profiling_flag("PUMPKINBRIDGE_TRACE_ORDERED_CHAT");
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
    let mut pending_terrain: Option<PendingTerrain> = None;
    #[cfg(feature = "profiling")]
    if trace_resources {
        info!(
            "MapBlock window: {}",
            state::world::STREAMING_MAPBLOCK_WINDOW
        );
    }
    #[cfg(feature = "profiling")]
    {
        proxy_state.light.trace_teleport = trace_teleport;
    }
    #[cfg(feature = "profiling")]
    let poll_trace = (trace_teleport && profiling_flag("PUMPKINBRIDGE_TRACE_ACK_POLLS"))
        .then(AckPollTrace::default);
    #[cfg(feature = "profiling")]
    let mut pending_since = None;
    #[cfg(feature = "profiling")]
    if trace_resources {
        proxy_state.light.trace = Some(state::TerrainTrace::default());
    }
    #[cfg(feature = "profiling")]
    let mut credit_wait = None;
    #[cfg(feature = "profiling")]
    let mut active_turn: Option<(&str, u128, std::time::Instant)> = None;
    let mut last_ack_progress = tokio::time::Instant::now();
    loop {
        #[cfg(feature = "profiling")]
        if let Some((kind, start_ns, started)) = active_turn.take()
            && started.elapsed() >= Duration::from_millis(10)
        {
            info!(
                "Cold trace: bridge_busy kind={kind} start_ns={start_ns} unix_ns={} elapsed_ns={}",
                trace_unix_ns(),
                started.elapsed().as_nanos()
            );
        }
        #[cfg(feature = "profiling")]
        let start_turn = |kind| {
            trace_teleport.then(|| {
                let now = trace_unix_ns();
                #[cfg(feature = "profiling")]
                if let Some(trace) = &poll_trace {
                    trace.record(kind, now);
                }
                (kind, now, std::time::Instant::now())
            })
        };
        let window_open =
            proxy_state.light.delivery.outstanding() < state::world::STREAMING_MAPBLOCK_WINDOW;
        let terrain_pending = pending_terrain.is_some();
        #[cfg(feature = "profiling")]
        if trace_resources {
            if let Some(work) = &pending_terrain
                && pending_since.is_none()
            {
                pending_since = Some(std::time::Instant::now());
                if trace_teleport {
                    info!(
                        "Cold trace: pending_begin kind={} unix_ns={} relay_depth={} credits={}",
                        work.kind(),
                        trace_unix_ns(),
                        mc_conn.len(),
                        proxy_state.light.delivery.outstanding()
                    );
                }
            }
            if terrain_pending && !window_open {
                if credit_wait.is_none() && trace_teleport {
                    info!(
                        "Cold trace: credit_wait_begin unix_ns={} relay_depth={} credits={}",
                        trace_unix_ns(),
                        mc_conn.len(),
                        proxy_state.light.delivery.outstanding()
                    );
                }
                credit_wait.get_or_insert_with(std::time::Instant::now);
            } else if let Some(started) = credit_wait.take() {
                timings.credit_wait.record(started.elapsed());
                if trace_teleport {
                    info!("Cold trace: credit_wait_end unix_ns={}", trace_unix_ns());
                }
            }
        }
        if !terrain_pending || window_open {
            last_ack_progress = tokio::time::Instant::now();
        }
        let receive = luanti_conn.recv();
        #[cfg(feature = "profiling")]
        let receive = trace_receive(receive, poll_trace.as_ref());
        tokio::select! {
            failure = &mut upstream_failure => return Err(relay_failure(failure)),
            // recieve data over the LuantiConnection
            t = receive => {
                #[cfg(feature = "profiling")]
                {
                    active_turn = start_turn("downstream");
                }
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
                        #[cfg(feature = "profiling")]
                        let entered = trace_teleport.then(trace_unix_ns);
                        let before = proxy_state.light.delivery.outstanding();
                        for block in &packet.blocks {
                            let pos = state::world::LuantiMapBlockPos::from_packet(*block);
                            let _elapsed = proxy_state.light.delivery.acknowledge(pos);
                            #[cfg(feature = "profiling")]
                            if let Some(elapsed) = _elapsed {
                                timings.mapblock_ack.record(elapsed);
                            }
                        }
                        #[cfg(feature = "profiling")]
                        if let Some(entered) = entered {
                            let finished = trace_unix_ns();
                            info!("Cold trace: session_ack positions={:?} unix_ns={entered} finished_ns={finished}",
                                packet.blocks);
                            if let Some(trace) = &poll_trace {
                                info!("Cold trace: ack_scheduler unix_ns={entered} events={:?}", trace.take());
                            }
                        }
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
            Some(event) = chat_conn.recv() => {
                #[cfg(feature = "profiling")]
                {
                    active_turn = start_turn("chat");
                }
                #[cfg(feature = "profiling")]
                if let Some((queued_at, depth, _)) = event.timing {
                    timings.chat_queue.record(queued_at.elapsed());
                    timings.upstream_depth = timings.upstream_depth.max(depth);
                }
                #[cfg(feature = "profiling")]
                let started = trace_resources.then(std::time::Instant::now);
                s2c::process(event.event, luanti_conn, &mut mc_client, &mut proxy_state).await;
                #[cfg(feature = "profiling")]
                if let Some(started) = started {
                    timings.chat_dispatch.record(started.elapsed());
                }
            },
            t = mc_conn.recv(), if !terrain_pending => {
                #[cfg(feature = "profiling")]
                {
                    active_turn = start_turn("upstream");
                }
                let Some(relayed) = t else {
                    info!("Minecraft connection closed");
                    break;
                };
                let event = relayed.event;
                #[cfg(feature = "profiling")]
                let queued_at = relayed.timing;
                #[cfg(feature = "profiling")]
                let is_chat = matches!(event, azalea::Event::Chat(_));
                #[cfg(feature = "profiling")]
                if let Some((queued_at, depth, terrain_bytes)) = queued_at {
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
                            #[cfg(feature = "profiling")]
                            proxy_state.light.trace.as_mut(),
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
                    #[cfg(feature = "profiling")]
                    if trace_teleport && let Some(teleport) = teleport {
                        info!("Cold trace: teleport packet={} teleport_id={} unix_ns={} relay_ns={} relay_depth={} azalea_depth={} credits={}",
                            std::sync::Arc::as_ptr(packet) as usize, teleport.id, trace_unix_ns(),
                            queued_at.map_or(0, |(time, _, _)| time.elapsed().as_nanos()),
                            mc_conn.len(), timings.upstream_depth, proxy_state.light.delivery.outstanding());
                    }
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
                {
                    active_turn = start_turn("terrain");
                }
                #[cfg(feature = "profiling")]
                let started = trace_resources.then(std::time::Instant::now);
                if let Some(work) = pending_terrain.as_mut()
                    && work.send_next(luanti_conn, &mc_client, &mut proxy_state).await
                {
                    pending_terrain = None;
                    #[cfg(feature = "profiling")]
                    if let Some(since) = pending_since.take() {
                        timings.terrain_publication.record(since.elapsed());
                        if trace_teleport {
                            info!("Cold trace: pending_end unix_ns={}", trace_unix_ns());
                        }
                    }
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
                {
                    active_turn = start_turn("tick");
                }
                #[cfg(feature = "profiling")]
                if let Some(last) = resource_sample.as_mut()
                    && last.elapsed() >= Duration::from_secs(1)
                    && let Some(terrain_trace) = &proxy_state.light.trace
                {
                    let (sections, payload_bytes) = proxy_state.light.usage();
                    info!("Resource sample: queue={} upstream_depth={} light_sections={sections} light_bytes={payload_bytes} queued_terrain_bytes={} resident_mapblocks={} ready_mapblocks={} outstanding_mapblocks={} active_spawners={}",
                        mc_conn.len() + chat_conn.len(), timings.upstream_depth, queued_terrain.get(),
                        proxy_state.light.delivery.resident_count(), proxy_state.light.delivery.ready_count(),
                        proxy_state.light.delivery.outstanding(), proxy_state.particles.active_count());
                    info!("Timing sample (ns): control={:?} relay_wait={:?} terrain_turn={:?} chat_queue={:?} chat_dispatch={:?} credit_wait={:?} chunk_prepare={:?} chunk_decode={:?} section_convert={:?} terrain_publication={:?} mapblock_ack={:?}",
                        timings.control.bins, timings.queue.bins, timings.terrain.bins,
                        timings.chat_queue.bins, timings.chat_dispatch.bins, timings.credit_wait.bins, timings.chunk_prepare.bins,
                        terrain_trace.chunk_decode.bins, terrain_trace.section_convert.bins,
                        timings.terrain_publication.bins, timings.mapblock_ack.bins);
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
                #[cfg(feature = "profiling")]
                let destination = position.pos;
                s2c::player::release_position(position, luanti_conn, &mut proxy_state.player)?;
                #[cfg(feature = "profiling")]
                if trace_teleport {
                    info!(
                        "Cold trace: movement_release destination={destination:?} required={required:?} unix_ns={} relay_depth={} credits={}",
                        trace_unix_ns(),
                        mc_conn.len(),
                        proxy_state.light.delivery.outstanding()
                    );
                }
                hold = None;
                awaiting_position = false;
                debug!("Released player position after terrain acknowledgement");
            }
        }
    }
    Ok(())
}

#[cfg(feature = "profiling")]
#[derive(Clone, Default)]
struct AckPollTrace(
    std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<(&'static str, u128)>>>,
);

#[cfg(feature = "profiling")]
impl AckPollTrace {
    fn record(&self, event: &'static str, time: u128) {
        if let Ok(mut entries) = self.0.lock() {
            if entries.len() == 4096 {
                entries.pop_front();
            }
            entries.push_back((event, time));
        }
    }

    fn take(&self) -> std::collections::VecDeque<(&'static str, u128)> {
        self.0
            .lock()
            .map(|mut entries| std::mem::take(&mut *entries))
            .unwrap_or_default()
    }
}

#[cfg(feature = "profiling")]
struct AckWake {
    task: std::task::Waker,
    trace: AckPollTrace,
}

#[cfg(feature = "profiling")]
impl std::task::Wake for AckWake {
    fn wake(self: std::sync::Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &std::sync::Arc<Self>) {
        self.trace.record("receive_wake", trace_unix_ns());
        self.task.wake_by_ref();
    }
}

#[cfg(feature = "profiling")]
async fn trace_receive<F: Future>(future: F, trace: Option<&AckPollTrace>) -> F::Output {
    let Some(trace) = trace else {
        return future.await;
    };
    let mut receive = std::pin::pin!(future);
    std::future::poll_fn(|cx| {
        trace.record("receive_poll", trace_unix_ns());
        let waker = std::task::Waker::from(std::sync::Arc::new(AckWake {
            task: cx.waker().clone(),
            trace: trace.clone(),
        }));
        let mut traced_cx = std::task::Context::from_waker(&waker);
        let result = receive.as_mut().poll(&mut traced_cx);
        trace.record(
            if result.is_ready() {
                "receive_ready"
            } else {
                "receive_pending"
            },
            trace_unix_ns(),
        );
        result
    })
    .await
}

#[cfg(feature = "profiling")]
fn profiling_flag(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

#[cfg(feature = "profiling")]
pub(crate) fn trace_unix_ns() -> u128 {
    std::time::UNIX_EPOCH
        .elapsed()
        .map_or(0, |elapsed| elapsed.as_nanos())
}

enum PendingTerrain {
    Column(s2c::world::PendingChunk),
    Light(s2c::world::PendingLight),
    Reset(std::vec::IntoIter<state::LuantiMapBlockPos>),
    Section(std::sync::Arc<ClientboundGamePacket>),
}

impl PendingTerrain {
    #[cfg(feature = "profiling")]
    fn kind(&self) -> &'static str {
        match self {
            Self::Column(_) => "column",
            Self::Light(_) => "light",
            Self::Reset(_) => "reset",
            Self::Section(_) => "section",
        }
    }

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
    terrain_publication: TimingHistogram,
    mapblock_ack: TimingHistogram,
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
