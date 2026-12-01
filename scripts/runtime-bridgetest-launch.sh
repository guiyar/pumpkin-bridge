#!/usr/bin/env bash
# Give upstream BridgeTest the offline fixture in its expected XDG layout.
set -euo pipefail
assets="$XDG_DATA_HOME/bridgetest/bridgetest_assets"
mkdir -p "$XDG_CONFIG_HOME" "$assets/textures" "$assets/models"
printf '1\n' > "$assets/version.txt"
ln -s "$PUMPKINBRIDGE_TEXTURES" "$XDG_DATA_HOME/bridgetest/textures"
if [[ ${1:-} == --config ]]; then
    shift 2
fi
exec "${PUMPKINBRIDGE_UPSTREAM_BIN:?set to the instrumented BridgeTest executable}" "$@"
