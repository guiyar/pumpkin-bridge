use luanti_protocol::LuantiClient;
use luanti_protocol::commands::{client_to_server::*, server_to_client::ToClientCommand};
use luanti_protocol::types::{InventoryAction, InventoryEntry, InventoryLocation, ItemStackUpdate};
use std::collections::HashMap;
use std::time::Duration;

async fn receive(client: &mut LuantiClient, label: &str) -> ToClientCommand {
    tokio::time::timeout(Duration::from_secs(60), client.recv())
        .await
        .unwrap_or_else(|_| panic!("timeout waiting for {label}"))
        .unwrap_or_else(|error| panic!("connection ended waiting for {label}: {error}"))
}

async fn inventory_until(
    client: &mut LuantiClient,
    inventory: &mut HashMap<String, Vec<ItemStackUpdate>>,
    label: &str,
    ready: impl Fn(&HashMap<String, Vec<ItemStackUpdate>>) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let ToClientCommand::Inventory(packet) = receive(client, label).await {
                for entry in packet.inventory.entries {
                    if let InventoryEntry::Update(list) = entry {
                        inventory.insert(list.name, list.items);
                    }
                }
                if ready(inventory) {
                    return;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timeout waiting for {label}: {inventory:?}"));
}

fn count(items: &[ItemStackUpdate], name: &str) -> u16 {
    items
        .iter()
        .filter_map(|item| match item {
            ItemStackUpdate::Item(stack) if stack.name == name => Some(stack.count),
            _ => None,
        })
        .sum()
}

#[tokio::test]
#[ignore = "requires the isolated Pumpkin and bridge started by scripts/local-test.py"]
async fn craft_then_disconnect() {
    let address = std::env::var("PUMPKINBRIDGE_TEST_ADDRESS")
        .unwrap()
        .parse()
        .unwrap();
    let mut client = LuantiClient::connect(address).await.unwrap();
    client
        .send(ToServerCommand::Init(Box::new(InitSpec {
            serialization_ver_max: 29,
            supp_compr_modes: 0,
            min_net_proto_version: 52,
            max_net_proto_version: 52,
            user_name: "BridgeSmoke".into(),
        })))
        .unwrap();
    assert!(matches!(
        receive(&mut client, "Hello").await,
        ToClientCommand::Hello(_)
    ));
    client
        .send(ToServerCommand::FirstSrp(Box::new(FirstSrpSpec {
            salt: vec![1],
            verification_key: vec![1],
            is_empty: false,
        })))
        .unwrap();
    assert!(matches!(
        receive(&mut client, "AuthAccept").await,
        ToClientCommand::AuthAccept(_)
    ));
    client
        .send(ToServerCommand::Init2(Box::new(Init2Spec { lang: None })))
        .unwrap();
    while !matches!(
        receive(&mut client, "node definitions").await,
        ToClientCommand::Nodedef(_)
    ) {}
    client
        .send(ToServerCommand::ClientReady(Box::new(ClientReadySpec {
            major_ver: 5,
            minor_ver: 18,
            patch_ver: 0,
            reserved: 0,
            full_ver: "pumpkinbridge-fixture".into(),
            formspec_ver: Some(7),
        })))
        .unwrap();

    let mut inventory = HashMap::new();
    inventory_until(&mut client, &mut inventory, "initial inventory", |inv| {
        inv.contains_key("main")
    })
    .await;
    println!("Fixture ready for ingredients");
    inventory_until(&mut client, &mut inventory, "two oak logs", |inv| {
        count(&inv["main"], "minecraft:oak_log") == 2
    })
    .await;
    let source = inventory["main"]
        .iter()
        .position(|item| {
            matches!(
                item, ItemStackUpdate::Item(stack) if stack.name == "minecraft:oak_log"
            )
        })
        .unwrap();
    client
        .send(ToServerCommand::InventoryAction(Box::new(
            InventoryActionSpec {
                action: InventoryAction::Move {
                    count: 1,
                    from_inv: InventoryLocation::CurrentPlayer,
                    from_list: "main".into(),
                    from_i: source.try_into().unwrap(),
                    to_inv: InventoryLocation::CurrentPlayer,
                    to_list: "craft".into(),
                    to_i: Some(0),
                },
            },
        )))
        .unwrap();
    inventory_until(
        &mut client,
        &mut inventory,
        "one log moved and four planks offered",
        |inv| {
            count(&inv["main"], "minecraft:oak_log") == 1
                && count(&inv["craft"], "minecraft:oak_log") == 1
                && count(&inv["craftpreview"], "minecraft:oak_planks") == 4
        },
    )
    .await;
    client
        .send(ToServerCommand::InventoryAction(Box::new(
            InventoryActionSpec {
                action: InventoryAction::Craft {
                    count: 1,
                    craft_inv: InventoryLocation::CurrentPlayer,
                },
            },
        )))
        .unwrap();
    inventory_until(&mut client, &mut inventory, "craft outcome", |inv| {
        count(&inv["main"], "minecraft:oak_log") == 1
            && count(&inv["main"], "minecraft:oak_planks") == 4
            && count(&inv["craft"], "minecraft:oak_log") == 0
            && count(&inv["craftpreview"], "minecraft:oak_planks") == 0
    })
    .await;
    println!("Fixture observed crafted planks");
    tokio::time::timeout(Duration::from_secs(60), async {
        while let Ok(packet) = client.recv().await {
            if matches!(packet, ToClientCommand::AccessDenied(_)) {
                return;
            }
        }
    })
    .await
    .expect("bridge did not terminate downstream after Pumpkin kicked the player");
    println!("Fixture observed upstream-initiated disconnect");
}
