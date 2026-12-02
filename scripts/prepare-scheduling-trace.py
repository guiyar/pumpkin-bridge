"""Prepare a disposable release build with timing probes in pinned dependencies."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess


def replace(path, old, new):
    source = path.read_text()
    if source.count(old) != 1:
        raise ValueError(f"expected one timing anchor in {path}: {old}")
    path.write_text(source.replace(old, new))


def probe_azalea(root, project):
    events = root / "azalea/src/events.rs"
    # Azalea passes through the same Arc when it sends an event to the bridge.
    # Its address is only a join key in this process's diagnostic log.
    chat_id = """
fn scheduling_chat_id(chat: &ChatPacket) -> usize {
    match chat {
        ChatPacket::System(packet) => std::sync::Arc::as_ptr(packet) as usize,
        ChatPacket::Player(packet) => std::sync::Arc::as_ptr(packet) as usize,
        ChatPacket::Disguised(packet) => std::sync::Arc::as_ptr(packet) as usize,
    }
}
"""
    with events.open("a") as stream:
        stream.write(chat_id)
    translator = project / "src/translator.rs"
    with translator.open("a") as stream:
        stream.write("\nuse azalea::client_chat::ChatPacket;\n" + chat_id)
    for kind, variant, pointer in (
        ("packet", "Packet", "std::sync::Arc::as_ptr(&event.packet) as usize"),
        ("chat", "Chat", "scheduling_chat_id(&event.packet)"),
    ):
        send = f"            let _ = local_player_events.send(Event::{variant}(event.packet.clone()));"
        replace(events, send, f"""
            if std::env::var_os("PUMPKINBRIDGE_DEPENDENCY_TRACE").is_some() {{
                eprintln!("Dependency enqueue: {kind}={{}} unix_ns={{}}", {pointer},
                    std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_nanos()));
            }}
{send}""".lstrip("\n"))
    replace(translator, "            let upstream_depth = upstream.len() + 1;", """
            if std::env::var_os("PUMPKINBRIDGE_DEPENDENCY_TRACE").is_some() {
                let sample = match &event {
                    azalea::Event::Packet(packet) => Some(("packet", std::sync::Arc::as_ptr(packet) as usize)),
                    azalea::Event::Chat(chat) => Some(("chat", scheduling_chat_id(chat))),
                    _ => None,
                };
                if let Some((kind, id)) = sample {
                    eprintln!("Dependency dequeue: {kind}={id} unix_ns={}",
                        std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_nanos()));
                }
            }
            let upstream_depth = upstream.len() + 1;""".lstrip("\n"))


def probe_luanti(root):
    src = root / "luanti-protocol/src"
    peer = src / "peer.rs"
    replace(peer, "send: UnboundedSender<Command>,",
            "send: UnboundedSender<(Command, Option<std::time::Instant>)>,")
    replace(peer, "from_controller: UnboundedReceiver<Command>,",
            "from_controller: UnboundedReceiver<(Command, Option<std::time::Instant>)>,")
    replace(peer, "        self.send.send(command)?;", """
        let started = std::env::var_os("PUMPKINBRIDGE_DEPENDENCY_TRACE").map(|_| std::time::Instant::now());
        self.send.send((command, started))?;""".lstrip("\n"))
    replace(peer, "command: Option<Command>) -> Result<()> {",
            "command: Option<(Command, Option<std::time::Instant>)>) -> Result<()> {")
    replace(peer, "        let Some(command) = command else {",
            "        let Some((command, started)) = command else {")
    replace(peer, "        self.sniff_hello(&command);", """
        if let Some(started) = started {
            eprintln!("Dependency timing: transport_controller_queue_ns={}", started.elapsed().as_nanos());
            if let Command::ToClient(crate::commands::server_to_client::ToClientCommand::Blockdata(block)) = &command
                && std::env::var_os("PUMPKINBRIDGE_TRACE_COLD_TELEPORT").is_some()
            {
                eprintln!("Cold trace: transport_controller pos={:?} unix_ns={} queue_ns={}",
                    block.pos, std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_nanos()),
                    started.elapsed().as_nanos());
            }
        }
        self.sniff_hello(&command);""".lstrip("\n"))
    replace(src / "peer/channel.rs", "        let bodies = self.split_out.push(self.send_context, command)?;", """
        let started = std::env::var_os("PUMPKINBRIDGE_DEPENDENCY_TRACE").map(|_| std::time::Instant::now());
        let position = if started.is_some() && std::env::var_os("PUMPKINBRIDGE_TRACE_COLD_TELEPORT").is_some() {
            if let Command::ToClient(crate::commands::server_to_client::ToClientCommand::Blockdata(block)) = &command {
                Some(block.pos)
            } else {
                None
            }
        } else {
            None
        };
        let bodies = self.split_out.push(self.send_context, command)?;
        if let Some(started) = started {
            eprintln!("Dependency timing: command_serialize_ns={}", started.elapsed().as_nanos());
            if let Some(pos) = position {
                eprintln!("Cold trace: serialized pos={pos:?} unix_ns={} serialize_ns={}",
                    std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_nanos()),
                    started.elapsed().as_nanos());
            }
        }""".lstrip("\n"))
    replace(src / "types.rs", "            zstd_compress(&tmp, |chunk| serializer.write_bytes(chunk))?;", """
            let started = std::env::var_os("PUMPKINBRIDGE_DEPENDENCY_TRACE").map(|_| std::time::Instant::now());
            zstd_compress(&tmp, |chunk| serializer.write_bytes(chunk))?;
            if let Some(started) = started {
                eprintln!("Dependency timing: mapblock_compress_ns={}", started.elapsed().as_nanos());
            }""".lstrip("\n"))

    reliable = src / "peer/reliable_sender.rs"
    replace(reliable, "queued: VecDeque<(SequenceNumber, PacketBody)>,",
            "queued: VecDeque<(SequenceNumber, PacketBody, Option<Instant>)>,")
    replace(reliable, "        self.queued.push_back((seqnum, body));", """
        let started = std::env::var_os("PUMPKINBRIDGE_DEPENDENCY_TRACE").map(|_| Instant::now());
        self.queued.push_back((seqnum, body, started));""".lstrip("\n"))
    replace(reliable, "Some((seqnum, _)) => self.safe_to_transmit(*seqnum),",
            "Some((seqnum, _, _)) => self.safe_to_transmit(*seqnum),")
    replace(reliable, "            Some((seqnum, body)) => {", """
            Some((seqnum, body, started)) => {
                if let Some(started) = started {
                    eprintln!("Dependency timing: transport_reliable_queue_ns={}", started.elapsed().as_nanos());
                    if std::env::var_os("PUMPKINBRIDGE_TRACE_COLD_TELEPORT").is_some() {
                        eprintln!("Cold trace: reliable_first_send seq={} unix_ns={}",
                            seqnum.as_wrapping(), std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_nanos()));
                    }
                }""".lstrip("\n"))

    replace(reliable, "pub(super) fn push(&mut self, body: InnerBody) {",
            "pub(super) fn push(&mut self, body: InnerBody) -> crate::wire::sequence_number::WrappingSequenceNumber {")
    replace(reliable, "        self.queued.push_back((seqnum, body, started));",
            "        self.queued.push_back((seqnum, body, started));\n        seqnum.as_wrapping()")
    channel = src / "peer/channel.rs"
    replace(channel, "            self.send_inner(reliable, body);", """
            if let Some(pos) = position.filter(|_| reliable) {
                let seq = self.reliable_out.push(body);
                eprintln!("Cold trace: fragment_queued pos={pos:?} seq={seq} unix_ns={}",
                    std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_nanos()));
            } else {
                self.send_inner(reliable, body);
            }""".lstrip("\n"))
    replace(channel, "        match self.to_controller.send(Ok(command)) {", """
        let ack_trace = if std::env::var_os("PUMPKINBRIDGE_TRACE_COLD_TELEPORT").is_some()
            && let Command::ToServer(crate::commands::client_to_server::ToServerCommand::GotBlocks(ack)) = &command
        {
            let positions = ack.blocks.clone();
            Some((positions, std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_nanos())))
        } else {
            None
        };
        let result = self.to_controller.send(Ok(command));
        if result.is_ok() && let Some((positions, unix_ns)) = ack_trace {
            eprintln!("Cold trace: transport_ack positions={positions:?} unix_ns={unix_ns}");
        }
        match result {""".lstrip("\n"))
    replace(peer, "            Some(result) => result,", """
            Some(result) => {
                if std::env::var_os("PUMPKINBRIDGE_TRACE_COLD_TELEPORT").is_some()
                    && let Ok(Command::ToServer(crate::commands::client_to_server::ToServerCommand::GotBlocks(ack))) = &result
                {
                    eprintln!("Cold trace: peer_ack positions={:?} unix_ns={}", ack.blocks,
                        std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_nanos()));
                }
                result
            }""".lstrip("\n"))

    socket = src / "services/socket.rs"
    for variant in ("Send", "SendImmediate"):
        replace(peer, f"{variant}(SocketAddr, Vec<u8>),",
                f"{variant}(SocketAddr, Vec<u8>, Option<std::time::Instant>),")
        replace(peer, f"PeerToSocket::{variant}(self.remote_addr, raw)", f"""PeerToSocket::{variant}(self.remote_addr, raw,
            std::env::var_os("PUMPKINBRIDGE_DEPENDENCY_TRACE").map(|_| std::time::Instant::now()))""")
        replace(socket, f"PeerToSocket::{variant}(addr, data)",
                f"PeerToSocket::{variant}(addr, data, started)")
    replace(socket, "outgoing: VecDeque<(SocketAddr, Vec<u8>)>,",
            "outgoing: VecDeque<(SocketAddr, Vec<u8>, Option<std::time::Instant>)>,")
    replace(socket, "let (addr, data) = self.outgoing.pop_back().unwrap();",
            "let (addr, data, started) = self.outgoing.pop_back().unwrap();")
    replace(socket, "self.outgoing.push_front((addr, data))",
            "self.outgoing.push_front((addr, data, started))")
    immediate = "PeerToSocket::SendImmediate(addr, data, started) => self.outgoing.push_back((addr, data))"
    replace(socket, immediate, immediate.replace("push_back((addr, data))", "push_back((addr, data, started))"))
    replace(socket, "                    self.outgoing.push_back((addr, data));",
            "                    self.outgoing.push_back((addr, data, started));")
    replace(socket, "match self.socket.try_send_to(&data, addr) {", """
            let sent = self.socket.try_send_to(&data, addr);
            if sent.is_ok() && let Some(started) = started {
                eprintln!("Dependency timing: transport_socket_queue_ns={}", started.elapsed().as_nanos());
            }
            // Luanti datagrams put channel, type, and reliable sequence after the six-byte header.
            if sent.is_ok()
                && data.len() >= 10 && data[7] == 3
                && std::env::var_os("PUMPKINBRIDGE_TRACE_COLD_TELEPORT").is_some()
            {
                let seq = u16::from_be_bytes([data[8], data[9]]);
                let unix_ns = std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_nanos());
                eprintln!("Cold trace: udp_send channel={} seq={seq} unix_ns={unix_ns} socket_queue_ns={}",
                    data[6], started.map_or(0, |time| time.elapsed().as_nanos()));
            }
            match sent {""".lstrip("\n").lstrip(" "))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="New empty scratch directory")
    args = parser.parse_args()
    destination = args.destination.resolve()
    destination.mkdir()
    repository = Path(__file__).resolve().parents[1]
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--offline", "--format-version", "1",
         "--filter-platform", "x86_64-unknown-linux-gnu"], cwd=repository))
    project = destination / "project"
    project.mkdir()
    files = subprocess.check_output(["git", "ls-files", "-z"], cwd=repository).split(b"\0")
    for filename in filter(None, files):
        relative = Path(filename.decode())
        target = project / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(repository / relative, target)

    sources = {}
    for package in metadata["packages"]:
        source = package["source"] or ""
        if not source.startswith(("git+https://github.com/azalea-rs/azalea?",
                                  "git+https://github.com/l-koehler/luanti-rs?")):
            continue
        manifest = Path(package["manifest_path"])
        git_origin = source.removeprefix("git+").split("?", 1)[0]
        key = git_origin.rsplit("/", 1)[1]
        if key not in sources:
            root = next(parent for parent in manifest.parents if (parent / ".git").exists())
            clone = destination / key
            shutil.copytree(root, clone, ignore=shutil.ignore_patterns(".git", "target"))
            sources[key] = (git_origin, root, clone, {})
        _, root, clone, patches = sources[key]
        patches[package["name"]] = (clone / manifest.relative_to(root)).parent

    if set(sources) != {"azalea", "luanti-rs"}:
        raise ValueError("could not find both pinned dependency checkouts")
    config_dir = project / ".cargo"
    config_dir.mkdir(exist_ok=True)
    with (config_dir / "config.toml").open("w") as config:
        for origin, _, _, patches in sources.values():
            print(f'[patch.{json.dumps(origin)}]', file=config)
            for package, path in sorted(patches.items()):
                print(f'{package} = {{ path = {json.dumps(str(path))} }}', file=config)
    probe_azalea(sources["azalea"][2], project)
    probe_luanti(sources["luanti-rs"][2])
    print(project)


if __name__ == "__main__":
    main()
