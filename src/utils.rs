/*
 * This file contains shared functions, for example logging
 */

use crate::s2c;
use crate::settings;
use crate::state;

use azalea::BlockPos;
use azalea::Client;
use azalea::block::BlockState;
use azalea::core::{aabb::Aabb, position::Vec3};
use azalea::events::Event;
use azalea::protocol::common::bitset::BitSet;
use azalea::protocol::packets::game::ClientboundGamePacket;
use azalea::registry::builtin::{BlockKind, EntityKind};
use azalea::registry::item::ItemStack;
use luanti_core::ContentId;
use luanti_core::MapNode;
use rand::RngExt;
use s2c::media::LuantiTexture;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::LazyLock;

use glam::Vec3 as v3f;

// modified version of the liang-barsky line clipping algo
// adapted to work in 3d and also to return a simple boolean indicating if the line clips at all.
// also makes the bounding box a little higher to account for some weird graphics
pub fn liang_barsky_3d(mut bb: Aabb, line_a: Vec3, line_b: Vec3) -> bool {
    let mut t0 = 0.0;
    let mut t1 = 1.0;

    bb.max.y += 1.0;
    bb.min.y -= 0.5;

    let dx = line_b.x - line_a.x;
    let dy = line_b.y - line_a.y;
    let dz = line_b.z - line_a.z;

    let clipping_edges = [
        (-dx, line_a.x - bb.min.x.min(bb.max.x)),
        (dx, bb.max.x.max(bb.min.x) - line_a.x),
        (-dy, line_a.y - bb.min.y.min(bb.max.y)),
        (dy, bb.max.y.max(bb.min.y) - line_a.y),
        (-dz, line_a.z - bb.min.z.min(bb.max.z)),
        (dz, bb.max.z.max(bb.min.z) - line_a.z),
    ];
    for &(p, q) in &clipping_edges {
        if p == 0.0 && q < 0.0 {
            return false;
        }
        let r = q / p;
        if p < 0.0 {
            if r > t1 {
                return false;
            }
            if r > t0 {
                t0 = r;
            }
        } else if p > 0.0 {
            if r < t0 {
                return false;
            }
            if r < t1 {
                t1 = r;
            }
        }
    }
    t0 < t1
}

pub fn normalize_angle(angle: f32) -> f32 {
    let mut normalized_angle = angle % 360.0;
    if normalized_angle < 0.0 {
        normalized_angle += 360.0;
    }
    normalized_angle
}

// translate between luanti/minecraft
// the two programs disagree on X handedness, so a bunch of stuff needs converting

// MC uses block corners, luanti uses centers
// irrelevant for the map, but entities need this converted
// also do handedness change
pub fn mirror_pos(x: f32) -> f32 {
    -x - 0.5
}

// block-grid alignment
pub fn align_pos(v: f32) -> f32 {
    v - 0.5
}

/// mirror an integer block/chunk-index X coordinate, staying aligned to 16-node chunk boundaries
pub fn mirror_block_pos(x: i32) -> i32 {
    -x - 1
}

/// mirror a direction-like (velocity, accel)
pub fn mirror_vec(x: f32) -> f32 {
    -x
}

/// mirror a yaw angle in degrees
pub fn mirror_yaw(yaw: f32) -> f32 {
    -yaw
}

pub fn allocate_id(
    serverside_id: azalea::core::entity_id::MinecraftEntityId,
    entity_state: &mut state::EntityState,
) -> Option<state::entities::LuantiObjectId> {
    // pick smallest range
    let i_smallest_range = entity_state
        .c_alloc_id_ranges
        .iter()
        .enumerate()
        .min_by_key(|&(_, &(start, end))| end - start)
        .map(|(index, _)| index)?;
    // pick new ID
    let clientside_id: u16 = entity_state.c_alloc_id_ranges[i_smallest_range].0;
    // resize range
    if entity_state.c_alloc_id_ranges[i_smallest_range].0
        == entity_state.c_alloc_id_ranges[i_smallest_range].1
    {
        entity_state.c_alloc_id_ranges.remove(i_smallest_range);
    } else {
        entity_state.c_alloc_id_ranges[i_smallest_range].0 += 1;
    }
    // add ID pair to maps, return
    let clientside_id = state::entities::LuantiObjectId::from_packet(clientside_id);
    entity_state
        .entity_id_map
        .insert(serverside_id, clientside_id);
    Some(clientside_id)
}

