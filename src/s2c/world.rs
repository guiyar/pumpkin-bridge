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

pub async fn initialize_16node_chunk(
    section: state::MinecraftSectionPos,
    conn: &LuantiConnection,
    state_arr: [BlockState; 4096],
    cave_air_glow: bool,
    update_spawners: bool,
    sky_levels: Option<&[u8; 4096]>,
    block_levels: Option<&[u8; 4096]>,
    light_cache: &mut state::LightCache,
    media_state: &state::MediaState,
    particle_spawners: &mut state::ParticleSpawnerState,
) {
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
    let nodes = match (sky_levels, block_levels) {
        (Some(sky), Some(block)) => {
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
    if conn.send(addblockcommand).is_err() {
        return;
    }

    light_cache.delivery.sent(wire_pos, true);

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
pub async fn reset_world(
    conn: &LuantiConnection,
    light_cache: &mut state::LightCache,
    particle_spawners: &mut state::ParticleSpawnerState,
) {
    light_cache.delivery.reset();
    light_cache.clear();
    let positions = light_cache.delivery.take_resident();
    debug!(
        "Unloading {} mapblocks for dimension change",
        positions.len()
    );
    let ignore_nodes = [MapNode {
        content_id: ContentId::IGNORE,
        param1: 0,
        param2: 0,
    }; 4096];
    for pos in positions {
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
        if conn.send(unloadcommand).is_err() {
            return;
        }
        light_cache.delivery.sent(pos, false);
    }

    for id in particle_spawners.take_all() {
        if conn
            .send(ToClientCommand::DeleteParticlespawner(Box::new(
                server_to_client::DeleteParticlespawnerSpec { server_id: id.0 },
            )))
            .is_err()
        {
            return;
        }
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

pub async fn send_level_chunk(
    packet_data: &ClientboundLevelChunkWithLight,
    luanti_conn: &mut LuantiConnection,
    mc_client: &Client,
    player_state: &mut state::PlayerState,
    light_cache: &mut state::LightCache,
    media_state: &state::MediaState,
    particle_spawners: &mut state::ParticleSpawnerState,
) {
    let Some(geometry) = ChunkGeometry::current(mc_client) else {
        return;
    };
    let is_nether = matches!(player_state.current_dimension, Dimensions::Nether);
    // Parse packet
    let ClientboundLevelChunkWithLight {
        x: chunk_x_pos,
        z: chunk_z_pos,
        chunk_data: chunk_packet_data,
        light_data,
    } = packet_data;
    if state::world::checked_mapblock(*chunk_x_pos, 0, *chunk_z_pos).is_none() {
        return;
    }
    let ClientboundLevelChunkPacketData {
        heightmaps: chunk_heightmaps,
        buffer: chunk_data,
        block_entities: _,
    } = chunk_packet_data;

    //let chunk_location: ChunkPos = ChunkPos { x: *chunk_x_pos, z: *chunk_z_pos }; // unused
    // send chunk to the MT client
    let mut nodearr: [BlockState; 4096] = [BlockState::AIR; 4096];
    // for each y level (mc chunks go from top to bottom, while mt chunks are 16 nodes high)
    let mut chunk_data_cursor = Cursor::new(chunk_data.as_ref().as_ref());
    let Ok(mc_chunk) = Chunk::read_with_dimension_height(
        Default::default(),
        &mut chunk_data_cursor,
        geometry.height,
        i32::from(geometry.base_section) * 16,
        chunk_heightmaps,
    ) else {
        warn!("Ignoring malformed Minecraft chunk ({chunk_x_pos}, {chunk_z_pos})");
        return;
    };
    let Chunk {
        sections,
        heightmaps: _,
    } = &mc_chunk; // heightmaps get ignored, these are just chunk_heightmaps

    let mut current_state: BlockState;
    /*
     * Default (engine-reserved) Nodes according to src/mapnode.h
     * 125: Unknown (A solid walkable node with the texture unknown_node.png.)
     * 126: Air (The common material through which the player can walk and which is transparent to light)
     * 127: Ignored (The stuff unloaded chunks are considered to consist of)
     */

    // Decode Minecraft light data into per-section day/block light levels.
    // Sky light goes in Luanti's day bank, block light in the night bank so that
    // darkness at night and in caves works via Luantis getLightBlend()
    let section_light = decode_section_light(geometry, light_data);
    for (section_index, section) in sections.iter().enumerate() {
        let chunk_y_pos = section_light.base_chunk_y + section_index as i16;
        // foreach possible section height (-4 .. 20)
        // for each block in the 16^3 chunke
        for z in 0..16 {
            for y in 0..16 {
                for x in 0..16 {
                    current_state =
                        section
                            .states
                            .get(azalea::core::position::ChunkSectionBlockPos {
                                x: x as u8,
                                y: y as u8,
                                z: z as u8,
                            });
                    // index ranges from 0 (0/0/0) to 4095 (15/15/15), as described in initialize_16node_chunk()
                    nodearr[x + (y * 16) + (z * 256)] = current_state;
                }
            }
        }
        initialize_16node_chunk(
            state::MinecraftSectionPos {
                x: *chunk_x_pos as i16,
                y: chunk_y_pos,
                z: *chunk_z_pos as i16,
            },
            luanti_conn,
            nodearr,
            is_nether,
            true,
            Some(&section_light.sky[section_index]),
            Some(&section_light.block[section_index]),
            light_cache,
            media_state,
            particle_spawners,
        )
        .await;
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
        None,
        light_cache,
        media_state,
        particle_spawners,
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

pub async fn light_update(
    packet: &ClientboundLightUpdate,
    conn: &mut LuantiConnection,
    player_state: &state::PlayerState,
    mc_client: &Client,
    light_cache: &mut state::LightCache,
    media_state: &state::MediaState,
    particle_spawners: &mut state::ParticleSpawnerState,
) {
    let ClientboundLightUpdate {
        x: chunk_x_pos,
        z: chunk_z_pos,
        light_data,
    } = packet;
    if state::world::checked_mapblock(*chunk_x_pos, 0, *chunk_z_pos).is_none() {
        return;
    }
    let Some(geometry) = ChunkGeometry::current(mc_client) else {
        return;
    };
    let is_nether = player_state.current_dimension == Dimensions::Nether;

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

    // collect block states
    let mut section_nodes: Vec<(usize, [BlockState; 4096])> = Vec::new();
    {
        let Ok(world_lock) = mc_client.world() else {
            return;
        };
        let world = world_lock.read();
        if !chunk_is_loaded(&world, *chunk_x_pos, *chunk_z_pos) {
            warn!(
                "Got S2C LightUpdate for unloaded chunk {}|{}, skipping",
                chunk_x_pos, chunk_z_pos
            );
            return;
        }
        for (section_index, r) in resolved.iter().enumerate() {
            if r.is_none() {
                continue;
            }
            let section_base_y = (section_light.base_chunk_y as i32 + section_index as i32) * 16;
            let mut nodearr: [BlockState; 4096] = [BlockState::AIR; 4096];
            for z in 0..16 {
                for y in 0..16 {
                    for x in 0..16 {
                        let block_pos = BlockPos {
                            x: (*chunk_x_pos * 16) + x as i32,
                            y: section_base_y + y as i32,
                            z: (*chunk_z_pos * 16) + z as i32,
                        };
                        nodearr[x + (y * 16) + (z * 256)] =
                            world.get_block_state(block_pos).unwrap_or_default();
                    }
                }
            }
            section_nodes.push((section_index, nodearr));
        }
    }

    for (section_index, nodearr) in section_nodes {
        let Some(state::SectionLighting { sky, block }) = &resolved[section_index] else {
            continue;
        };
        initialize_16node_chunk(
            state::MinecraftSectionPos {
                x: *chunk_x_pos as i16,
                y: section_light.base_chunk_y + section_index as i16,
                z: *chunk_z_pos as i16,
            },
            conn,
            nodearr,
            is_nether,
            false,
            Some(sky),
            Some(block),
            light_cache,
            media_state,
            particle_spawners,
        )
        .await;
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
            None,
            &mut proxy.light,
            &proxy.media,
            &mut proxy.particles,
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
