#!/bin/zsh
# Headless-Chrome screenshots of every Backup/Restore dev scenario.
# Needs `npx vite --port 5199` running. Usage: shoot.sh [outdir]
OUT=${1:-$(dirname $0)/s7}
CH="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
for sc in idle old review reviewMixed emptyBoard editor newerFirmware upToDate storeFull deviceBusy invalid applying done partial conflictOnce noSessionOnce transportMidApply; do
  "$CH" --headless=new --disable-gpu --hide-scrollbars --window-size=1200,1100 --virtual-time-budget=7000 --screenshot="$OUT/$sc-desktop.png" "http://localhost:5199/?fakeBackup=$sc" >/dev/null 2>&1
  # Headless Chrome will not go below ~500px wide: frame the page in a 390px iframe so it sees a real 390px viewport.
  # (served from the vite origin: a cross-origin file:// frame never finished loading)
  echo "<body style='margin:0;background:#080810'><iframe src='/?fakeBackup=$sc' style='border:0;width:390px;height:1500px'></iframe>" > "$(dirname $0)/../public/_m.html"
  "$CH" --headless=new --disable-gpu --hide-scrollbars --window-size=500,1500 --virtual-time-budget=9000 --screenshot="$OUT/$sc-mobile.png" "http://localhost:5199/_m.html" >/dev/null 2>&1
  rm -f "$(dirname $0)/../public/_m.html"
done
