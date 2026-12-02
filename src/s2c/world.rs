use crate::s2c;
use crate::state;
use crate::utils;
use azalea::world::Chunk;
use state::world::Dimensions;

use azalea::BlockPos;
use azalea::core::position::{ChunkPos, ChunkSectionBlockPos};
use azalea::registry::builtin::BlockKind;
use log::*;

use glam::I16Vec3 as v3i16;
use luanti_core::ContentId;
use luanti_core::MapNode;
use luanti_protocol::LuantiConnection;
use luanti_protocol::commands::server_to_client;
use luanti_protocol::commands::server_to_client::ToClientCommand;
use luanti_protocol::types::{MapNodesBulk, NodeMetadataList, TransferrableMapBlock};

use azalea::Client;

use azalea::protocol::packets::game::c_section_blocks_update::*;

use azalea::block::BlockState;
use azalea::protocol::packets::game::{
    c_block_update::ClientboundBlockUpdate,
    c_level_chunk_with_light::{ClientboundLevelChunkPacketData, ClientboundLevelChunkWithLight},
    c_light_update::{ClientboundLightUpdate, ClientboundLightUpdatePacketData},
    c_set_time::ClientboundSetTime,
};
use azalea::registry::data::WorldClock;

use std::io::Cursor;

pub fn build_node_array(
    state_arr: &[BlockState; 4096],
    cave_air_glow: bool,
    light_at: impl Fn(usize) -> state::LightLevels,
    media_state: &state::MediaState,
) -> [MapNode; 4096] {
    let mut nodes: [MapNode; 4096] = [MapNode {
        content_id: ContentId::AIR,
        param1: 0,
        param2: 0,
    }; 4096];
    for (state_arr_i, &state) in state_arr.iter().enumerate() {
        let light = light_at(state_arr_i);
        let node = utils::state_to_node(state, cave_air_glow, light, media_state);
        // minecraft and luanti disagree on x handedness
        // the node order within each x-row has to be reversed
        let x = state_arr_i % 16;
        let y = (state_arr_i / 16) % 16;
        let z = state_arr_i / 256;
        let mirrored_i = (15 - x) + y * 16 + z * 256;
        nodes[mirrored_i] = node
    }
    nodes
}

struct SectionResources<'a> {
    #[cfg(feature = "profiling")]
    source: &'static str,
    light: &'a mut state::LightCache,
    media: &'a state::MediaState,
    particles: &'a mut state::ParticleSpawnerState,
}

