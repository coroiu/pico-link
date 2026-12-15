#!/bin/zsh
cd /private/tmp/claude-501/s/357422675596/scratchpad/l838
while ! grep -q finished D.run; do sleep 3; done
./arm.sh E1 480 w1 "LDAC RUNG 0" "BLE PARAMS 24 40 0 600 0" "BLE ADV 2" "BLE TRAFFIC 0" > E1.run 2>&1
./arm.sh E2 480 w5 "LDAC RUNG 0" "BLE PARAMS 160 300 4 600 0" "BLE ADV 2" "BLE TRAFFIC 1" > E2.run 2>&1
