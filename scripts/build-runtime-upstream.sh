#!/usr/bin/env bash
# Run from the project checkout inside nix develop.
set -euo pipefail
destination="${1:?new checkout directory}"
data_cache="${2:?local minecraft-data Git repository containing the locked commit}"
upstream=093807327ea75fbaff91ee3f5dc56c83dbe2efdd
data_pin=46b78398b6f351958e02fbd266424f0ee0ab138b
mkdir "$destination"
destination="$(realpath "$destination")"
git archive "$upstream" | tar -xf - -C "$destination"
python3 scripts/instrument-runtime.py "$destination"
export MINECRAFT_DATA_REPO_PATH="$destination/minecraft-data"
git clone --shared --no-checkout "$data_cache" "$MINECRAFT_DATA_REPO_PATH"
git -C "$MINECRAFT_DATA_REPO_PATH" checkout --detach "$data_pin"
cargo build --release --locked --manifest-path "$destination/Cargo.toml"
