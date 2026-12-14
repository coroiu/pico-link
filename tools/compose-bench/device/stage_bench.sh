#!/usr/bin/env bash
# Bead pico-link-u4vc.1: PSRAM art-staging bench driver. Needs a board running a build with
#   -DPICO_BOARD=pico_link_hw -DPL_DEBUG_REMOTE=ON -DPL_PSRAM_TEST=ON
# (panel NOT required; with a panel the WIRE mode draws garbage). One tool on the bus at a time.
#
#   stage_bench.sh <tag> [mode...]     tag: idle | usb-audio (just a label for the log name)
#   modes: BASE CODE PRIM QMI BG WIRE   (default: all six, one at a time)
#
# Run it TWICE per board: once with nothing playing (tag idle), once with the host streaming
# audio to the dongle (tag usb-audio; play any track, headphones need not be connected).
# Output: $OUT (default $TMPDIR/stage-<tag>-<time>.log); the lines that matter:
#   "psram bench stage <name> total|copy-only: ... med N us (X.YY MB/s)"
#   "psram STAGE qmi ..." (register decode) and "psram STAGE done mode=M".
# Capture the whole log into the bead; every mode must print its "done" line (else it did not run).
set -euo pipefail
ROOT="$(git rev-parse --show-toplevel)"; U="$ROOT/tools/usb-console"
TAG="${1:?tag idle|usb-audio}"; shift || true
MODES=("$@"); [[ ${#MODES[@]} -eq 0 ]] && MODES=(BASE CODE PRIM QMI BG WIRE)
FAIL=0
OUT="${OUT:-${TMPDIR:-/tmp}/stage-$TAG-$(date +%H%M%S).log}"
python3 "$U/cdc_reader.py" --quiet --out "$OUT" --max-seconds 900 >/dev/null 2>&1 &
RP=$!; trap 'kill $RP 2>/dev/null || true' EXIT
sleep 2
# The reader holds the bulk IN interface; the sender uses OUT (--no-confirm keeps it that way). Per cdc_sender docs they may
# not run concurrently on macOS (EACCES) -- if send fails, run modes by hand: reader, then sender.
for m in "${MODES[@]}"; do
  kill $RP 2>/dev/null || true; wait $RP 2>/dev/null || true
  python3 "$U/cdc_sender.py" --no-confirm --quiet --raw "PSRAM STAGE $m"
  python3 "$U/cdc_reader.py" --quiet --out "$OUT" --max-seconds 120 >/dev/null 2>&1 &
  RP=$!
  for _ in $(seq 120); do grep -q "STAGE done mode=$m" "$OUT" 2>/dev/null && break; sleep 1; done
  grep -q "STAGE done mode=$m" "$OUT" || { echo "NOT RUN: mode $m has no done line (treat as not run)" >&2; FAIL=1; }
done
echo "log: $OUT"
grep -c "psram bench stage" "$OUT" | sed 's/^/stage result lines: /'
grep -q "unknown mode\|COLD CONTROL FAILED\|CORRUPT" "$OUT" && { echo "WARN: log has unknown mode / COLD CONTROL FAILED / CORRUPT" >&2; FAIL=1; }
exit $FAIL
