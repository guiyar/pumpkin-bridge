use super::world::Dimensions;
use azalea::{entity::MobEffectData, registry::builtin::MobEffect};
use std::time::Instant;

#[derive(Clone)]
pub struct PlayerState {
    // used to not attack on every left click, only on ones that aren't breaking blocks
    pub next_click_no_attack: bool,
    // used to only attack on the rising edge, not constantly
    pub previous_dig_held: bool,
    // (potion_effect, ends_at, flags) on the client
    // used to update the formspec each tick
    pub client_effects: Vec<(MobEffect, Instant, MobEffectData)>,
    // used to determine if a HP change should trigger a damage effect flash
    pub mt_last_known_health: u16,
    // used to determine if the air supply bar should change
    pub mc_last_air_supply: u32,
    // used to avoid regenerating the cropped xp bar texture on every xp change
    pub mc_last_xp_width: u32,
    pub mc_last_xp_level: u32,
    pub current_dimension: Dimensions,
    pub world_name: Option<azalea::world::WorldName>,
    // stuff for input edges
    pub is_sneaking: bool,
    pub mt_max_speed: f32,
    // (height, eye height) of the collision box last sent to the client
    pub mt_dimensions: (f32, f32),
    pub has_moved_since_sync: bool,
    pub keys_pressed: u32,
    // used to tolerate slight position differences, resulting in far smoother movement
    pub mt_clientside_pos: LuantiNodePosition,
    // TODO remove this trash, use ECS instead
    pub players: Vec<String>, // names of all players
    pub client_rotation: LuantiRotation,
}

impl Default for PlayerState {
    fn default() -> Self {
        PlayerState {
            next_click_no_attack: false,
            previous_dig_held: false,
            client_effects: Vec::new(),
            mt_last_known_health: 0,
            mc_last_air_supply: 0,
            mc_last_xp_width: 0,
            mc_last_xp_level: 0,
            current_dimension: Dimensions::Overworld,
            world_name: None,
            is_sneaking: false,
            mt_max_speed: 4.317,
            mt_dimensions: crate::s2c::entities::STANDING_DIMENSIONS,
            has_moved_since_sync: true,
            keys_pressed: 0,
            mt_clientside_pos: LuantiNodePosition::default(),
            //TODO remove these, use ECS
            players: Vec::new(),
            client_rotation: LuantiRotation::default(),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct LuantiNodePosition(glam::Vec3);

#[derive(Clone, Copy)]
pub struct LuantiWirePosition(glam::Vec3);

#[derive(Clone, Copy, Default)]
pub struct LuantiRotation {
    pub yaw: f32,
    pub pitch: f32,
}

impl LuantiNodePosition {
    pub fn from_minecraft(position: azalea::Vec3) -> Self {
        Self(glam::vec3(
            crate::utils::mirror_pos(position.x as f32),
            crate::utils::align_pos(position.y as f32),
            crate::utils::align_pos(position.z as f32),
        ))
    }

    pub fn wire(self) -> LuantiWirePosition {
        LuantiWirePosition(self.0 * 10.0)
    }

    pub fn components(self) -> glam::Vec3 {
        self.0
    }
}

impl LuantiWirePosition {
    pub fn from_packet(position: glam::Vec3) -> Self {
        Self(position)
    }

    pub fn nodes(self) -> LuantiNodePosition {
        LuantiNodePosition(self.0 / 10.0)
    }

    pub fn into_packet(self) -> glam::Vec3 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minecraft_position_keeps_mirroring_and_wire_scale() {
        let nodes = LuantiNodePosition::from_minecraft(azalea::Vec3::new(-15.5, 65.5, 1.5));
        assert_eq!(nodes.wire().into_packet(), glam::vec3(150.0, 650.0, 10.0));
        assert_eq!(nodes.wire().nodes().components(), nodes.components());
    }
}
