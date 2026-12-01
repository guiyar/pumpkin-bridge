use azalea::Client;
use azalea::container::ContainerHandleRef;
use azalea::inventory;
use azalea::inventory::operations::{ClickOperation, PickupClick, QuickMoveClick, ThrowClick};
use azalea::protocol::packets::game::ServerboundSetCarriedItem;
use log::*;

use luanti_protocol::LuantiConnection;
use luanti_protocol::commands::client_to_server::{InventoryActionSpec, PlayerItemSpec};
use luanti_protocol::types::{InventoryAction, InventoryLocation};

use crate::s2c;
use crate::state;

struct MinecraftHotbarSlot(u16);

impl MinecraftHotbarSlot {
    fn from_luanti(index: u16) -> Option<Self> {
        (index < 9).then_some(Self(index))
    }
}

pub fn set_mainhand(mc_client: &mut Client, spec: PlayerItemSpec) {
    if let Some(slot) = MinecraftHotbarSlot::from_luanti(spec.item) {
        mc_client.write_packet(ServerboundSetCarriedItem { slot: slot.0 });
    }
}

// inventory actions and crafting
pub async fn inventory_action(
    mc_client: &mut Client,
    luanti_conn: &mut LuantiConnection,
    specbox: Box<InventoryActionSpec>,
    inventory_state: &mut state::InventoryState,
    container: &mut Option<state::ContainerState>,
) {
    let InventoryActionSpec { action } = *specbox;
    debug!("C2S InventoryAction received: {:?}", action);
    match action {
        InventoryAction::Drop {
            count,
            from_inv: _,
            from_list,
            from_i,
        } => drop_item(count, from_list, from_i, mc_client, container),
        InventoryAction::Move {
            count,
            from_inv: _,
            from_list,
            from_i,
            to_inv: _,
            to_list,
            to_i,
        } => {
            move_item(
                InventoryMove {
                    count,
                    from_list,
                    from_i,
                    to_list,
                    to_i,
                },
                mc_client,
                inventory_state,
                container,
                luanti_conn,
            )
            .await
        }
        // crafting tables are implemented as regular containers
        InventoryAction::Craft { count, craft_inv } => {
            craft_item(
                mc_client,
                luanti_conn,
                inventory_state,
                container,
                count,
                craft_inv,
            )
            .await
        }
    }
}

// see https://minecraft.wiki/w/Java_Edition_protocol/Packets?section=96#Set_Container_Content for full indexing of the player inv
#[derive(Clone, Copy)]
struct LuantiSlotIndex(u16);

#[derive(Clone, Copy)]
struct MinecraftPlayerSlot(u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MinecraftMenuSlot(u16);

enum InventoryList {
    Armor,
    Craft,
    CraftPreview,
    Offhand,
    Main,
    Container,
}

impl InventoryList {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "armor" => Self::Armor,
            "craft" => Self::Craft,
            "craftpreview" => Self::CraftPreview,
            "offhand" => Self::Offhand,
            "main" => Self::Main,
            "container" => Self::Container,
            _ => return None,
        })
    }
}

fn to_inv_index(index: LuantiSlotIndex, list: &InventoryList) -> Option<MinecraftPlayerSlot> {
    let index = index.0;
    Some(MinecraftPlayerSlot(match list {
        InventoryList::Armor if index < 4 => index + 5,
        InventoryList::Craft if index < 4 => index + 1,
        InventoryList::CraftPreview => 0,
        InventoryList::Offhand => 45,
        InventoryList::Main => match index {
            0..=8 => index + 36,
            9..=35 => index,
            _ => return None,
        },
        _ => return None,
    }))
}

fn shift_to_menu(
    list: &str,
    index: LuantiSlotIndex,
    offset: MinecraftMenuSlot,
) -> Option<MinecraftMenuSlot> {
    let list = InventoryList::parse(list)?;
    if matches!(list, InventoryList::Container) {
        return Some(MinecraftMenuSlot(index.0));
    }
    let MinecraftPlayerSlot(raw) = to_inv_index(index, &list)?;
    if matches!(list, InventoryList::Main) {
        (raw - 9).checked_add(offset.0).map(MinecraftMenuSlot)
    } else {
        Some(MinecraftMenuSlot(raw))
    }
}

