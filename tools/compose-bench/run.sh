#!/bin/sh
# Runs compose_bench N times (default 3) and writes OUT.1.tsv .. OUT.N.tsv.
# usage: run.sh OUT [N] [case prefixes...]   (run from the repo root)
set -e
out=$1; n=${2:-3}; shift; [ $# -gt 0 ] && shift
cargo build --release -p pico-link-core --example compose_bench 2>/dev/null
i=1
while [ "$i" -le "$n" ]; do
  target/release/examples/compose_bench --tsv "$@" > "$out.$i.tsv"
  i=$((i + 1))
done
