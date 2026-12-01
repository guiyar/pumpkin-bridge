#!/usr/bin/env bash
# Run from the project checkout inside nix develop.
set -euo pipefail
current="$(realpath "${1:?instrumented current bridge executable}")"
export PUMPKINBRIDGE_UPSTREAM_BIN
PUMPKINBRIDGE_UPSTREAM_BIN="$(realpath "${2:?instrumented upstream BridgeTest executable}")"
historical_pumpkin="$(realpath "${3:?pinned protocol 776 Pumpkin executable}")"
current_pumpkin="$(command -v pumpkin)"
root="${PUMPKINBRIDGE_STATE_ROOT:-/tmp}"
failed=0
run() {
    local bridge="$1" java="$2" pumpkin="$3" run_name="$4"
    local run_root="$root/$run_name"
    mkdir -p "$run_root/bin"
    ln -s "$pumpkin" "$run_root/bin/pumpkin"
    if ! PUMPKINBRIDGE_STATE_ROOT="$run_root" PATH="$run_root/bin:$PATH" \
        python3 scripts/local-test.py benchmark --bridge "$bridge" --java-protocol "$java"; then
        printf 'Invalid run: %s\n' "$run_name" >&2
        failed=1
    fi
}
for n in 1 2 3; do
    if ((n % 2)); then
        run ./scripts/runtime-bridgetest-launch.sh 776 "$historical_pumpkin" "upstream-$n"
        run "$current" 777 "$current_pumpkin" "current-$n"
    else
        run "$current" 777 "$current_pumpkin" "current-$n"
        run ./scripts/runtime-bridgetest-launch.sh 776 "$historical_pumpkin" "upstream-$n"
    fi
done
exit "$failed"
