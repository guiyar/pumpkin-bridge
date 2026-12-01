use super::super::state::MediaState;
use crate::s2c;
use crate::s2c::media::{BlockMapping, MISSING_BLOCK_MAPPING, lookup_block_mapping};
use crate::utils;
use azalea::block::BlockState;
use azalea::physics::collision::BlockWithShape;
use azalea::registry::builtin::{BlockKind, ItemKind};
use azalea::registry::item::MaxStackSizeExt;
use azalea::registry::item::components::{Food, MaxDamage};
use azalea::registry::item::default_components::get_default_component;
use log::*;
use luanti_protocol::LuantiConnection;
use luanti_protocol::commands::server_to_client;
use luanti_protocol::commands::server_to_client::ItemAlias;
use luanti_protocol::commands::server_to_client::ItemDef;
use luanti_protocol::commands::server_to_client::ItemImageDef;
use luanti_protocol::commands::server_to_client::ItemType;
use luanti_protocol::commands::server_to_client::ItemdefList;
use luanti_protocol::commands::server_to_client::ToClientCommand;
use luanti_protocol::commands::server_to_client::TouchInteraction;
use luanti_protocol::types::{
    self, AlignStyle, ContentFeatures, DrawType, Inventory, InventoryEntry, InventoryList,
    ItemStackUpdate, LiquidType, ParamType, ParamType2, PointabilityType, SColor, SoundSpec,
    TileAnimationParams, TileDef,
};
use std::collections::HashMap;

use glam::Vec2 as v2f;
use glam::Vec3 as v3f;

// Luanti IDs below this are reserved (Unknown/Air/Ignored) or used by hacks (glowing air).
pub const CONTENT_ID_OFFSET: u16 = 128;

#[derive(Clone)]
pub enum HeartDisplay {
    Absorb,
    Normal,
    Poison,
    Wither,

    NoChange, // special value: do not change the heart texture
}

#[derive(Clone)]
pub enum FoodDisplay {
    Normal,
    Hunger,

    NoChange,
}

// Send nodedefs
pub async fn register_nodes(
    luanti_conn: &mut LuantiConnection,
    media_state: &mut MediaState,
    texture_pack_res: crate::settings::TextureResolution,
) {
    let _ = luanti_conn.send(get_node_def_command(texture_pack_res, media_state).await);
}

// Send itemdefs
pub async fn register_items(luanti_conn: &mut LuantiConnection, media_state: &MediaState) {
    debug!("Sending S2C Itemdef");
    let _ = luanti_conn.send(get_item_def_command(media_state).await);
}

// to send after ClientReady
pub fn register_misc_late(luanti_conn: &mut LuantiConnection) {
    debug!("Sending S2C Hotbar Definition");
    let _ = luanti_conn.send(set_hotbar_size());
    let _ = luanti_conn.send(set_hotbar_texture());
    let _ = luanti_conn.send(set_hotbar_selected());

    debug!("Sending S2C HUD Flags");
    let _ = luanti_conn.send(set_hud_flags());

    debug!("Sending S2C Inventory Data");
    let _ = luanti_conn.send(empty_inventory());

    debug!("Sending S2C various sky/lighting-related commands");
    for rule_def in get_sky_stuff() {
        let _ = luanti_conn.send(rule_def);
    }
}

// Send HUD definitions and various stuff (MovementSpec, day/night definition etc)
pub fn register_rules(luanti_conn: &mut LuantiConnection) {
    debug!("Sending S2C MovementSpec");
    luanti_conn.send(held_movement()).ok();

    debug!("Sending S2C SetPriv");
    let _ = luanti_conn.send(get_defaultpriv());

    debug!("Sending S2C AddHUD (HealthBar)");
    let _ = luanti_conn.send(add_healthbar());
    debug!("Sending S2C AddHUD (FoodBar)");
    let _ = luanti_conn.send(add_foodbar());
    debug!("Sending S2C AddHUD (AirBar)");
    let _ = luanti_conn.send(add_airbar());
    debug!("Sending S2C AddHUD (Subtitles)");
    let _ = luanti_conn.send(add_subtitlebox());
    debug!("Sending S2C AddHUD (Effects)");
    let _ = luanti_conn.send(add_effect_img());
    debug!("Sending S2C AddHUD (Hotbar)");
    let _ = luanti_conn.send(add_hudbar());
    debug!("Sending S2C AddHUD (XPBar)");
    let _ = luanti_conn.send(add_xpbar_bg());
    let _ = luanti_conn.send(add_xpbar());
    debug!("Sending S2C AddHUD (XPLevel)");
    let _ = luanti_conn.send(add_xplevel());

    debug!("Sending S2C Formspec (Inventory)");
    let _ = luanti_conn.send(get_inventory_formspec(PLAYER_INV_FORMSPEC));

    debug!("Sending S2C CsmRestrictions");
    let _ = luanti_conn.send(get_csmrestrictions());
}

// misc GUI/formspec stuff
#[derive(Clone, Copy)]
pub struct HudId(u32);

impl HudId {
    pub fn into_packet(self) -> u32 {
        self.0
    }
}

pub const HEALTHBAR_ID: HudId = HudId(0);
pub const FOODBAR_ID: HudId = HudId(1);
pub const AIRBAR_ID: HudId = HudId(2);
pub const SUBTITLE_ID: HudId = HudId(3);
pub const EFFECTS_ID: HudId = HudId(4);
pub const HOTBAR_ID: HudId = HudId(5);
pub const XPBAR_BG_ID: HudId = HudId(6);
pub const XPBAR_ID: HudId = HudId(7);
pub const XPLEVEL_ID: HudId = HudId(8);

// cropped to fill the bar
pub const XPBAR_TEXTURE: &str = "gui-sprites-hud-experience_bar_progress.png";