pub fn free_id(
    serverside_id: azalea::core::entity_id::MinecraftEntityId,
    entity_state: &mut state::EntityState,
) {
    // remove from maps
    let id_pair = entity_state.entity_id_map.remove_by_left(&serverside_id);
    entity_state
        .entities_update_scheduled
        .retain(|x| *x != serverside_id); // may be scheduled several times
    // HeadYaw lives on the ECS entity itself (see state::HeadYaw), azalea drops it
    // along with everything else when it despawns the entity for us
    // add new range and re-optimize the ranges
    if let Some((_, clientside_id)) = id_pair {
        let clientside_id = clientside_id.into_packet();
        entity_state
            .c_alloc_id_ranges
            .push((clientside_id, clientside_id));
        defrag_ranges(entity_state);
    }
    // drop any leftover appearance bookkeeping for the freed entity
    entity_state
        .appearance_update_scheduled
        .retain(|x| *x != serverside_id);
    entity_state.entity_appearance.remove(&serverside_id);
}

fn defrag_ranges(entity_state: &mut state::EntityState) {
    entity_state.c_alloc_id_ranges.sort_by_key(|r| r.0);
    let mut index_lim = entity_state.c_alloc_id_ranges.len() - 1;
    let mut p = entity_state.c_alloc_id_ranges[0];
    let mut r_index: usize = 1;
    loop {
        if r_index > index_lim {
            break;
        }
        let r = entity_state.c_alloc_id_ranges[r_index];
        if r.0 == p.1 + 1 {
            entity_state.c_alloc_id_ranges[r_index - 1].1 = r.1;
            entity_state.c_alloc_id_ranges.remove(r_index);
            index_lim -= 1;
            p = (p.0, r.1);
        } else {
            p = r;
            r_index += 1;
        }
    }
}

pub fn texture_from_itemstack(item: &ItemStack, media_state: &state::MediaState) -> String {
    match item {
        ItemStack::Empty => String::from("blank.png"),
        ItemStack::Present(slot_data) => {
            let item_name = slot_data.kind.to_string();
            if let Some(texture) = media_state.item_texture_map.get(&item_name) {
                return texture.to_luanti_safe();
            }
            s2c::media::lookup_block_mapping(&media_state.block_texture_map, &item_name, "")
                .map(s2c::media::BlockMapping::to_safe_cube)
                .unwrap_or_else(|| "unknown_item.png".into())
        }
    }
}

// Builds the "prop1=val1,prop2=val2" (alphabetic)
// used in scripts/texture_maps.py to key extra_data/block_texture_map.json
pub fn variant_key_from_state(state: BlockState) -> String {
    let mut properties: Vec<(&str, &str)> = state.to_trait().property_map().into_iter().collect();
    properties.sort_unstable();
    properties
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(",")
}

pub fn state_to_node(
    state: BlockState,
    cave_air_glow: bool,
    light: state::LightLevels,
    media_state: &state::MediaState,
) -> MapNode {
    let content_id: ContentId;
    let state::LightLevels {
        sky: day,
        block: block_light,
    } = light;
    let param1: u8 = (day & 0x0f) | ((block_light & 0x0f) << 4);
    let mut param2: u8 = 0;

    if state.is_air() {
        content_id = ContentId::AIR;
    } else if (BlockKind::from(state) == BlockKind::CaveAir) && cave_air_glow {
        content_id = ContentId(120); // custom node: glowing_air, used in nether
    } else {
        content_id = *media_state
            .state_content_ids
            .get(state.id() as usize)
            .unwrap_or(&ContentId(125)); // 125 is engine reserved for unknown

        // Water/lava: all flowing (non-source) states share one content id
        // surface height uses param2 low 3 bits (CPT2_FLOWINGLIQUID)
        // MC's level 0 is the source (no param2)
        // 1-15 is flowing, where the param2 low 3 bits are the height
        // bit 3 marks a falling column
        let kind = BlockKind::from(state);
        if kind == BlockKind::Water || kind == BlockKind::Lava {
            let raw_level: u8 = state
                .to_trait()
                .get_property("level")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            if raw_level != 0 {
                let base = raw_level & 0x07;
                param2 = 7u8.saturating_sub(base);
            }
        }
    }

    MapNode {
        content_id,
        param1,
        param2,
    }
}