async fn initialize_16node_chunk(
    section: state::MinecraftSectionPos,
    conn: &LuantiConnection,
    state_arr: [BlockState; 4096],
    cave_air_glow: bool,
    update_spawners: bool,
    lighting: Option<(&[u8; 4096], &[u8; 4096])>,
    resources: SectionResources<'_>,
) {
    let SectionResources {
        #[cfg(feature = "profiling")]
        source,
        light: light_cache,
        media: media_state,
        particles: particle_spawners,
    } = resources;
    let state::MinecraftSectionPos {
        x: x_pos,
        y: y_pos,
        z: z_pos,
    } = section;
    let Some(wire_pos) = state::world::checked_mapblock(x_pos.into(), y_pos.into(), z_pos.into())
    else {
        return;
    };
    // Fills a 16^3 area with a vector of map nodes, where param0 is a MC-compatible ID.
    // remember that this is limited to 16 blocks of heigth, while a MC chunk goes from -64 to 320
    // y_pos of 0 -> actual y filled from 0 to 16
    // so call it with y values ranging from -4 to 20 in order to fill a chunk

    /* simplified representation of the array, for a 3^3 cube.
     * in actual use, its a 16^3 cube. each number is a minecraft blockid.
     *
     *      one "line" along the X axis
     *        |
     *      /---\  /------/------------- gets repeated for each Y, to be a 3^2 slice
     * z=2: 0,0,0, 0,0,0, 0,0,0,
     * z=1: 0,0,0, 0,0,0, 0,0,0, \___ gets repeated for each Z, to be a 3^3 cube
     * z=0: 0,0,0, 0,0,0, 0,0,0, /
     */
    trace!(
        "Sending S2C Blockdata (16^3 nodes at {}|{}|{})",
        x_pos, y_pos, z_pos
    );

    // light data gets cached for later block updates
    #[cfg(feature = "profiling")]
    let started = light_cache
        .trace
        .as_ref()
        .map(|_| std::time::Instant::now());
    let nodes = match lighting {
        Some((sky, block)) => {
            light_cache.store(section, sky, block);
            build_node_array(
                &state_arr,
                cave_air_glow,
                |index| state::LightLevels {
                    sky: sky[index],
                    block: block[index],
                },
                media_state,
            )
        }
        _ => build_node_array(
            &state_arr,
            cave_air_glow,
            light_cache.section_levels(section),
            media_state,
        ),
    };

    #[cfg(feature = "profiling")]
    if let Some((trace, started)) = light_cache.trace.as_mut().zip(started) {
        trace.section_convert.record(started.elapsed());
    }

    let addblockcommand = ToClientCommand::Blockdata(Box::new(server_to_client::BlockdataSpec {
        pos: wire_pos.into_packet(),
        block: TransferrableMapBlock {
            is_underground: (y_pos <= 4), // below 64, likely?
            day_night_differs: y_pos > 4,
            generated: false, // server does not tell us that
            lighting_complete: Some(u16::MAX),
            nodes: MapNodesBulk { nodes },
            node_metadata: NodeMetadataList { metadata: vec![] },
        },
        network_specific_version: 2, // what does this meeeean qwq
    }));
    #[cfg(feature = "profiling")]
    let trace_at = light_cache
        .trace_teleport
        .then(crate::translator::trace_unix_ns);
    if conn.send(addblockcommand).is_err() {
        return;
    }

    #[cfg(feature = "profiling")]
    if let Some(unix_ns) = trace_at {
        info!(
            "Cold trace: handoff pos={:?} source={source} unix_ns={} credits_before={}",
            wire_pos.into_packet(),
            unix_ns,
            light_cache.delivery.outstanding()
        );
    }
    light_cache
        .delivery
        .sent(wire_pos, true, light_cache.trace_active());

    if !update_spawners {
        return;
    }

    // update spawners
    for (state_arr_i, state) in state_arr.iter().enumerate() {
        let x = state_arr_i % 16;
        let y = (state_arr_i / 16) % 16;
        let z = state_arr_i / 256;
        let block_pos = BlockPos {
            x: x_pos as i32 * 16 + x as i32,
            y: y_pos as i32 * 16 + y as i32,
            z: z_pos as i32 * 16 + z as i32,
        };
        let kind = BlockKind::from(*state);
        s2c::particles::sync_block_spawner(block_pos, kind, conn, particle_spawners).await;
    }
}

// for switching dimensions
pub fn prepare_reset(
    conn: &LuantiConnection,
    light_cache: &mut state::LightCache,
    particle_spawners: &mut state::ParticleSpawnerState,
) -> std::vec::IntoIter<state::LuantiMapBlockPos> {
    light_cache.delivery.reset();
    light_cache.clear();
    let positions = light_cache.delivery.take_resident();
    debug!(
        "Unloading {} mapblocks for dimension change",
        positions.len()
    );
    s2c::particles::delete_spawners(conn, particle_spawners.take_all());
    positions.into_iter()
}

pub fn send_reset_block(
    pos: state::LuantiMapBlockPos,
    conn: &LuantiConnection,
    light_cache: &mut state::LightCache,
) {
    let ignore_nodes = [MapNode {
        content_id: ContentId::IGNORE,
        param1: 0,
        param2: 0,
    }; 4096];
    let unloadcommand = ToClientCommand::Blockdata(Box::new(server_to_client::BlockdataSpec {
        pos: pos.into_packet(),
        block: TransferrableMapBlock {
            is_underground: false,
            day_night_differs: false,
            generated: false,
            lighting_complete: Some(u16::MAX),
            nodes: MapNodesBulk {
                nodes: ignore_nodes,
            },
            node_metadata: NodeMetadataList { metadata: vec![] },
        },
        network_specific_version: 2,
    }));
    if conn.send(unloadcommand).is_ok() {
        light_cache
            .delivery
            .sent(pos, false, light_cache.trace_active());
    }
}

pub fn chunk_batch_start(batch_state: &mut state::ChunkBatchState) {
    if batch_state.active {
        warn!("Got S2C ChunkBatchStart while already inside a chunk batch");
    }
    debug!("Started S2C ChunkBatch");
    batch_state.active = true;
}