pub const PLAYER_INV_FORMSPEC: &str = "\
formspec_version[7]
size[12,11.3]
background[0,0;17.45,17.45;gui-container-inventory.png]
style_type[list;spacing=0.135,0.135;size=1.09,1.09;border=false]
listcolors[#0000;#0002]
list[current_player;armor;0.55,0.575;1,4]
list[current_player;craft;6.7,1.26;2,2]
list[current_player;craftpreview;10.5,1.9;1,1]
list[current_player;offhand;5.29,4.25;1,1]
list[current_player;main;0.55,9.7;9,1]
list[current_player;main;0.55,5.75;9,3;9]
list[current_player;container;0,0;0,0]
";

// list[current_player; _NAME_ ; x,y ; size_x,size_y;]
pub const ALL_INV_FIELDS: [&str; 6] = [
    "main",
    "armor",
    "offhand",
    "craft",
    "craftpreview",
    "container",
]; // container is dynamic in size

pub const HOTBAR_SIZE: i32 = 9;

pub fn set_hotbar_size() -> ToClientCommand {
    ToClientCommand::HudSetParam(Box::new(server_to_client::HudSetParamSpec {
        value: types::HudSetParam::SetHotBarItemCount(HOTBAR_SIZE),
    }))
}

pub fn set_hotbar_texture() -> ToClientCommand {
    ToClientCommand::HudSetParam(Box::new(server_to_client::HudSetParamSpec {
        value: types::HudSetParam::SetHotBarImage(String::from("gui-sprites-hud-hotbar.png")),
    }))
}

pub fn set_hotbar_selected() -> ToClientCommand {
    ToClientCommand::HudSetParam(Box::new(server_to_client::HudSetParamSpec {
        value: types::HudSetParam::SetHotBarSelectedImage(String::from(
            "gui-sprites-hud-hotbar_selection.png",
        )),
    }))
}

pub fn set_hud_flags() -> ToClientCommand {
    ToClientCommand::HudSetFlags(Box::new(server_to_client::HudSetFlagsSpec {
        flags: types::HudFlags {
            hotbar_visible: true,
            healthbar_visible: true,
            crosshair_visible: true,
            wielditem_visible: true,
            breathbar_visible: false, // tick.rs updates that
            minimap_visible: false,
            minimap_radar_visible: false,
            basic_debug: true,
            chat_visible: true,
        },
        // which of the above should be applied (all)
        mask: types::HudFlags {
            hotbar_visible: true,
            healthbar_visible: true,
            crosshair_visible: true,
            wielditem_visible: true,
            breathbar_visible: true,
            minimap_visible: true,
            minimap_radar_visible: true,
            basic_debug: true,
            chat_visible: true,
        },
    }))
}

// Values here mostly from copying Mineclonia, should not need adjustments
pub fn get_sky_stuff() -> [ToClientCommand; 7] {
    [
        ToClientCommand::SetLighting(Box::new(server_to_client::SetLightingSpec {
            lighting: types::Lighting {
                shadow_intensity: 0.33,
                saturation: 1.1,
                exposure: types::AutoExposure {
                    luminance_min: -3.5,
                    luminance_max: -2.5,
                    exposure_correction: 0.33,
                    speed_dark_bright: 1500.0,
                    speed_bright_dark: 700.0,
                    center_weight_power: 1.0,
                },
                volumetric_light_strength: 0.3,
                shadow_tint: SColor::new(255, 0, 0, 0),
                shadow_direction: v3f::ZERO,
                bloom_intensity: 0.05,
                bloom_strength_factor: 1.0,
                bloom_radius: 1.0,
            },
        })),
        ToClientCommand::SetSky(Box::new(server_to_client::SetSkyCommand {
            params: server_to_client::SkyboxParams {
                bgcolor: SColor::new(255, 255, 255, 255),
                clouds: true,
                fog_sun_tint: SColor::new(255, 255, 95, 51),
                fog_moon_tint: SColor::new(255, 255, 255, 255),
                fog_tint_type: String::from("custom"),
                data: server_to_client::SkyboxData::Color(types::SkyColor {
                    day_sky: SColor::new(255, 124, 163, 255),
                    day_horizon: SColor::new(255, 192, 216, 255),
                    dawn_sky: SColor::new(255, 124, 163, 255),
                    dawn_horizon: SColor::new(255, 192, 216, 255),
                    night_sky: SColor::new(255, 0, 0, 0),
                    night_horizon: SColor::new(255, 74, 103, 144),
                    indoors: SColor::new(255, 192, 216, 255),
                }),
                r#type: String::from("regular"),
                body_orbit_tilt: 0.0,
                fog_distance: -1,
                fog_start: -1.0,
                fog_color: SColor::new(0, 0, 0, 0),
                auto_dim_skybox: None,
            },
        })),
        ToClientCommand::SetSun(Box::new(server_to_client::SetSunSpec {
            sun: types::SunParams {
                visible: true,
                texture: String::from("environment-celestial-sun.png"),
                tonemap: String::from(""),
                sunrise: String::from(""),
                sunrise_visible: true,
                scale: 1.0,
            },
        })),
        ToClientCommand::SetMoon(Box::new(server_to_client::SetMoonSpec {
            moon: types::MoonParams {
                visible: true,
                texture: String::from("environment-celestial-moon-full_moon.png"),
                tonemap: String::from(""),
                scale: 3.75,
            },
        })),
        ToClientCommand::SetStars(Box::new(server_to_client::SetStarsSpec {
            stars: types::StarParams {
                visible: true,
                count: 1000,
                starcolor: SColor::new(105, 235, 235, 255),
                scale: 1.0,
                day_opacity: Some(0.0),
                star_seed: None,
            },
        })),
        ToClientCommand::CloudParams(Box::new(server_to_client::CloudParamsSpec {
            density: 0.4,
            color_bright: SColor::new(229, 240, 240, 255),
            color_ambient: SColor::new(0, 0, 0, 255),
            height: 196.0, // :3
            thickness: 4.0,
            speed: v2f::new(-2.0, 0.0),
            color_shadow: SColor::new(255, 204, 204, 204),
        })),
        ToClientCommand::OverrideDayNightRatio(Box::new(
            server_to_client::OverrideDayNightRatioSpec {
                do_override: false,
                day_night_ratio: 0,
            },
        )),
    ]
}

pub fn empty_inventory() -> ToClientCommand {
    ToClientCommand::Inventory(Box::new(server_to_client::InventorySpec {
        inventory: Inventory {
            entries: vec![
                InventoryEntry::Update(InventoryList {
                    name: String::from("main"),
                    width: 0,
                    items: vec![ItemStackUpdate::Empty; 36],
                }),
                InventoryEntry::Update(InventoryList {
                    name: String::from("armor"),
                    width: 0,
                    items: vec![ItemStackUpdate::Empty; 4],
                }),
                InventoryEntry::Update(InventoryList {
                    name: String::from("offhand"),
                    width: 0,
                    items: vec![ItemStackUpdate::Empty],
                }),
                InventoryEntry::Update(InventoryList {
                    name: String::from("craft"),
                    width: 3,
                    items: vec![ItemStackUpdate::Empty; 4],
                }),
                InventoryEntry::Update(InventoryList {
                    name: String::from("craftpreview"),
                    width: 0,
                    items: vec![ItemStackUpdate::Empty],
                }),
            ],
        },
        skip_wield_anim: false,
    }))
}

pub fn add_healthbar() -> ToClientCommand {
    ToClientCommand::Hudadd(Box::new(server_to_client::HudaddSpec {
        server_id: HEALTHBAR_ID.into_packet(),
        typ: 2,
        pos: v2f { x: 0.5, y: 1.0 },
        name: String::from(""),
        scale: v2f { x: 0.0, y: 0.0 },
        text: String::from("gui-sprites-hud-heart-full.png"),
        number: 20,
        item: 20,
        dir: 0,
        align: v2f { x: 0.0, y: 0.0 },
        offset: v2f {
            x: -265.0,
            y: -102.0,
        },
        world_pos: v3f::ZERO,
        size: v2f { x: 24.0, y: 24.0 },
        z_index: Some(0),
        text2: Some(String::from("gui-sprites-hud-heart-container.png")),
        style: Some(0),
        flags: None,
    }))
}

pub fn add_foodbar() -> ToClientCommand {
    ToClientCommand::Hudadd(Box::new(server_to_client::HudaddSpec {
        server_id: FOODBAR_ID.into_packet(),
        typ: 2,
        pos: v2f { x: 0.5, y: 1.0 },
        name: String::from(""),
        scale: v2f { x: 0.0, y: 0.0 },
        text: String::from("gui-sprites-hud-food_full.png"),
        number: 20,
        item: 20,
        dir: 1, // right to left
        align: v2f { x: 0.0, y: 0.0 },
        offset: v2f {
            x: 261.0,
            y: -102.0,
        },
        world_pos: v3f::ZERO,
        size: v2f { x: 24.0, y: 24.0 },
        z_index: Some(0),
        text2: Some(String::from("gui-sprites-hud-food_empty.png")),
        style: Some(0),
        flags: None,
    }))
}

pub fn add_airbar() -> ToClientCommand {
    ToClientCommand::Hudadd(Box::new(server_to_client::HudaddSpec {
        server_id: AIRBAR_ID.into_packet(),
        typ: 2,
        pos: v2f { x: 0.5, y: 1.0 },
        name: String::from(""),
        scale: v2f { x: 0.0, y: 0.0 },
        text: String::from("gui-sprites-hud-air.png"),
        number: 0, // default to not show this element
        item: 0,   // item count also gets changed when needed
        dir: 1,    // right to left
        align: v2f { x: 0.0, y: 0.0 },
        offset: v2f {
            x: 261.0,
            y: -127.0,
        },
        world_pos: v3f::ZERO,
        size: v2f { x: 24.0, y: 24.0 },
        z_index: Some(0),
        text2: Some(String::from("gui-sprites-hud-air_bursting.png")),
        style: Some(0),
        flags: None,
    }))
}

pub fn add_subtitlebox() -> ToClientCommand {
    ToClientCommand::Hudadd(Box::new(server_to_client::HudaddSpec {
        server_id: SUBTITLE_ID.into_packet(),
        typ: 1,
        pos: v2f { x: 0.5, y: 1.0 },
        name: String::from(""),
        scale: v2f { x: 0.0, y: 0.0 },
        text: String::from("-\n-"),
        number: 0, // default to not show this element
        item: 20,
        dir: 0,
        align: v2f { x: 0.0, y: 0.0 },
        offset: v2f {
            x: -265.0,
            y: -130.0,
        },
        world_pos: v3f::ZERO,
        size: v2f { x: 1.0, y: 1.0 },
        z_index: Some(0),
        text2: Some(String::new()),
        style: Some(0),
        flags: None,
    }))
}

pub fn add_effect_img() -> ToClientCommand {
    ToClientCommand::Hudadd(Box::new(server_to_client::HudaddSpec {
        server_id: EFFECTS_ID.into_packet(),
        typ: 0,
        pos: v2f { x: 1.0, y: 0.0 },
        name: String::new(),
        scale: v2f { x: 2.0, y: 2.0 },
        text: String::from(""),
        number: 0,
        item: 20,
        dir: 0,
        // offset is top-right corner
        align: v2f { x: 1.0, y: 1.0 },
        offset: v2f { x: -54.0, y: 6.0 },
        world_pos: v3f::ZERO,
        size: v2f { x: 24.0, y: 24.0 },
        z_index: Some(0),
        text2: None,
        style: None,
        flags: None,
    }))
}

pub fn add_hudbar() -> ToClientCommand {
    ToClientCommand::Hudadd(Box::new(server_to_client::HudaddSpec {
        server_id: HOTBAR_ID.into_packet(),
        typ: 8, // HUD_ELEM_HOTBAR
        pos: v2f { x: 0.5, y: 1.0 },
        name: String::new(),
        scale: v2f::ZERO,
        text: String::new(),
        number: 0,
        item: 0,
        dir: 0,
        align: v2f { x: 0.0, y: -1.0 },
        // extra padding below the hotbar
        offset: v2f { x: 0.0, y: -4.0 },
        world_pos: v3f::ZERO,
        size: v2f::ZERO,
        z_index: Some(0),
        text2: None,
        style: None,
        flags: None,
    }))
}

// two stacked images, static background and the progress bar texture
pub fn add_xpbar_bg() -> ToClientCommand {
    ToClientCommand::Hudadd(Box::new(server_to_client::HudaddSpec {
        server_id: XPBAR_BG_ID.into_packet(),
        typ: 0,
        pos: v2f { x: 0.5, y: 1.0 },
        name: String::new(),
        scale: v2f { x: 2.77, y: 2.77 },
        text: String::from("gui-sprites-hud-experience_bar_background.png"),
        number: 0,
        item: 0,
        dir: 0,
        align: v2f { x: 1.0, y: 1.0 },
        offset: v2f {
            x: -252.0,
            y: -76.0,
        },
        world_pos: v3f::ZERO,
        size: v2f::ZERO,
        z_index: Some(0),
        text2: None,
        style: None,
        flags: None,
    }))
}

pub fn add_xpbar() -> ToClientCommand {
    ToClientCommand::Hudadd(Box::new(server_to_client::HudaddSpec {
        server_id: XPBAR_ID.into_packet(),
        typ: 0,
        pos: v2f { x: 0.5, y: 1.0 },
        name: String::new(),
        scale: v2f { x: 2.77, y: 2.77 },
        text: String::new(),
        number: 0,
        item: 0,
        dir: 0,
        // pinned to the left edge, grow to the right
        align: v2f { x: 1.0, y: 1.0 },
        offset: v2f {
            x: -252.0,
            y: -76.0,
        },
        world_pos: v3f::ZERO,
        size: v2f::ZERO,
        z_index: Some(1),
        text2: None,
        style: None,
        flags: None,
    }))
}

pub fn add_xplevel() -> ToClientCommand {
    ToClientCommand::Hudadd(Box::new(server_to_client::HudaddSpec {
        server_id: XPLEVEL_ID.into_packet(),
        typ: 1,
        pos: v2f { x: 0.5, y: 1.0 },
        name: String::new(),
        scale: v2f::ZERO,
        text: String::new(),
        number: 0x0080FF20, // green
        item: 0,
        dir: 0,
        align: v2f { x: 0.0, y: 0.0 },
        offset: v2f { x: 0.0, y: -86.0 },
        world_pos: v3f::ZERO,
        size: v2f { x: 1.3, y: 1.3 },
        z_index: Some(2),
        text2: Some(String::new()),
        style: Some(0),
        flags: None,
    }))
}

pub fn get_defaultpriv() -> ToClientCommand {
    ToClientCommand::Privileges(Box::new(server_to_client::PrivilegesSpec {
        privileges: vec![String::from("interact"), String::from("shout")],
    }))
}

pub fn held_movement() -> ToClientCommand {
    let ToClientCommand::Movement(mut movement) = get_movementspec(0.0) else {
        unreachable!()
    };
    movement.gravity = 0.0;
    movement.speed_crouch = 0.0;
    movement.speed_fast = 0.0;
    movement.speed_climb = 0.0;
    movement.speed_jump = 0.0;
    movement.liquid_sink = 0.0;
    ToClientCommand::Movement(movement)
}

// 4.317 or 5.612
pub fn get_movementspec(speed: f32) -> ToClientCommand {
    ToClientCommand::Movement(Box::new(server_to_client::MovementSpec {
        acceleration_default: 2.9,
        acceleration_air: 1.2,
        acceleration_fast: 10.0,
        speed_walk: speed, //4.317, variable for sprinting (speed_fast only works if i could get the client to use it :3)
        speed_crouch: 1.295,
        speed_fast: 5.612,
        speed_climb: 2.35,
        speed_jump: 7.494, // 1.249 (height gain) * 0.6 (jump duration), *10 because it works that way idk
        liquid_fluidity: 1.13,
        liquid_fluidity_smooth: 0.5,
        liquid_sink: 23.0,
        gravity: 10.4,
    }))
}

pub fn get_inventory_formspec(formspec: &str) -> ToClientCommand {
    ToClientCommand::InventoryFormspec(Box::new(server_to_client::InventoryFormspecSpec {
        formspec: String::from(formspec),
    }))
}

pub fn get_csmrestrictions() -> ToClientCommand {
    ToClientCommand::CsmRestrictionFlags(Box::new(server_to_client::CsmRestrictionFlagsSpec {
        csm_restriction_flags: 0,
        csm_restriction_noderange: 0,
    }))
}

// constants
pub const INTERACTIVE_BLOCKS: &[BlockKind] = &[
    // opens inventory
    BlockKind::Chest,
    BlockKind::EnderChest,
    BlockKind::EnchantingTable,
    BlockKind::Anvil,
    BlockKind::Grindstone,
    BlockKind::CraftingTable,
    BlockKind::Furnace,
    BlockKind::BlastFurnace,
    BlockKind::Smoker,
    BlockKind::BrewingStand,
    BlockKind::Hopper,
    BlockKind::SmithingTable,
    BlockKind::CartographyTable,
    BlockKind::Stonecutter,
    BlockKind::Loom,
    BlockKind::Beacon,
    BlockKind::Barrel,
    BlockKind::ShulkerBox,
    BlockKind::WhiteShulkerBox,
    BlockKind::OrangeShulkerBox,
    BlockKind::MagentaShulkerBox,
    BlockKind::LightBlueShulkerBox,
    BlockKind::YellowShulkerBox,
    BlockKind::LimeShulkerBox,
    BlockKind::PinkShulkerBox,
    BlockKind::GrayShulkerBox,
    BlockKind::LightGrayShulkerBox,
    BlockKind::CyanShulkerBox,
    BlockKind::PurpleShulkerBox,
    BlockKind::BlueShulkerBox,
    BlockKind::BrownShulkerBox,
    BlockKind::GreenShulkerBox,
    BlockKind::RedShulkerBox,
    BlockKind::BlackShulkerBox,
    // changes own state
    BlockKind::Lever,
    BlockKind::Comparator,
    BlockKind::Repeater,
    BlockKind::RedstoneOre,
    BlockKind::RedstoneWire,
    BlockKind::OakButton,
    BlockKind::SpruceButton,
    BlockKind::BirchButton,
    BlockKind::JungleButton,
    BlockKind::AcaciaButton,
    BlockKind::DarkOakButton,
    BlockKind::MangroveButton,
    BlockKind::CherryButton,
    BlockKind::BambooButton,
    BlockKind::CrimsonButton,
    BlockKind::WarpedButton,
    // other stuff
    BlockKind::WhiteBed,
    BlockKind::LightGrayBed,
    BlockKind::GrayBed,
    BlockKind::BlackBed,
    BlockKind::BrownBed,
    BlockKind::RedBed,
    BlockKind::OrangeBed,
    BlockKind::YellowBed,
    BlockKind::LimeBed,
    BlockKind::CyanBed,
    BlockKind::LightBlueBed,
    BlockKind::BlueBed,
    BlockKind::PurpleBed,
    BlockKind::MagentaBed,
    BlockKind::PinkBed,
    BlockKind::Campfire,
    BlockKind::SoulCampfire,
    BlockKind::Cauldron,
    BlockKind::Cake,
    BlockKind::CandleCake,
    BlockKind::RedCandleCake,
    BlockKind::BlueCandleCake,
    BlockKind::CyanCandleCake,
    BlockKind::GrayCandleCake,
    BlockKind::LimeCandleCake,
    BlockKind::PinkCandleCake,
    BlockKind::BlackCandleCake,
    BlockKind::BrownCandleCake,
];

pub async fn get_item_def_command(media_state: &MediaState) -> ToClientCommand {
    let mut item_definitions: Vec<ItemDef> = Vec::new();
    for item in (0..=ItemKind::MAX_ID).filter_map(|id| ItemKind::try_from(id).ok()) {
        if item == ItemKind::Air {
            continue;
        }
        let mc_name = item.to_str();
        let block = item_block(item);
        // generate inventory image
        // similar logic in utils::texture_from_itemstack (which always needs a
        // real texture string, so it keeps using inventory cubes)
        let inventory_image = if let Some(texture) = media_state.item_texture_map.get(mc_name) {
            texture.to_luanti_safe()
        } else if block.is_some_and(|block| block.to_str() == mc_name) {
            // no image: the client then renders the node registered under this
            // same name, giving slabs/stairs/nodeboxes their actual shape
            String::new()
        } else {
            lookup_block_mapping(
                &media_state.block_texture_map,
                block.map_or(mc_name, |block| block.to_str()),
                "",
            )
            .map(BlockMapping::to_safe_cube)
            .unwrap_or_else(|| "unknown_item.png".into())
        };

        item_definitions.push(generate_itemdef(item, inventory_image, block.is_some()));
    }

    let alias_definitions: Vec<ItemAlias> = vec![ItemAlias {
        name: String::from(""),
        convert_to: String::from(""),
    }];

    ToClientCommand::Itemdef(Box::new(server_to_client::ItemdefCommand {
        item_def: ItemdefList {
            itemdef_manager_version: 0, // https://github.com/minetest/minetest/blob/master/src/itemdef.cpp#L616
            defs: item_definitions,
            aliases: alias_definitions,
        },
    }))
}

fn item_block(item: ItemKind) -> Option<BlockKind> {
    Some(match item {
        ItemKind::Wheat => return None,
        ItemKind::Redstone => BlockKind::RedstoneWire,
        ItemKind::String => BlockKind::Tripwire,
        ItemKind::WheatSeeds => BlockKind::Wheat,
        ItemKind::BeetrootSeeds => BlockKind::Beetroots,
        ItemKind::PumpkinSeeds => BlockKind::PumpkinStem,
        ItemKind::MelonSeeds => BlockKind::MelonStem,
        ItemKind::Carrot => BlockKind::Carrots,
        ItemKind::Potato => BlockKind::Potatoes,
        ItemKind::CocoaBeans => BlockKind::Cocoa,
        ItemKind::SweetBerries => BlockKind::SweetBerryBush,
        ItemKind::GlowBerries => BlockKind::CaveVines,
        ItemKind::TorchflowerSeeds => BlockKind::TorchflowerCrop,
        ItemKind::PitcherPod => BlockKind::PitcherCrop,
        _ => return item.to_str().parse().ok(),
    })
}

fn generate_itemdef(item: ItemKind, inventory_image: String, placeable: bool) -> ItemDef {
    let stack_max = item.max_stack_size() as i16;
    let is_edible = get_default_component::<Food>(item).is_some();
    let mut groups: Vec<(String, i16)> = Vec::new();

    let mut item_type: ItemType = ItemType::Craft;
    if get_default_component::<MaxDamage>(item).is_some() {
        item_type = ItemType::Tool;
    } else if placeable {
        item_type = ItemType::Node;
    }

    if item_type == ItemType::Node {
        groups.push((String::from("building_block"), 1))
    }

    let sound_placeholder: SoundSpec = SoundSpec {
        name: String::from(""),
        gain: 1.0,
        pitch: 1.0,
        fade: 1.0,
    };
    ItemDef {
        version: 6, // https://github.com/minetest/minetest/blob/master/src/itemdef.cpp#L192
        item_type: item_type.clone(),
        name: item.to_str().into(),
        description: String::from(""),
        inventory_image: ItemImageDef::plain(inventory_image.clone()),
        wield_image: ItemImageDef::plain(inventory_image),
        wield_scale: v3f {
            x: 1.0,
            y: 1.0,
            z: 1.0,
        },
        stack_max,
        usable: (item_type == ItemType::Node || item_type == ItemType::Tool || is_edible),
        liquids_pointable: false,
        tool_capabilities: types::Option16::None,
        groups,
        node_placement_prediction: String::from(""),
        sound_place: sound_placeholder.clone(),
        sound_place_failed: sound_placeholder.clone(),
        range: 5.0,
        palette_image: String::from(""),
        color: SColor::new(255, 255, 255, 255),
        inventory_overlay: ItemImageDef::plain(String::from("")),
        wield_overlay: ItemImageDef::plain(String::from("")),
        short_description: String::from("Proxy fucked up, sorry!"),
        sound_use: sound_placeholder.clone(),
        sound_use_air: sound_placeholder,
        place_param2: None,
        wallmounted_rotate_vertical: false,
        touch_interaction: TouchInteraction::all_user(),
        pointabilities: types::Option16::None,
        wear_bar_params: None,
    }
}

fn placeholder_collision(state: BlockState) -> (bool, types::NodeBox) {
    let shape = state.base_collision_shape();
    if shape.is_empty() {
        return (false, types::NodeBox::Regular);
    }
    if state.is_collision_shape_full() {
        return (true, types::NodeBox::Regular);
    }
    // Minecraft shape coordinates are corner-relative and Luanti's are
    // center-relative, with the X axis mirrored by this bridge.
    let fixed = shape
        .to_aabbs()
        .into_iter()
        .map(|bounds| types::aabb3f {
            min_edge: v3f::new(
                5.0 - 10.0 * bounds.max.x as f32,
                10.0 * bounds.min.y as f32 - 5.0,
                10.0 * bounds.min.z as f32 - 5.0,
            ),
            max_edge: v3f::new(
                5.0 - 10.0 * bounds.min.x as f32,
                10.0 * bounds.max.y as f32 - 5.0,
                10.0 * bounds.max.z as f32 - 5.0,
            ),
        })
        .collect();
    (true, types::NodeBox::Fixed(types::NodeBoxFixed { fixed }))
}

// node def stuff
//
// Luanti node definitions are per content-id, not block-kind, so every BlockState
// gets resolved to its own shape in scripts/texture_maps.py, then deduplicated here.
// the resulting table is stored on MediaState for utils::state_to_node to use
pub async fn get_node_def_command(
    texture_pack_res: crate::settings::TextureResolution,
    media_state: &mut MediaState,
) -> ToClientCommand {
    let mut content_features: Vec<(u16, ContentFeatures)> = Vec::new();
    // dedup key -> content id
    let mut signature_to_id: HashMap<String, u16> = HashMap::new();
    // non default variants get "name_1" etc to have unique names
    let mut name_variant_counts: HashMap<String, u32> = HashMap::new();
    let mut state_content_ids = vec![luanti_core::ContentId(0); BlockState::MAX_STATE as usize + 1];
    let mut next_id: u32 = CONTENT_ID_OFFSET as u32;

    // each kinds default state goes first, so the first state to claim a new signature also claims the block name
    // needed to get block items to render properly
    let default_ids = (0..=BlockState::MAX_STATE).filter(|&id| {
        let Ok(state) = BlockState::try_from(id) else {
            return false;
        };
        !state.is_air() && BlockState::from(BlockKind::from(state)) == state
    });
    let mut processed = vec![false; BlockState::MAX_STATE as usize + 1];
    for raw_id in default_ids.chain(0..=BlockState::MAX_STATE) {
        if std::mem::replace(&mut processed[raw_id as usize], true) {
            continue;
        }
        let Ok(state) = BlockState::try_from(raw_id) else {
            continue;
        };
        if state.is_air() {
            continue;
        }
        let kind = BlockKind::from(state);

        let (announce_name, mut feature) = if kind == BlockKind::Water || kind == BlockKind::Lava {
            generate_liquid_feature(kind, state, texture_pack_res)
        } else {
            let block_name = kind.to_str();
            let variant_key = utils::variant_key_from_state(state);
            let feature = generate_contentfeature(
                state,
                kind,
                block_name,
                &variant_key,
                texture_pack_res,
                media_state,
            );
            (block_name.to_string(), feature)
        };

        let mut signature_source = feature.clone();
        signature_source.name = String::new();
        let signature = format!("{signature_source:?}");

        let content_id = if let Some(&id) = signature_to_id.get(&signature) {
            id
        } else {
            let id = next_id as u16;
            next_id += 1;
            let count = name_variant_counts
                .entry(announce_name.clone())
                .or_insert(0);
            feature.name = if *count == 0 {
                announce_name
            } else {
                format!("{announce_name}_{count}")
            };
            *count += 1;
            signature_to_id.insert(signature, id);
            content_features.push((id, feature));
            id
        };
        state_content_ids[raw_id as usize] = luanti_core::ContentId(content_id);
    }
    assert!(
        next_id <= u16::MAX as u32,
        "ran out of Luanti content ids ({next_id} needed, {} available)",
        u16::MAX as u32 - CONTENT_ID_OFFSET as u32
    );
    debug!(
        "Resolved {} block states into {} distinct Luanti node definitions",
        BlockState::MAX_STATE as u32 + 1,
        content_features.len()
    );
    media_state.state_content_ids = state_content_ids;

    // add a special block without MC equivalent: bridgetest:glowing_air. this block will replace cave_air in the nether.
    // because the minetest engine has no concept of dimensions, it is impossible to tell it to make air glow in the nether.
    let tiledef = TileDef {
        name: String::from("blank.png"),
        animation: TileAnimationParams::None,
        backface_culling: true,
        tileable_horizontal: false,
        tileable_vertical: false,
        color_rgb: None,
        scale: 0,
        align_style: AlignStyle::Node,
    };
    let sound_placeholder: SoundSpec = SoundSpec {
        name: String::from(""),
        gain: 1.0,
        pitch: 1.0,
        fade: 1.0,
    };
    let tiledef_sides = [
        tiledef.clone(),
        tiledef.clone(),
        tiledef.clone(),
        tiledef.clone(),
        tiledef.clone(),
        tiledef.clone(),
    ];
    content_features.push((
        120,
        ContentFeatures {
            version: 13,
            name: String::from("bridgetest:glowing_air"),
            groups: vec![(String::from(""), 1)],
            param_type: ParamType::Light,
            param_type_2: ParamType2::None,
            drawtype: DrawType::AirLike,
            mesh: String::from(""),
            visual_scale: 1.0,
            unused_six: 6,
            tiledef: tiledef_sides.clone(),
            tiledef_overlay: tiledef_sides.clone(),
            tiledef_special: tiledef_sides.to_vec(),
            alpha_for_legacy: 20,
            red: 100,
            green: 70,
            blue: 85,
            palette_name: String::from(""),
            waving: 0,
            connect_sides: 0,
            connects_to_ids: Vec::new(),
            post_effect_color: SColor::new(100, 70, 85, 20),
            leveled: 0,
            light_propagates: true,
            sunlight_propagates: true,
            light_source: 15,
            is_ground_content: false,
            walkable: false,
            pointable: PointabilityType::PointableNot,
            diggable: false,
            climbable: false,
            buildable_to: false,
            rightclickable: false,
            damage_per_second: 0,
            liquid_type: LiquidType::None,
            liquid_alternative_flowing: String::from(""),
            liquid_alternative_source: String::from(""),
            liquid_viscosity: 0,
            liquid_renewable: false,
            liquid_range: 0,
            drowning: 0,
            floodable: false,
            node_box: types::NodeBox::Regular,
            selection_box: types::NodeBox::Regular,
            collision_box: types::NodeBox::Regular,
            sound_footstep: sound_placeholder.clone(),
            sound_dig: sound_placeholder.clone(),
            sound_dug: sound_placeholder.clone(),
            legacy_facedir_simple: false,
            legacy_wallmounted: false,
            node_dig_prediction: String::new(),
            leveled_max: 0,
            alpha: types::AlphaMode::Opaque,
            move_resistance: 0,
            liquid_move_physics: false,
            post_effect_color_shaded: false,
        },
    ));

    ToClientCommand::Nodedef(Box::new(server_to_client::NodedefSpec {
        node_def: types::NodeDefManager { content_features },
    }))
}

pub fn generate_contentfeature(
    state: BlockState,
    block: BlockKind,
    mc_name: &str,
    variant_key: &str,
    texture_pack_res: crate::settings::TextureResolution,
    media_state: &MediaState,
) -> ContentFeatures {
    let mut animation = TileAnimationParams::None;
    // animated textures
    if [
        BlockKind::Seagrass,
        BlockKind::TallSeagrass,
        BlockKind::NetherPortal,
        BlockKind::EndPortal,
        BlockKind::MagmaBlock,
    ]
    .contains(&block)
    {
        animation = TileAnimationParams::VerticalFrames {
            aspect_w: texture_pack_res.pixels(),
            aspect_h: texture_pack_res.pixels(),
            length: 2.0,
        }
    }

    let rightclickable = INTERACTIVE_BLOCKS.contains(&block);

    // extra_data/block_info.json
    let info = media_state.block_info.get(mc_name);
    let mut light_source = info.map(|i| i.light_source).unwrap_or(0);
    if let Some(lit_value) = info.and_then(|i| i.lit_light_source)
        && state.to_trait().get_property("lit") == Some("true")
    {
        light_source = lit_value;
    }
    let climbable = info.is_some_and(|i| i.climbable);
    let glasslike = info.is_some_and(|i| i.glasslike);

    let mapping = lookup_block_mapping(&media_state.block_texture_map, mc_name, variant_key);
    let texture = mapping.unwrap_or(&MISSING_BLOCK_MAPPING);

    let cutout = texture.cutout || info.is_some_and(|i| i.cutout);

    let drawtype = if glasslike {
        DrawType::GlassLike
    } else if cutout && texture.drawtype == DrawType::Normal {
        // fix leaves culling
        DrawType::AllFacesOptional
    } else {
        texture.drawtype.clone()
    };
    // scripts/texture_maps.py only puts DrawType::Normal for full cubes
    // anything else already has some gap for light to pass through
    // cutout is an exception here.
    let light_propagates = drawtype != DrawType::Normal || cutout;

    let waving: u8 =
        (info.is_some_and(|i| i.waving) || texture.drawtype == DrawType::PlantLike) as u8 * 100;

    let sound_placeholder: SoundSpec = SoundSpec {
        name: String::from(""),
        gain: 1.0,
        pitch: 1.0,
        fade: 1.0,
    };

    let mut tiledef_sides: [TileDef; 6] = texture.get_tiledefs(&animation);
    if block == BlockKind::RedstoneWire {
        // texture map file is huge as-is, don't add sixteen copies of every redstone orientation
        // colorize depending on signal level:
        let power: u32 = state
            .to_trait()
            .get_property("power")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let red = 75 + 12 * power; // 75 (unpowered) ..= 255 (power 15)
        let colorize = format!("^[colorize:#{red:02x}0000:200");
        tiledef_sides[0].name.push_str(&colorize);
        tiledef_sides[1].name.push_str(&colorize);
    }
    let (walkable, collision_box) = if mapping.is_none() {
        placeholder_collision(state)
    } else {
        (
            matches!(
                drawtype,
                DrawType::GlassLike
                    | DrawType::NodeBox
                    | DrawType::Normal
                    | DrawType::AllFacesOptional
            ),
            texture.nodebox.clone(),
        )
    };
    let bool_pointable = drawtype != DrawType::AirLike && drawtype != DrawType::Liquid;
    let mut pointable = PointabilityType::PointableNot;
    if (bool_pointable) {
        pointable = PointabilityType::Pointable;
    }
    ContentFeatures {
        version: 13, // https://github.com/minetest/minetest/blob/master/src/nodedef.h#L313
        name: mc_name.to_string(),
        groups: vec![(String::from("handy_dig"), 1)],
        // CPT_LIGHT: tells the client that param1 carries light data (low 4 bit = day/sky,
        // high 4 bit = block). Without this, has_light=false and getLightRaw() returns 0,
        // so blocks ignore our light values entirely and never dim at night.
        param_type: ParamType::Light,
        param_type_2: ParamType2::None,
        drawtype: drawtype.clone(),
        mesh: String::new(),
        visual_scale: match texture.drawtype {
            DrawType::NodeBox => s2c::media::NB_SCALE_FACTOR,
            _ => 1.0,
        },
        unused_six: 6, // unused? idk what does this even do
        tiledef: tiledef_sides.clone(),
        tiledef_overlay: s2c::media::get_empty_tiledefs(),
        // unexplained in the minetest-protocol crate
        tiledef_special: s2c::media::get_empty_tiledefs().to_vec(),
        alpha_for_legacy: 160, // only used for liquids
        red: 100,
        green: 70,
        blue: 85,
        palette_name: String::new(),
        waving,
        connect_sides: 0,
        connects_to_ids: Vec::new(),
        post_effect_color: SColor::new(100, 70, 85, 20),
        leveled: 0,
        light_propagates,
        sunlight_propagates: light_propagates,
        light_source,
        is_ground_content: false,
        walkable,
        pointable,
        diggable: block != BlockKind::Bedrock
            && drawtype != DrawType::Liquid
            && drawtype != DrawType::AirLike,
        climbable,
        buildable_to: bool_pointable && !rightclickable,
        rightclickable,
        damage_per_second: 0, // the 100 DPS dirt block
        liquid_type: LiquidType::None,
        liquid_alternative_flowing: String::new(),
        liquid_alternative_source: String::new(),
        liquid_viscosity: 0,
        liquid_renewable: false,
        liquid_range: 0,
        drowning: 0,
        floodable: false,
        node_box: texture.nodebox.clone(),
        selection_box: texture.nodebox.clone(),
        collision_box,
        sound_footstep: sound_placeholder.clone(),
        sound_dig: sound_placeholder.clone(),
        sound_dug: sound_placeholder.clone(),
        legacy_facedir_simple: true,
        legacy_wallmounted: false,
        node_dig_prediction: String::new(),
        leveled_max: 0,
        alpha: if glasslike {
            types::AlphaMode::Blend
        } else if cutout {
            types::AlphaMode::Clip
        } else {
            match texture.drawtype {
                DrawType::PlantLike | DrawType::PlantLikeRooted => types::AlphaMode::Blend,
                _ => types::AlphaMode::Opaque,
            }
        },
        move_resistance: 0,
        liquid_move_physics: false,
        post_effect_color_shaded: false,
    }
}

// Water and lava are the only fluids MC has, neither has a blockstates.json model (the client does special cases yay)
// this means we also get to do special cases.
// the actual per-node height comes from param2, set in utils::state_to_node
fn generate_liquid_feature(
    kind: BlockKind,
    state: BlockState,
    texture_pack_res: crate::settings::TextureResolution,
) -> (String, ContentFeatures) {
    let is_water = kind == BlockKind::Water;
    let base = if is_water { "water" } else { "lava" };
    let raw_level: u8 = state
        .to_trait()
        .get_property("level")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let is_source = raw_level == 0;

    let source_name = format!("minecraft:{base}");
    let flowing_name = format!("minecraft:{base}_flowing");
    let announce_name = if is_source {
        source_name.clone()
    } else {
        flowing_name.clone()
    };

    let animation = TileAnimationParams::VerticalFrames {
        aspect_w: texture_pack_res.pixels(),
        aspect_h: texture_pack_res.pixels(),
        length: 2.0,
    };
    let tile = |name: &str| TileDef {
        name: name.to_string(),
        animation: animation.clone(),
        backface_culling: true,
        tileable_horizontal: true,
        tileable_vertical: true,
        color_rgb: None,
        scale: 0,
        align_style: AlignStyle::Node,
    };
    let still = format!("block-{base}_still.png");
    let flow = format!("block-{base}_flow.png");
    let tiledef: [TileDef; 6] = if is_source {
        std::array::from_fn(|_| tile(&still))
    } else {
        [
            tile(&still),
            tile(&still),
            tile(&flow),
            tile(&flow),
            tile(&flow),
            tile(&flow),
        ]
    };

    let sound_placeholder: SoundSpec = SoundSpec {
        name: String::from(""),
        gain: 1.0,
        pitch: 1.0,
        fade: 1.0,
    };

    // evil
    let (light_source, viscosity, renewable, range, post_effect, drowning) = if is_water {
        (0u8, 0u8, true, 7u8, SColor::new(38, 68, 168, 120), 2u8)
    } else {
        (15u8, 7u8, false, 4u8, SColor::new(208, 88, 0, 190), 0u8)
    };

    let feature: ContentFeatures = ContentFeatures {
        version: 13,
        name: announce_name.clone(), // overwritten by the caller naming pass
        groups: vec![(String::new(), 1)],
        param_type: ParamType::Light,
        param_type_2: if is_source {
            ParamType2::None
        } else {
            ParamType2::FlowingLiquid
        },
        drawtype: if is_source {
            DrawType::Liquid
        } else {
            DrawType::FlowingLiquid
        },
        mesh: String::new(),
        visual_scale: 1.0,
        unused_six: 6,
        tiledef: tiledef.clone(),
        tiledef_overlay: s2c::media::get_empty_tiledefs(),
        tiledef_special: tiledef.to_vec(),
        alpha_for_legacy: 160,
        red: 100,
        green: 70,
        blue: 85,
        palette_name: String::new(),
        waving: 0,
        connect_sides: 0,
        connects_to_ids: Vec::new(),
        post_effect_color: post_effect,
        leveled: 0,
        light_propagates: false,
        sunlight_propagates: false,
        light_source,
        is_ground_content: false,
        walkable: false,
        pointable: PointabilityType::PointableNot,
        diggable: false,
        climbable: false,
        buildable_to: true,
        rightclickable: false,
        damage_per_second: 0,
        liquid_type: if is_source {
            LiquidType::Source
        } else {
            LiquidType::Flowing
        },
        liquid_alternative_flowing: flowing_name,
        liquid_alternative_source: source_name,
        liquid_viscosity: viscosity,
        liquid_renewable: renewable,
        liquid_range: range,
        drowning,
        floodable: false,
        node_box: types::NodeBox::Regular,
        selection_box: types::NodeBox::Regular,
        collision_box: types::NodeBox::Regular,
        sound_footstep: sound_placeholder.clone(),
        sound_dig: sound_placeholder.clone(),
        sound_dug: sound_placeholder.clone(),
        legacy_facedir_simple: false,
        legacy_wallmounted: false,
        node_dig_prediction: String::new(),
        leveled_max: 0,
        alpha: types::AlphaMode::Blend,
        move_resistance: 0,
        liquid_move_physics: true,
        post_effect_color_shaded: false,
    };
    (announce_name, feature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_777_registry_supplies_item_definitions() {
        assert_eq!(azalea::protocol::packets::PROTOCOL_VERSION, 777);
        let planks = ItemKind::PoplarPlanks;
        let block = planks.to_str().parse::<BlockKind>().unwrap();
        assert_eq!(block, BlockKind::PoplarPlanks);
        let planks = generate_itemdef(planks, String::new(), true);
        assert_eq!(planks.name, "minecraft:poplar_planks");
        assert_eq!(planks.item_type, ItemType::Node);
        let apple = generate_itemdef(ItemKind::Apple, String::new(), false);
        assert!(apple.usable);
        let pickaxe = generate_itemdef(ItemKind::DiamondPickaxe, String::new(), false);
        assert_eq!(pickaxe.item_type, ItemType::Tool);
        assert_eq!(pickaxe.stack_max, 1);
    }

    #[test]
    fn items_with_different_block_names_remain_placeable() {
        assert_eq!(
            item_block(ItemKind::Redstone),
            Some(BlockKind::RedstoneWire)
        );
        assert_eq!(item_block(ItemKind::WheatSeeds), Some(BlockKind::Wheat));
        assert_eq!(item_block(ItemKind::Wheat), None);
        assert_eq!(
            item_block(ItemKind::SweetBerries),
            Some(BlockKind::SweetBerryBush)
        );
        assert_eq!(item_block(ItemKind::Apple), None);
    }

    #[test]
    fn placeholder_collision_matches_empty_full_and_partial_blocks() {
        assert!(!placeholder_collision(BlockKind::Wheat.into()).0);
        assert!(matches!(
            placeholder_collision(BlockKind::Stone.into()),
            (true, types::NodeBox::Regular)
        ));
        let (walkable, collision) = placeholder_collision(BlockKind::OakSlab.into());
        assert!(walkable && matches!(collision, types::NodeBox::Fixed(_)));
    }
}
