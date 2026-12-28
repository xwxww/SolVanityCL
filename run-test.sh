#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release --locked
python3 verify.py 0,1
for ids in 0 1 0,1; do
    target/release/svbench "$ids" 15 20 128 - Abcdefghij
done
target/release/svbench 0,1 30 20 128 - pump
