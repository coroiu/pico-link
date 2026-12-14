#!/bin/zsh
# Top bar at 390 / 500 / 640 / 1200 px on Home, Effects, Settings (fake device). Needs `npx vite --port 5199`.
# EXTRA_Q="battery=15" adds query params (headphone battery level).
OUT=${1:-$(dirname $0)/topbar}; mkdir -p $OUT
CH="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
for tab in home fx settings; do
  for w in 390 500 640 760 840 1200; do
    q="fake=1&tab=$tab${EXTRA_Q:+&$EXTRA_Q}"
    echo "<body style='margin:0;background:#080810'><iframe src='/?$q' style='border:0;width:${w}px;height:260px'></iframe>" > "$(dirname $0)/../public/_m.html"
    "$CH" --headless=new --disable-gpu --hide-scrollbars --window-size=$((w>500?w:500)),260 --virtual-time-budget=6000 --screenshot="$OUT/$tab-$w.png" "http://localhost:5199/_m.html" >/dev/null 2>&1
    rm -f "$(dirname $0)/../public/_m.html"
  done
done