// Decode the minecraft section light into per-section light levels
// out is indexed like state_arr and light cache
pub fn decode_light_layers(
    layers: &[Box<[u8]>],
    y_mask: &BitSet,
    empty_y_mask: &BitSet,
    num_sections: usize,
) -> (Vec<[u8; 4096]>, Vec<bool>) {
    let mut out: Vec<[u8; 4096]> = vec![[0u8; 4096]; num_sections];
    let mut touched: Vec<bool> = vec![false; num_sections];

    // sections reported as fully dark have no layer data
    for bit in light_mask_bits(empty_y_mask) {
        let section_index = (bit as i32) - 1;
        if section_index >= 0 && (section_index as usize) < num_sections {
            touched[section_index as usize] = true;
        }
    }

    // Walk set bits in ascending order: the i-th set bit maps to layers[i]
    for (layer_idx, bit) in light_mask_bits(y_mask).enumerate() {
        if layer_idx >= layers.len() || layers[layer_idx].len() != 2048 {
            break;
        }
        let data: &[u8] = &layers[layer_idx];
        // mask bit -> world section index (bit - 1)
        let section_index = (bit as i32) - 1;
        if section_index < 0 || section_index >= num_sections as i32 {
            continue;
        }
        let local_section = section_index as usize;
        touched[local_section] = true;
        let levels = &mut out[local_section];
        for y in 0..16usize {
            for z in 0..16usize {
                for x in (0..16usize).step_by(2) {
                    let byte = data[((y * 16 + z) * 8) + (x / 2)];
                    let i_lo = x + y * 16 + z * 256;
                    let i_hi = (x + 1) + y * 16 + z * 256;
                    levels[i_lo] = byte & 0xF;
                    levels[i_hi] = (byte >> 4) & 0xF;
                }
            }
        }
    }
    (out, touched)
}

fn light_mask_bits(mask: &BitSet) -> impl Iterator<Item = usize> + '_ {
    mask.data.iter().enumerate().flat_map(|(index, byte)| {
        (0..8)
            .filter(move |bit| byte & (1 << bit) != 0)
            .map(move |bit| index * 8 + bit)
    })
}

#[cfg(test)]
#[test]
fn light_masks_use_wire_byte_order_and_skip_padding_sections() {
    let mask = BitSet {
        data: Box::new([0b0000_0011, 0b0000_0010]),
    };
    let empty = BitSet {
        data: Box::new([0b0000_0100]),
    };
    let layers: Vec<Box<[u8]>> = [0x11, 0x32, 0x54]
        .into_iter()
        .map(|value| vec![value; 2048].into_boxed_slice())
        .collect();
    let (decoded, touched) = decode_light_layers(&layers, &mask, &empty, 9);
    assert_eq!(
        touched,
        [true, true, false, false, false, false, false, false, true]
    );
    assert_eq!(&decoded[0][..2], &[2, 3]);
    assert_eq!(&decoded[1][..2], &[0, 0]);
    assert_eq!(&decoded[8][..2], &[4, 5]);
}

pub fn vec3_to_v3f(input_vector: &Vec3, scale: i32) -> v3f {
    // loss of precision, f64 -> f32
    let Vec3 {
        x: xf64,
        y: yf64,
        z: zf64,
    } = input_vector;
    v3f {
        x: (*xf64 * scale as f64) as f32,
        y: (*yf64 * scale as f64) as f32,
        z: (*zf64 * scale as f64) as f32,
    }
}

