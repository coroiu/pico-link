#!/bin/zsh
# HD voice states (fake device), desktop and 390px. Needs `npx vite --port 5199`. Usage: shoot-voice.sh [outdir]
OUT=${1:-$(dirname $0)/voice}; mkdir -p $OUT
CH="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
shoot() { "$CH" --headless=new --disable-gpu --hide-scrollbars --window-size=$1 --virtual-time-budget=7000 --screenshot="$2" "$3" >/dev/null 2>&1 }
for v in none off starting on cvsd stopping failed dropped; do
  shoot 1100,760 "$OUT/$v-desktop.png" "http://localhost:5199/?fake=1&battery=80&voice=$v"
  echo "<body style='margin:0;background:#080810'><iframe src='/?fake=1&battery=80&voice=$v' style='border:0;width:390px;height:900px'></iframe>" > "$(dirname $0)/../public/_m.html"
  shoot 500,900 "$OUT/$v-mobile.png" "http://localhost:5199/_m.html"
  rm -f "$(dirname $0)/../public/_m.html"
done
shoot 1100,500 "$OUT/on-effects-tab.png" "http://localhost:5199/?fake=1&battery=80&voice=on&tab=fx"