pub fn chunk_batch_finished(batch_state: &mut state::ChunkBatchState) {
    if !batch_state.active {
        warn!("Got S2C ChunkBatchFinished without a matching ChunkBatchStart");
    }
    debug!("Got S2C ChunkBatchFinished");
    batch_state.active = false;
}

struct SectionLight {
    sky: Vec<[u8; 4096]>,
    sky_touched: Vec<bool>,
    block: Vec<[u8; 4096]>,
    block_touched: Vec<bool>,
    // chunk_y_pos of the lowest section
    base_chunk_y: i16,
}

fn decode_section_light(
    geometry: ChunkGeometry,
    light_data: &ClientboundLightUpdatePacketData,
) -> SectionLight {
    let num_sections = (geometry.height / 16) as usize;

    let (sky, sky_touched) = utils::decode_light_layers(
        &light_data.sky_updates,
        &light_data.sky_y_mask,
        &light_data.empty_sky_y_mask,
        num_sections,
    );
    let (block, block_touched) = utils::decode_light_layers(
        &light_data.block_updates,
        &light_data.block_y_mask,
        &light_data.empty_block_y_mask,
        num_sections,
    );

    // all luanti light data is relative to the aligned origin (min_y floored to a multiple if 16)
    let base_chunk_y = geometry.base_section;

    SectionLight {
        sky,
        sky_touched,
        block,
        block_touched,
        base_chunk_y,
    }
}

#[derive(Clone, Copy)]
struct ChunkGeometry {
    base_section: i16,
    height: u32,
}

impl ChunkGeometry {
    fn current(client: &Client) -> Option<Self> {
        let world = client.world().ok()?;
        let world = world.read();
        Self::new(world.chunks.min_y(), world.chunks.height())
    }

    fn new(min_y: i32, height: u32) -> Option<Self> {
        let end = min_y.checked_add(i32::try_from(height).ok()?)?;
        if height == 0 || height % 16 != 0 || min_y % 16 != 0 {
            return None;
        }
        state::world::checked_mapblock(0, min_y / 16, 0)?;
        state::world::checked_mapblock(0, (end - 1).div_euclid(16), 0)?;
        Some(Self {
            base_section: i16::try_from(min_y / 16).ok()?,
            height,
        })
    }
}

// check that the mc world has data for the chunk
// reading while the chunk is still loading otherwise returns all air, erasing the clientside map
fn chunk_is_loaded(world: &azalea::world::World, chunk_x: i32, chunk_z: i32) -> bool {
    world.chunks.get(&ChunkPos::new(chunk_x, chunk_z)).is_some()
}

pub struct PendingChunk {
    chunk: Chunk,
    light: SectionLight,
    x: i16,
    z: i16,
    is_nether: bool,
    next: usize,
}

pub fn prepare_level_chunk(
    packet_data: &ClientboundLevelChunkWithLight,
    mc_client: &Client,
    dimension: Dimensions,
    #[cfg(feature = "profiling")] trace: Option<&mut state::TerrainTrace>,
) -> Option<PendingChunk> {
    let geometry = ChunkGeometry::current(mc_client)?;
    let is_nether = matches!(dimension, Dimensions::Nether);
    // Parse packet
    let ClientboundLevelChunkWithLight {
        x: chunk_x_pos,
        z: chunk_z_pos,
        chunk_data: chunk_packet_data,
        light_data,
    } = packet_data;
    state::world::checked_mapblock(*chunk_x_pos, 0, *chunk_z_pos)?;
    let ClientboundLevelChunkPacketData {
        heightmaps: chunk_heightmaps,
        buffer: chunk_data,
        block_entities: _,
    } = chunk_packet_data;

    let mut chunk_data_cursor = Cursor::new(chunk_data.as_ref().as_ref());
    #[cfg(feature = "profiling")]
    let started = trace.as_ref().map(|_| std::time::Instant::now());
    let Ok(mc_chunk) = Chunk::read_with_dimension_height(
        Default::default(),
        &mut chunk_data_cursor,
        geometry.height,
        i32::from(geometry.base_section) * 16,
        chunk_heightmaps,
    ) else {
        warn!("Ignoring malformed Minecraft chunk ({chunk_x_pos}, {chunk_z_pos})");
        return None;
    };
    #[cfg(feature = "profiling")]
    if let Some((trace, started)) = trace.zip(started) {
        trace.chunk_decode.record(started.elapsed());
    }
    Some(PendingChunk {
        chunk: mc_chunk,
        light: decode_section_light(geometry, light_data),
        x: *chunk_x_pos as i16,
        z: *chunk_z_pos as i16,
        is_nether,
        next: 0,
    })
}