fn drop_via(
    handle: &ContainerHandleRef,
    slot_index: MinecraftMenuSlot,
    slot_count: i32,
    count: u16,
) {
    if slot_count <= count.into() {
        handle.click(ClickOperation::Throw(ThrowClick::All {
            slot: slot_index.0,
        }))
    } else {
        for _ in 0..count {
            handle.click(ClickOperation::Throw(ThrowClick::Single {
                slot: slot_index.0,
            }))
        }
    }
}

pub fn drop_item(
    count: u16,
    from_list: String,
    from_i: i16,
    mc_client: &mut Client,
    container: &Option<state::ContainerState>,
) {
    let Ok(menu) = mc_client.menu() else {
        error!("Client does not have an inventory component!");
        return;
    };
    let Some(offset) = menu
        .player_slots_range()
        .min()
        .and_then(|slot| u16::try_from(slot).ok())
    else {
        return;
    };
    let Ok(from_i) = u16::try_from(from_i) else {
        return;
    };
    let Some(slot_index) = shift_to_menu(
        from_list.as_str(),
        LuantiSlotIndex(from_i),
        MinecraftMenuSlot(offset),
    ) else {
        warn!(
            "Client sent InventoryAction::Drop from unknown list \"{}\"@{}, ignoring.",
            from_list, from_i
        );
        return;
    };
    let Some(slot) = menu.slot(usize::from(slot_index.0)) else {
        return;
    };
    let slot_count = slot.count();
    drop(menu);
    if slot_count <= 0 {
        return;
    }

    // see move_item
    if container.is_some() {
        let Ok(handle) = mc_client.get_inventory() else {
            error!("Client does not have an inventory component!");
            return;
        };
        drop_via(&handle, slot_index, slot_count, count);
    } else {
        let Ok(Some(handle)) = mc_client.open_inventory() else {
            info!(
                "[Minetest] Client attempted to drop items from the inventory while a container was opened",
            );
            return;
        };
        drop_via(&handle, slot_index, slot_count, count);
    }
}

// minecraft doesn't let us move arbitrary amounts, so this function may need several clicks
fn perform_move(
    handle: &ContainerHandleRef,
    index_from: MinecraftMenuSlot,
    index_to: MinecraftMenuSlot,
    count: u16,
    src_count: u16,
) {
    handle.click(ClickOperation::Pickup(PickupClick::Left {
        slot: Some(index_from.0),
    }));
    if count >= src_count {
        // move entire stack
        handle.click(ClickOperation::Pickup(PickupClick::Left {
            slot: Some(index_to.0),
        }));
    } else {
        // deposit stack item-for item, put remainder back
        for _ in 0..count {
            handle.click(ClickOperation::Pickup(PickupClick::Right {
                slot: Some(index_to.0),
            }));
        }
        handle.click(ClickOperation::Pickup(PickupClick::Left {
            slot: Some(index_from.0),
        }));
    }
}

struct InventoryMove {
    count: u16,
    from_list: String,
    from_i: i16,
    to_list: String,
    to_i: Option<i16>,
}

