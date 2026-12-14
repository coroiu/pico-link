#!/bin/zsh
# Mic boost editor control (fake device). Needs `npx vite --port 5219`. Usage: shoot-micboost.sh [outdir]
OUT=${1:-$(dirname $0)/micboost}; mkdir -p $OUT
CH="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
shoot() { "$CH" --headless=new --disable-gpu --hide-scrollbars --window-size=$1 --virtual-time-budget=7000 --screenshot="$2" "$3" >/dev/null 2>&1 }
shoot 1100,1000 "$OUT/effects-desktop.png" "http://localhost:5219/?fake=1&battery=80&tab=fx"
shoot 1100,1000 "$OUT/effects-no-mic-desktop.png" "http://localhost:5219/?fake=1&battery=80&tab=fx&nomic=1"
echo "<body style='margin:0;background:#080810'><iframe src='/?fake=1&battery=80&tab=fx' style='border:0;width:390px;height:1800px'></iframe>" > "$(dirname $0)/../public/_m.html"
shoot 500,1800 "$OUT/effects-mobile.png" "http://localhost:5219/_m.html"
rm -f "$(dirname $0)/../public/_m.html"
