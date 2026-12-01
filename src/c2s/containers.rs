use azalea::Client;
use azalea::protocol::packets::game::s_container_button_click::ServerboundContainerButtonClick;
use azalea::protocol::packets::game::s_select_trade::ServerboundSelectTrade;
use azalea::protocol::packets::game::s_set_beacon::ServerboundSetBeacon;

use luanti_protocol::commands::client_to_server::InventoryFieldsSpec;

use crate::s2c;
use crate::state;

// luanti sends this whenever any formspec is submitted or closed
pub fn handle_form_fields(
    mc_client: &mut Client,
    spec: InventoryFieldsSpec,
    inventory_state: &mut state::InventoryState,
    container: &mut Option<state::ContainerState>,
) {
    let InventoryFieldsSpec {
        client_formspec_name,
        fields,
    } = spec;
    // inventory handled differently
    // so no form that isnt our own container form has any reason to be handled
    if client_formspec_name != s2c::containers::CONTAINER_FORM_NAME {
        return;
    }
    if fields.iter().any(|(name, _)| name == "quit") {
        close_open_container(mc_client, inventory_state, container);
        return;
    }
    let Some(open) = container.as_ref() else {
        return;
    };
    for (name, _) in &fields {
        match ContainerAction::parse(name, open, inventory_state) {
            Some(ContainerAction::Trade(item)) => {
                mc_client.write_packet(ServerboundSelectTrade { item })
            }
            Some(ContainerAction::Button(button_id)) => {
                mc_client.write_packet(ServerboundContainerButtonClick {
                    container_id: open.id.0,
                    button_id,
                })
            }
            Some(ContainerAction::Beacon(effect)) => mc_client.write_packet(ServerboundSetBeacon {
                primary: Some(effect),
                secondary: None,
            }),
            None => (),
        }
    }
}

enum ContainerAction {
    Trade(u32),
    Button(u32),
    Beacon(u32),
}

impl ContainerAction {
    fn parse(
        name: &str,
        open: &state::ContainerState,
        inventory: &state::InventoryState,
    ) -> Option<Self> {
        use azalea::registry::builtin::MenuKind;
        let (action, raw_index) = name.split_once('_')?;
        let index = raw_index.parse::<u32>().ok()?;
        Some(match (action, open.kind) {
            ("trade", MenuKind::Merchant) if (index as usize) < open.trade_offers.len() => {
                Self::Trade(index)
            }
            ("enchant", MenuKind::Enchantment) if index < 3 => Self::Button(index),
            ("stonecut", MenuKind::Stonecutter)
                if (index as usize)
                    < s2c::containers::matching_stonecutter_recipes(
                        &inventory.stonecutter_recipes,
                        open.stonecutter_input,
                    )
                    .len() =>
            {
                Self::Button(index)
            }
            ("loom", MenuKind::Loom) if (index as usize) < open.loom_patterns.len() => {
                Self::Button(index)
            }
            ("beacon", MenuKind::Beacon) => {
                Self::Beacon(s2c::containers::BEACON_EFFECTS.get(index as usize)?.1 as u32)
            }
            _ => return None,
        })
    }
}

pub fn close_open_container(
    mc_client: &mut Client,
    inventory_state: &mut state::InventoryState,
    container: &mut Option<state::ContainerState>,
) {
    let menu_id = container.take().map(|container| container.id.0);
    let used_player_inventory = std::mem::take(&mut inventory_state.player_inventory_used);
    if let Some(id) = menu_id.or_else(|| used_player_inventory.then_some(0)) {
        let mut ecs = mc_client.ecs.write();
        if ecs
            .get::<azalea::entity::inventory::Inventory>(mc_client.entity)
            .is_some_and(|inventory| inventory.id == id)
        {
            ecs.trigger(azalea::client_inventory::CloseContainerEvent {
                entity: mc_client.entity,
                id,
            });
        }
    }
}