impl PendingChunk {
    /// Publish one section in packet order. Returns true when the column is complete.
    pub async fn send_next(
        &mut self,
        conn: &LuantiConnection,
        state: &mut state::ProxyState,
    ) -> bool {
        let index = self.next;
        let Some(section) = self.chunk.sections.get(index) else {
            return true;
        };
        let nodes = std::array::from_fn(|index| {
            section.states.get(ChunkSectionBlockPos {
                x: (index % 16) as u8,
                y: ((index / 16) % 16) as u8,
                z: (index / 256) as u8,
            })
        });
        initialize_16node_chunk(
            state::MinecraftSectionPos {
                x: self.x,
                y: self.light.base_chunk_y + index as i16,
                z: self.z,
            },
            conn,
            nodes,
            self.is_nether,
            true,
            Some((&self.light.sky[index], &self.light.block[index])),
            SectionResources {
                #[cfg(feature = "profiling")]
                source: "column",
                light: &mut state.light,
                media: &state.media,
                particles: &mut state.particles,
            },
        )
        .await;
        self.next += 1;
        self.next == self.chunk.sections.len()
    }
}

pub async fn section_block_update(
    packet: &ClientboundSectionBlocksUpdate,
    conn: &mut LuantiConnection,
    player_state: &state::PlayerState,
    mc_client: &Client,
    light_cache: &mut state::LightCache,
    media_state: &state::MediaState,
    particle_spawners: &mut state::ParticleSpawnerState,
) {
    let ClientboundSectionBlocksUpdate {
        section_pos,
        states,
    } = packet;
    if state::world::checked_mapblock(section_pos.x, section_pos.y, section_pos.z).is_none() {
        return;
    }
    // the section we need to update is smaller than the entire array
    let mut nodearr: [BlockState; 4096] = [BlockState::AIR; 4096];
    let Ok(world_lock) = mc_client.world() else {
        return;
    };
    {
        let world = world_lock.read();
        if !chunk_is_loaded(&world, section_pos.x, section_pos.z) {
            // the chunk usually arrives right after this in the same batch,
            // at which point the full section (with spawners) gets sent anyway
            warn!(
                "Got S2C SectionBlocksUpdate for unloaded section {:?}, skipping",
                section_pos
            );
            return;
        }
        let Some(chunk) = world
            .chunks
            .get(&ChunkPos::new(section_pos.x, section_pos.z))
        else {
            return;
        };
        let min_y = world.chunks.min_y();
        let Ok(index) = usize::try_from(section_pos.y - min_y.div_euclid(16)) else {
            return;
        };
        let chunk = chunk.read();
        let Some(section) = chunk.sections.get(index) else {
            return;
        };
        for (index, state) in nodearr.iter_mut().enumerate() {
            *state = section.states.get(ChunkSectionBlockPos {
                x: (index % 16) as u8,
                y: ((index / 16) % 16) as u8,
                z: (index / 256) as u8,
            });
        }
    }
    for update in states.iter().rev() {
        let index = usize::from(update.pos.x)
            + 16 * usize::from(update.pos.y)
            + 256 * usize::from(update.pos.z);
        if let Some(state) = nodearr.get_mut(index) {
            *state = update.state;
        }
    }
    // this packet has no light data, so send cached values
    initialize_16node_chunk(
        state::MinecraftSectionPos {
            x: section_pos.x as i16,
            y: section_pos.y as i16,
            z: section_pos.z as i16,
        },
        conn,
        nodearr,
        player_state.current_dimension == Dimensions::Nether,
        true,
        None,
        SectionResources {
            #[cfg(feature = "profiling")]
            source: "section_update",
            light: light_cache,
            media: media_state,
            particles: particle_spawners,
        },
    )
    .await;
}