async fn move_item(
    movement: InventoryMove,
    mc_client: &mut Client,
    inventory_state: &mut state::InventoryState,
    container: &mut Option<state::ContainerState>,
    luanti_conn: &mut LuantiConnection,
) {
    let InventoryMove {
        count,
        from_list,
        from_i,
        to_list,
        to_i,
    } = movement;
    let Some(to_i) = to_i else {
        warn!("Client sent InventoryAction::Move without a destination slot, ignoring.");
        return;
    };
    debug!(
        "Moving {} item(s) from {}@{} to {}@{} (Luanti indices/lists)",
        count, from_i, from_list, to_i, to_list
    );

    let Ok(menu) = mc_client.menu() else {
        error!("Client does not have an inventory component!");
        return;
    };
    // translate luanti->minecraft indices
    let Some(offset) = menu
        .player_slots_range()
        .min()
        .and_then(|slot| u16::try_from(slot).ok())
    else {
        return;
    };
    let (Ok(from_i), Ok(to_i)) = (u16::try_from(from_i), u16::try_from(to_i)) else {
        return;
    };
    let Some(index_from) = shift_to_menu(
        from_list.as_str(),
        LuantiSlotIndex(from_i),
        MinecraftMenuSlot(offset),
    ) else {
        warn!(
            "Client sent InventoryAction::Move from unknown list \"{}\"@{}, ignoring.",
            from_list, from_i
        );
        return;
    };
    let Some(index_to) = shift_to_menu(
        to_list.as_str(),
        LuantiSlotIndex(to_i),
        MinecraftMenuSlot(offset),
    ) else {
        warn!(
            "Client sent InventoryAction::Move to unknown list \"{}\"@{}, ignoring.",
            to_list, to_i
        );
        return;
    };

    // prevent moving into or taking partial from merchant result
    let is_merchant_result =
        matches!(menu, inventory::Menu::Merchant { .. }) && index_from == MinecraftMenuSlot(2);

    let Some(src_slot) = menu.slot(usize::from(index_from.0)) else {
        // client tried to pick up an empty slot
        return;
    };
    let src_count = src_slot.count() as u16;
    drop(menu);
    // 0 to src_count items can be moved
    if src_count == 0 {
        return;
    }
    let count = if is_merchant_result {
        src_count
    } else {
        count.min(src_count)
    };

    let Ok(handle) = mc_client.get_inventory() else {
        return;
    };
    if container.is_some() != (handle.id() != 0) {
        return;
    }
    if handle.id() == 0 {
        inventory_state.player_inventory_used = true;
    }
    perform_move(&handle, index_from, index_to, count, src_count);

    // unknown state, but not what it was before
    inventory_state.clientside_fields = Vec::new();
    s2c::inventory::refresh_inv(mc_client, luanti_conn, inventory_state, container, true).await;
}

pub async fn craft_item(
    mc_client: &mut Client,
    luanti_conn: &mut LuantiConnection,
    inventory_state: &mut state::InventoryState,
    container: &mut Option<state::ContainerState>,
    count: u16,
    _craft_location: InventoryLocation,
) {
    let Ok(handle) = mc_client.get_inventory() else {
        return;
    };
    let crafting_menu = match container.as_ref() {
        Some(container) => {
            container.kind == azalea::registry::builtin::MenuKind::Crafting
                && container.id == state::ContainerId(handle.id())
        }
        None => handle.id() == 0 && inventory_state.player_inventory_used,
    };
    if !crafting_menu {
        return;
    }
    for _ in 0..count {
        handle.click(ClickOperation::QuickMove(QuickMoveClick::Left { slot: 0 }));
    }
    s2c::inventory::refresh_inv(mc_client, luanti_conn, inventory_state, container, true).await;
}

#[cfg(test)]
mod tests {
    use super::{LuantiSlotIndex, MinecraftMenuSlot, shift_to_menu};

    #[test]
    fn rejects_out_of_range_inventory_slots() {
        assert_eq!(
            shift_to_menu("craft", LuantiSlotIndex(3), MinecraftMenuSlot(9)),
            Some(MinecraftMenuSlot(4))
        );
        assert_eq!(
            shift_to_menu("craft", LuantiSlotIndex(u16::MAX), MinecraftMenuSlot(9)),
            None
        );
        assert_eq!(
            shift_to_menu("armor", LuantiSlotIndex(4), MinecraftMenuSlot(9)),
            None
        );
        assert_eq!(
            shift_to_menu("main", LuantiSlotIndex(0), MinecraftMenuSlot(u16::MAX)),
            None
        );
    }
}