pub fn get_colormap(texture: &LuantiTexture) -> Option<(u8, u8, u8)> {
    // use the "Plains" texture. per-biome textures dont really work in mt afaik
    // https://minecraft.fandom.com/wiki/Color#Block_and_fluid_colors - what blocks use the colormaps
    // https://minecraft.fandom.com/wiki/Block_colors                 - what colors are to be used
    let r_texture = texture.to_luanti_safe();
    let name = r_texture.as_str();
    let grass_group = [
        "block-grass_block_top.png",
        "block-grass_block_side_overlay.png",
        "block-short_grass.png",
        "block-tall_grass_bottom.png",
        "block-tall_grass_top.png",
        "block-fern.png",
        "block-large_fern_bottom.png",
        "block-large_fern_top.png",
    ];
    if grass_group.contains(&name) {
        return Some((0x91, 0xBD, 0x59));
    }
    let foliage_group = [
        "block-oak_leaves.png",
        "block-jungle_leaves.png",
        "block-acacia_leaves.png",
        "block-dark_oak_leaves.png",
        "block-vine.png",
    ];
    if foliage_group.contains(&name) {
        return Some((0x77, 0xAB, 0x2F));
    }
    let water_group = ["block-water_still.png", "block-water_flow.png"];
    if water_group.contains(&name) {
        return Some((0x3F, 0x76, 0xE4));
    }
    let stem_group = [
        "block-attached_melon_stem.png",
        "block-attached_pumpkin_stem.png",
        "block-melon_stem.png",
        "block-pumpkin_stem.png",
        "pink_petals_stem.png",
    ];
    if stem_group.contains(&name) {
        return Some((0xE0, 0xC7, 0x1C));
    }
    // these textures are colormapped but constant for some stupid reason
    if name == "block-birch_leaves.png" {
        return Some((0x80, 0xA7, 0x55));
    }
    if name == "block-spruce_leaves.png" {
        return Some((0x61, 0x99, 0x61));
    }
    if name == "block-lily_pad.png" {
        return Some((0x20, 0x80, 0x30));
    }
    None
}

pub fn get_block_at(mc_client: &mut Client, pos: &BlockPos) -> Option<BlockKind> {
    let world_lock = mc_client.world().ok()?;
    let world = world_lock.read();
    world.get_block_state(*pos).map(BlockKind::from)
}

/// returns an empty string for 0
/// supports all enchantment levels
pub fn roman_numeral(num: u16) -> String {
    match num {
        0 => String::new(), // better for recursion
        1..=3 => "I".repeat(num as usize),
        4 => String::from("IV"),
        5..=8 => String::from("V") + &roman_numeral(num - 5),
        9 => String::from("IX"),
        10..=39 => String::from("X") + &roman_numeral(num - 10),
        40..=49 => String::from("XL") + &roman_numeral(num - 40),
        50..=89 => String::from("L") + &roman_numeral(num - 50),
        90..=99 => String::from("XC") + &roman_numeral(num - 90),
        100..=399 => String::from("C") + &roman_numeral(num - 100),
        400..=499 => String::from("CD") + &roman_numeral(num - 400),
        500..=899 => String::from("D") + &roman_numeral(num - 500),
        900..=999 => String::from("CM") + &roman_numeral(num - 900),
        1000.. => "M".repeat((num / 1000) as usize) + &roman_numeral(num % 1000),
    }
}

pub fn get_random_username() -> String {
    let hs_name = String::from(settings::HS_NAMES[rand::rng().random_range(0..26)]);
    format!("{}{:0>3}", hs_name, rand::rng().random_range(0..1000))
}

pub fn mc_packet_name(command: &Event) -> String {
    String::from(match command {
        Event::Init => "Init",
        Event::Login => "Login",
        Event::Spawn => "Spawn",
        Event::Chat(_) => "Chat",
        Event::Tick => "Tick",
        Event::Packet(packet) => return mc_game_packet_name(packet),
        Event::AddPlayer(_) => "AddPlayer",
        Event::RemovePlayer(_) => "RemovePlayer",
        Event::UpdatePlayer(_) => "UpdatePlayer",
        Event::Death(_) => "Death",
        Event::KeepAlive(_) => "KeepAlive",
        Event::Disconnect(_) => "Disconnect",
        _ => "Unknown", // should be exhaustive idk what the compiler wants here
    })
}

pub fn mc_game_packet_name(packet: &ClientboundGamePacket) -> String {
    // There are 117 possible cases here
    // pattern matching would get really boring
    let s = format!("{:?}", packet);
    s.split('(')
        .next() // data variants
        .unwrap_or(&s)
        .to_owned()
}

// Helpers for extra_data/entity_info.json
#[derive(Debug, Clone, Deserialize)]
pub enum SwivelAxis {
    Y,
    Z,
}