pub async fn set_time(
    source_packet: &ClientboundSetTime,
    conn: &LuantiConnection,
    time_state: &mut state::TimeState,
) {
    let ClientboundSetTime {
        game_time,
        clock_updates,
    } = source_packet;

    if let Some(clock) = clock_updates.get(&WorldClock::Overworld) {
        time_state.clock_total = state::WorldClockTicks(clock.total_ticks);
        time_state.anchor_game_time = state::GameTicks(*game_time);
    }

    let elapsed = game_time.saturating_sub(time_state.anchor_game_time.0);
    let phase = (time_state.clock_total.0 + elapsed) % 24000;

    // Minecraft: 0 = sunrise, 6000 = noon, 12000 = sunset, 18000 = midnight
    // Luanti   : 0 = midnight, 6000 = sunrise, 12000 = noon, 18000 = sunset
    // -> luanti_tod = mc_phase + 6000 (mod 24000).
    let mt_time: u16 = ((phase + 6000) % 24000) as u16;

    debug!(
        "Sending S2C TimeOfDay: {} (mc_phase {}, game_time {}, {} clock updates)",
        mt_time,
        phase,
        game_time,
        clock_updates.len()
    );
    let settime_packet = ToClientCommand::TimeOfDay(Box::new(server_to_client::TimeOfDaySpec {
        time_of_day: mt_time,
        time_speed: Some(72.0),
    }));
    let _ = conn.send(settime_packet);
}

// block placement/destruction
pub async fn blockupdate(
    packet_data: &ClientboundBlockUpdate,
    conn: &mut LuantiConnection,
    player_state: &state::PlayerState,
    light_cache: &state::LightCache,
    media_state: &state::MediaState,
    particle_spawners: &mut state::ParticleSpawnerState,
) {
    let ClientboundBlockUpdate { pos, block_state } = packet_data;
    let cave_air_glow = player_state.current_dimension == Dimensions::Nether;
    let BlockPos { x, y, z } = pos;
    let Some(x_mirrored) = x.checked_neg().and_then(|x| x.checked_sub(1)) else {
        return;
    };
    if [x_mirrored, *y, *z]
        .iter()
        .any(|v| !(-31007..=31007).contains(v))
    {
        return;
    }
    // like section_block_update, reuse cached
    let light = light_cache.get_node(*x, *y, *z);
    let addnodecommand = ToClientCommand::Addnode(Box::new(server_to_client::AddnodeSpec {
        pos: v3i16 {
            x: x_mirrored as i16,
            y: *y as i16,
            z: *z as i16,
        },
        node: utils::state_to_node(*block_state, cave_air_glow, light, media_state),
        keep_metadata: false,
    }));
    if conn.send(addnodecommand).is_err() {
        return;
    }
    s2c::particles::sync_block_spawner(
        *pos,
        BlockKind::from(*block_state),
        conn,
        particle_spawners,
    )
    .await;
}

pub struct PendingLight {
    sections: std::vec::IntoIter<(usize, [BlockState; 4096])>,
    resolved: Vec<Option<state::SectionLighting>>,
    base_y: i16,
    x: i16,
    z: i16,
    is_nether: bool,
}

pub fn prepare_light_update(
    packet: &ClientboundLightUpdate,
    mc_client: &Client,
    dimension: Dimensions,
    light_cache: &mut state::LightCache,
) -> Option<PendingLight> {
    let ClientboundLightUpdate {
        x: chunk_x_pos,
        z: chunk_z_pos,
        light_data,
    } = packet;
    state::world::checked_mapblock(*chunk_x_pos, 0, *chunk_z_pos)?;
    let geometry = ChunkGeometry::current(mc_client)?;
    let is_nether = dimension == Dimensions::Nether;

    let section_light = decode_section_light(geometry, light_data);
    let num_sections = section_light.sky.len();

    // ignore/keep sections missing in both masks
    let mut resolved: Vec<Option<state::SectionLighting>> = Vec::with_capacity(num_sections);
    for i in 0..num_sections {
        let touched = section_light.sky_touched[i] || section_light.block_touched[i];
        if !touched {
            resolved.push(None);
            continue;
        }
        let cached = light_cache.get_section(state::MinecraftSectionPos {
            x: *chunk_x_pos as i16,
            y: section_light.base_chunk_y + i as i16,
            z: *chunk_z_pos as i16,
        });
        let sky = if section_light.sky_touched[i] {
            section_light.sky[i]
        } else {
            cached.sky
        };
        let block = if section_light.block_touched[i] {
            section_light.block[i]
        } else {
            cached.block
        };
        resolved.push(Some(state::SectionLighting { sky, block }));
    }

    // Snapshot the affected sections before giving the session loop another turn.
    let world_lock = mc_client.world().ok()?;
    let chunk = world_lock
        .read()
        .chunks
        .get(&ChunkPos::new(*chunk_x_pos, *chunk_z_pos))?;
    let chunk = chunk.read();
    let section_nodes: Vec<_> = resolved
        .iter()
        .enumerate()
        .filter(|(_, lighting)| lighting.is_some())
        .map(|(index, _)| {
            let section = chunk.sections.get(index);
            let nodes = std::array::from_fn(|voxel| {
                section.map_or(BlockState::AIR, |section| {
                    section.states.get(ChunkSectionBlockPos {
                        x: (voxel % 16) as u8,
                        y: ((voxel / 16) % 16) as u8,
                        z: (voxel / 256) as u8,
                    })
                })
            });
            (index, nodes)
        })
        .collect();

    Some(PendingLight {
        sections: section_nodes.into_iter(),
        resolved,
        base_y: section_light.base_chunk_y,
        x: *chunk_x_pos as i16,
        z: *chunk_z_pos as i16,
        is_nether,
    })
}

