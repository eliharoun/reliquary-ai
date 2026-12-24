#!/bin/sh
set -eu
export CARGO_NET_OFFLINE=true
case "$1" in
    gguf|safetensors|record|sums|index) ;;
    *) exit 2 ;;
esac
mkdir -p "fuzz/corpus/$1"
if [ "$1" = index ]; then
    cargo run --quiet --locked --offline --manifest-path fuzz/Cargo.toml --example mutation -- index --emit-seed >"fuzz/corpus/$1/seed"
else
    cp "fuzz/seeds/$1" "fuzz/corpus/$1/seed"
fi
exec cargo +nightly fuzz run "$1" -- -max_total_time=301 -max_len=1048576 -timeout=10 -rss_limit_mb=1024 -print_final_stats=1