// entity_info allows offsetting head yaw
fn default_head_phase() -> f32 {
    0.0
}
// and body yaw
fn default_body_phase() -> f32 {
    0.0
}

#[derive(Debug, Clone, Deserialize)]
pub struct SwivelInfo {
    pub bone: String,
    pub axis: SwivelAxis,
    #[serde(default = "default_head_phase")]
    pub phase: f32,
}

// what an entity visual is made of
// required on all the entries in entity_info
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VisualKind {
    /// a plain texture
    Texture,
    /// 6 textures in a cube
    Block,
    /// a .b3d model with texture slots
    Model,
}

// all optional here, as variants compose on the base
// does mean that invalid base entries need to be caught, but still cool to use one type
//
// Textures are a list of texture slots, with each slot defining a base texture and any number of overlays
// (or an empty base texture, to just compose overlays onto the real base (for variants (hey cool i love nesting parens)))
#[derive(Debug, Deserialize)]
pub(crate) struct RawEntityInfo {
    #[serde(rename = "type")]
    pub(crate) visual: Option<VisualKind>,
    pub(crate) model: Option<String>,
    pub(crate) textures: Option<Vec<Vec<String>>>,
    pub(crate) size: Option<[f32; 3]>,
    head_swivel: Option<SwivelInfo>,
    #[serde(default = "default_body_phase")]
    body_phase: f32,
}

// split in two files purely for readability
// entity_info holds basic info per entity kind, entity_variants has variants (surprisingly)
#[expect(
    clippy::expect_used,
    reason = "Compile-time entity mapping files must match the bundled schema"
)]
static ENTITY_INFO: LazyLock<HashMap<String, RawEntityInfo>> = LazyLock::new(|| {
    let base_data = include_str!("../extra_data/entity_info.json");
    let variants_data = include_str!("../extra_data/entity_variants.json");
    let mut info: HashMap<String, RawEntityInfo> =
        serde_json::from_str(base_data).expect("extra_data/entity_info.json is invalid");
    let variants: HashMap<String, RawEntityInfo> =
        serde_json::from_str(variants_data).expect("extra_data/entity_variants.json is invalid");
    let (base_len, variants_len) = (info.len(), variants.len());
    info.extend(variants);
    assert_eq!(
        info.len(),
        base_len + variants_len,
        "extra_data/entity_info.json and entity_variants.json have overlapping keys"
    );
    info
});

#[expect(
    clippy::expect_used,
    reason = "The build script checks the bundled fallback entry"
)]
fn entity_info(entity: EntityKind) -> &'static RawEntityInfo {
    ENTITY_INFO.get(entity.to_str()).unwrap_or_else(|| {
        ENTITY_INFO
            .get("_default")
            .expect("extra_data/entity_info.json missing a \"_default\" entry")
    })
}

// raw lookup by literal key (bare or "kind+variant")
// shouldn't be used to do anything but implement the fallback-having lookup
pub(crate) fn entity_info_by_key(key: &str) -> Option<&'static RawEntityInfo> {
    ENTITY_INFO.get(key)
}

pub fn get_head_swivel(entity: EntityKind) -> Option<SwivelInfo> {
    entity_info(entity).head_swivel.clone()
}

pub fn get_body_phase(entity: EntityKind) -> f32 {
    entity_info(entity).body_phase
}

#[cfg(test)]
mod boundary_tests {
    use super::*;

    #[test]
    fn missing_world_is_an_unavailable_block() {
        let mut world = bevy_ecs::world::World::new();
        let entity = world.spawn_empty().id();
        let mut client = Client::new(entity, std::sync::Arc::new(world.into()));
        assert!(get_block_at(&mut client, &BlockPos::new(0, 0, 0)).is_none());
    }
}

#[cfg(test)]
#[test]
fn truncated_light_layer_leaves_section_untouched() {
    let mask = BitSet {
        data: Box::new([0b10]),
    };
    let empty = BitSet { data: Box::new([]) };
    let (decoded, touched) =
        decode_light_layers(&[vec![255; 2047].into_boxed_slice()], &mask, &empty, 1);
    assert_eq!(touched, [false]);
    assert_eq!(decoded[0], [0; 4096]);
}
