#!/bin/zsh
# usage: arm.sh NAME DUR MODE(none|idle|w1|w5) "cmd1" "cmd2" ...   (cmds sent at t=15s; DUR = seconds after last cmd)
NAME=$1; DUR=$2; MODE=$3; shift 3
D=/private/tmp/claude-501/s/357422675596/scratchpad/l838
R=/Users/andreas/code/esp32-bluetooth-tx/.worktrees/bd-pico-link-l838.2
cd $R
afplay $D/tone560.wav & TP=$!
echo $TP > $D/tone.pid
python3 tools/usb-console/cdc_rw.py --duration $((DUR+40)) --send-after 15 --delay 0.5 "$@" > $D/arm$NAME.log 2>&1 &
RP=$!
if [ "$MODE" != none ]; then
  sleep 22
  $D/../soak/venv/bin/python $D/blecli2.py $DUR $MODE > $D/cli$NAME.log 2>&1 &
fi
wait $RP
kill $TP 2>/dev/null
echo finished $NAME
