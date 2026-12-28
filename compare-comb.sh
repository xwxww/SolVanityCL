#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
ids=${1:?pass 0 or 0,1}
export SV_RNG_THREADS=${2:?pass RNG threads per GPU}
cargo build --locked --release --features comb
IFS=, read -ra cards <<< "$ids"
for card in "${cards[@]}"; do
    SV_TEST_GPU=$card cargo test --locked --release --features comb
done
nvidia-smi --query-gpu=timestamp,index,clocks.sm,utilization.gpu,power.draw,temperature.gpu --format=csv -l 1 > comb-load.csv &
monitor=$!
trap 'kill "$monitor" 2>/dev/null || true' EXIT
echo "SV_RNG_THREADS=$SV_RNG_THREADS"
for pattern in Abcdefghij pump; do
    echo "pattern=$pattern"
    target/release/svbench "$ids" 30 21 256 - "$pattern"
done
