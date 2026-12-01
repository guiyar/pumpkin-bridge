"""Apply identical benchmark-only probes to a BridgeTest or PumpkinBridge checkout."""
import argparse
from pathlib import Path

PROBE = r'''
use std::{fs::File, io::{BufWriter, Write}, sync::{Mutex, OnceLock}, time::Instant};

type Output = Mutex<(Instant, BufWriter<File>)>;
static OUTPUT: OnceLock<Option<Output>> = OnceLock::new();

pub fn clock() -> Option<Instant> {
    OUTPUT.get_or_init(|| {
        let path = std::env::var_os("PUMPKINBRIDGE_RUNTIME_TRACE")?;
        let mut file = BufWriter::new(File::create(path).expect("open runtime trace"));
        writeln!(file, "elapsed_ns,metric,value,aux").expect("write runtime trace");
        Some(Mutex::new((Instant::now(), file)))
    }).as_ref().map(|_| Instant::now())
}

pub fn record(metric: &str, value: u128, aux: usize) {
    if let Some(output) = OUTPUT.get().and_then(Option::as_ref) {
        let mut output = output.lock().expect("runtime trace lock");
        let elapsed = output.0.elapsed().as_nanos();
        writeln!(output.1, "{elapsed},{metric},{value},{aux}").expect("write runtime trace");
        if metric == "session_end" || metric == "queue_light" {
            output.1.flush().expect("flush runtime trace");
        }
    }
}
'''

def main(root):
    def rewrite(name, old, new):
        path = root / "src" / name
        source = path.read_text()
        if source.count(old) != 1:
            raise ValueError(f"expected one probe anchor in {path}: {old}")
        path.write_text(source.replace(old, new, 1))

    rewrite("main.rs", "mod handshake;", "mod runtime_probe;\nmod handshake;")
    (root / "src/runtime_probe.rs").write_text(PROBE)
    anchor = "    let nodes = build_node_array(state_arr, cave_air_glow, &sky, &block, media_state);"
    rewrite("s2c/world.rs", anchor, f'''    let probe_start = crate::runtime_probe::clock();
{anchor}
    if let Some(start) = probe_start {{
        crate::runtime_probe::record("mapblock_ns", start.elapsed().as_nanos(), 0);
    }}''')
    rewrite("state/world.rs", "impl LightCache {", """impl LightCache {
    pub fn section_count(&self) -> usize { self.sections.len() }
""")
    path = root / "src/translator.rs"
    if "c2s::process(t.unwrap()," in path.read_text():
        rewrite("translator.rs", "c2s::process(t.unwrap(),", "let command = t.unwrap();\n                c2s::process(command,")
    anchor = "c2s::process(command, &mut luanti_conn, &mut mc_client, &mut proxy_state).await;"
    rewrite("translator.rs", anchor, f'''let probe_kind = match &command {{
                    ToServerCommand::Playerpos(_) => Some("movement_ns"),
                    ToServerCommand::TSChatMessage(_) => Some("chat_ns"),
                    _ => None,
                }};
                let probe_start = probe_kind.and_then(|_| crate::runtime_probe::clock());
                {anchor}
                if let (Some(kind), Some(start)) = (probe_kind, probe_start) {{
                    crate::runtime_probe::record(kind, start.elapsed().as_nanos(), 0);
                }}''')
    anchor = "    let mut stream = IntervalStream::new"
    rewrite("translator.rs", anchor, """    let mut last_probe = crate::runtime_probe::clock();
    crate::runtime_probe::record("session_ready", 0, 0);
    let mut stream = IntervalStream::new""")
    anchor = "            _ = stream.next() => {"
    rewrite("translator.rs", anchor, anchor + """
                if let Some(last) = last_probe.as_mut() && last.elapsed() >= Duration::from_secs(1) {
                    crate::runtime_probe::record("queue_light", mc_conn.len() as u128, proxy_state.light.section_count());
                    *last = std::time::Instant::now();
                }
""")
    source = path.read_text()
    end = source.rfind("    }\n")
    path.write_text(source[:end + 6] + '    crate::runtime_probe::record("session_end", 0, 0);\n' + source[end + 6:])

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path)
    main(parser.parse_args().checkout)
