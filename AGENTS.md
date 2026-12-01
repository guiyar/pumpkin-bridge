# Working on PumpkinBridge

- Keep this repository a Git fork of BridgeTest. The canonical `upstream`
  remote is `https://codeberg.org/l-koehler/bridgetest`. The deployment
  `origin` remote is `ssh://forgejo@server.local/steve/pumpkin-bridge.git`.
- Preserve shared ancestry, upstream authorship, notices and licenses. Bring
  in upstream changes using ordinary Git fetch, merge, rebase or cherry-pick.
  Keep general BridgeTest improvements separate from Pumpkin-specific changes
  where practical. Preserve the upstream module layout.
- Provision project tools and external binaries through the NixOS 26.11
  flake. Run Cargo and integration commands through `nix develop --command`.
  Keep Cargo.lock, flake.lock and source pins checked in.
- Prefer Nixpkgs packages and their binary substitutes. Scope compatibility
  overrides to the shells that need them. Run heavy Cargo, Nix and baseline
  builds sequentially and reuse existing build outputs.
- For potentially long-running commands, including builds and tests, avoid
  polling or continuously monitoring output; capture output and use completion
  notifications with the exit status, inspecting only relevant logs or
  diagnostics when needed.
- Run integration tests against a project-managed, loopback Pumpkin instance.
  Keep the authoritative world and gameplay state on Pumpkin.
- Keep commits small and independently testable. Update the relevant docs
  when behavior or evidence changes. Record implementation decisions in
  ARCHITECTURE.md, protocol and gameplay verification in COMPATIBILITY.md,
  measured workloads and results in BENCHMARKS.md, and milestone progress in
  ROADMAP.md. Distinguish source compatibility, builds, protocol smoke tests,
  and graphical gameplay verification. Mark checks that did not run.

- Before committing Rust changes, format and lint with the pinned tools.
  Run `nix develop .#rust --command cargo fmt --all`, then
  `nix develop .#rust --command cargo fmt --all -- --check` and
  `nix develop .#rust --command cargo clippy --release --workspace --all-targets --locked`.
  Fix new findings before committing. Clippy correctness findings
  fail the check, as do production unwraps, expects and explicit panics.
  Document local exceptions for checked source-data invariants and tests.
  Complexity and function length guide review.
- Add a deterministic regression test for reproducible correctness fixes.
  Cover changed trust boundaries and state transitions without a global
  line-coverage quota. Keep unit tests independent of networking and displays.
