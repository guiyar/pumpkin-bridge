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
            match receive(client, label).await {
                ToClientCommand::Blockdata(packet) => client
                    .send(ToServerCommand::GotBlocks(Box::new(GotBlocksSpec {
                        blocks: vec![packet.pos],
                    })))
                    .expect("acknowledging fixture terrain"),
                ToClientCommand::Inventory(packet) => {
                    for entry in packet.inventory.entries {
                        if let InventoryEntry::Update(list) = entry {
                            inventory.insert(list.name, list.items);
                        }
                    }
                    if ready(inventory) {
                        return;
                    }
                }
                _ => {}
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
    let (mut client, _) = connect_ready().await;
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

#[tokio::test]
#[ignore = "requires the isolated Pumpkin and bridge started by scripts/local-test.py"]
async fn acknowledgement_stall_then_reconnect() {
    let (mut stalled, _) = connect_ready().await;
    tokio::time::timeout(Duration::from_secs(45), async {
        let mut received_terrain = false;
        loop {
            match stalled.recv().await {
                Ok(ToClientCommand::Blockdata(_)) => received_terrain = true,
                Ok(_) => {}
                Err(_) => {
                    assert!(received_terrain);
                    break;
                }
            }
        }
    })
    .await
    .expect("stalled session did not close");
    drop(stalled);

    let (mut recovered, _) = connect_ready().await;
    loop {
        match receive(&mut recovered, "terrain after a stalled session").await {
            ToClientCommand::Blockdata(packet) => recovered
                .send(ToServerCommand::GotBlocks(Box::new(GotBlocksSpec {
                    blocks: vec![packet.pos],
                })))
                .unwrap(),
            ToClientCommand::MovePlayer(_) => break,
            _ => {}
        }
    }
}

async fn connect_ready() -> (LuantiClient, std::time::Instant) {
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
    let ready_sent = std::time::Instant::now();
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

    (client, ready_sent)
}

#[tokio::test]
#[ignore = "requires scripts/local-test.py benchmark"]
async fn runtime_benchmark() {
    use luanti_protocol::types::PlayerPos;
    use std::collections::HashSet;

    let (mut client, started) = connect_ready().await;
    let mut position = glam::Vec3::ZERO;
    let mut origin = None;
    let mut blocks = HashSet::new();
    let mut first = None;
    let initial = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            match receive(&mut client, "initial terrain").await {
                ToClientCommand::MovePlayer(packet) => {
                    position = packet.pos;
                    origin.get_or_insert((position / 160.0).floor().as_ivec3());
                }
                ToClientCommand::Blockdata(packet) => {
                    first.get_or_insert_with(|| started.elapsed().as_nanos());
                    blocks.insert(packet.pos);
                    client
                        .send(ToServerCommand::GotBlocks(Box::new(GotBlocksSpec {
                            blocks: vec![packet.pos],
                        })))
                        .unwrap();
                }
                _ => {}
            }
            if let Some(center) = origin
                && (-1..=1).all(|x| {
                    (-1..=1).all(|z| {
                        blocks.contains(&glam::i16vec3(
                            (center.x + x) as i16,
                            center.y as i16,
                            (center.z + z) as i16,
                        ))
                    })
                })
            {
                return (first.unwrap(), started.elapsed().as_nanos());
            }
        }
    })
    .await
    .expect("initial 3x3 MapBlock footprint did not arrive");
    println!("BENCH terrain {} {}", initial.0, initial.1);
    loop {
        match receive(&mut client, "benchmark start teleport").await {
            ToClientCommand::MovePlayer(packet) => {
                position = packet.pos;
                if (position - glam::vec3(-170.0, 1695.0, 470.0)).length() < 1.0 {
                    break;
                }
            }
            ToClientCommand::Blockdata(packet) => {
                blocks.insert(packet.pos);
                client
                    .send(ToServerCommand::GotBlocks(Box::new(GotBlocksSpec {
                        blocks: vec![packet.pos],
                    })))
                    .expect("acknowledging terrain while waiting for the benchmark teleport");
            }
            _ => {}
        }
    }
    println!("BENCH connected");

    let mut movement = tokio::time::interval(Duration::from_millis(50));
    movement.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut chat = tokio::time::interval(Duration::from_secs(5));
    chat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut chat_count = 0;
    let mut outstanding_chat = HashMap::new();
    let (connected, traversal) = if std::env::var("PUMPKINBRIDGE_BENCH_BRIEF").as_deref() == Ok("1")
    {
        (5, 30)
    } else {
        (60, 300)
    };
    for (phase, duration) in [("connected", connected), ("traversal", traversal)] {
        if phase == "traversal" {
            println!("BENCH traversal");
        }
        let deadline = tokio::time::sleep(Duration::from_secs(duration));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => break,
                _ = movement.tick() => client.send(ToServerCommand::Playerpos(Box::new(PlayerPosCommand {
                    player_pos: PlayerPos {
                        position, speed: glam::Vec3::ZERO, pitch: 0.0, yaw: 0.0,
                        keys_pressed: 0, fov: 1.0, wanted_range: 128, camera_inverted: false,
                        movement_speed: 0.0, movement_direction: 0.0,
                    },
                }))).unwrap(),
                _ = chat.tick() => {
                    chat_count += 1;
                    outstanding_chat.insert(chat_count, std::time::Instant::now());
                    client.send(ToServerCommand::TSChatMessage(Box::new(TSChatMessageSpec {
                        message: format!("runtime-benchmark-{chat_count}"),
                    }))).unwrap();
                }
                packet = client.recv() => match packet.expect("bridge disconnected during benchmark") {
                    ToClientCommand::MovePlayer(packet) => position = packet.pos,
                    ToClientCommand::Blockdata(packet) => {
                        blocks.insert(packet.pos);
                        client.send(ToServerCommand::GotBlocks(Box::new(GotBlocksSpec {
                            blocks: vec![packet.pos],
                        }))).unwrap();
                    }
                    ToClientCommand::TCChatMessage(packet) => {
                        if let Some(sequence) = packet.message.split_whitespace().last()
                            .and_then(|word| word.strip_prefix("runtime-benchmark-"))
                            .and_then(|number| number.parse::<usize>().ok())
                            && let Some(sent) = outstanding_chat.remove(&sequence)
                        {
                            println!("BENCH chat_rtt {phase} {}", sent.elapsed().as_nanos());
                        }
                    }
                    _ => {}
                }
            }
        }
        println!("BENCH {phase}_end {} {position:?}", blocks.len());
    }
    let disconnect_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    println!("BENCH disconnect {disconnect_ns}");
    drop(client);
    tokio::time::sleep(Duration::from_secs(1)).await;
}