impl PendingLight {
    pub async fn send_next(
        &mut self,
        conn: &LuantiConnection,
        proxy: &mut state::ProxyState,
    ) -> bool {
        let Some((index, nodes)) = self.sections.next() else {
            return true;
        };
        if let Some(state::SectionLighting { sky, block }) = &self.resolved[index] {
            let section = state::MinecraftSectionPos {
                x: self.x,
                y: self.base_y + index as i16,
                z: self.z,
            };
            let restore_spawners = state::world::checked_mapblock(
                section.x.into(),
                section.y.into(),
                section.z.into(),
            )
            .is_some_and(|pos| !proxy.light.delivery.is_resident(pos));
            initialize_16node_chunk(
                section,
                conn,
                nodes,
                self.is_nether,
                restore_spawners,
                Some((sky, block)),
                SectionResources {
                    #[cfg(feature = "profiling")]
                    source: "light_update",
                    light: &mut proxy.light,
                    media: &proxy.media,
                    particles: &mut proxy.particles,
                },
            )
            .await;
        }
        self.sections.len() == 0
    }
}

pub async fn resend_destination(
    required: &[state::world::LuantiMapBlockPos],
    conn: &LuantiConnection,
    client: &Client,
    proxy: &mut state::ProxyState,
) {
    let Ok(world) = client.world() else {
        return;
    };
    for &wire in required {
        if proxy.light.delivery.outstanding() >= state::world::STREAMING_MAPBLOCK_WINDOW {
            break;
        }
        if !proxy.light.delivery.needs_send(wire) {
            continue;
        }
        let wire = wire.into_packet();
        let x = -i32::from(wire.x) - 1;
        let y = i32::from(wire.y);
        let z = i32::from(wire.z);
        let nodes = {
            let world = world.read();
            if !chunk_is_loaded(&world, x, z) {
                continue;
            }
            std::array::from_fn(|index| {
                world
                    .get_block_state(BlockPos {
                        x: x * 16 + (index % 16) as i32,
                        y: y * 16 + ((index / 16) % 16) as i32,
                        z: z * 16 + (index / 256) as i32,
                    })
                    .unwrap_or_default()
            })
        };
        initialize_16node_chunk(
            state::MinecraftSectionPos {
                x: x as i16,
                y: wire.y,
                z: wire.z,
            },
            conn,
            nodes,
            proxy.player.current_dimension == Dimensions::Nether,
            true,
            None,
            SectionResources {
                #[cfg(feature = "profiling")]
                source: "destination_resend",
                light: &mut proxy.light,
                media: &proxy.media,
                particles: &mut proxy.particles,
            },
        )
        .await;
    }
}

#[cfg(test)]
mod geometry_tests {
    use super::*;

    #[test]
    fn validates_geometry_with_an_exclusive_top_edge() {
        for (min_y, height, base, sections) in [(0, 256, 0, 16), (-64, 384, -4, 24)] {
            let Some(geometry) = ChunkGeometry::new(min_y, height) else {
                panic!("valid dimension geometry");
            };
            assert_eq!(geometry.base_section, base);
            assert_eq!(geometry.height / 16, sections);
            assert_eq!(
                i32::from(base) + sections as i32 - 1,
                (min_y + height as i32 - 1) / 16
            );
        }
        assert!(ChunkGeometry::new(0, 255).is_none());
        assert!(ChunkGeometry::new(-63, 384).is_none());
        assert!(ChunkGeometry::new(i32::MAX, 16).is_none());
    }
}
