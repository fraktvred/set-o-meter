#!/bin/bash
# Inside the S3 container: frames of the page as it lands (the rise animation, slow under emulation), the settled
# page, then the spike's own measurements (page size, fonts, bridge speed) in report.json. Everything goes to /out.
set -u
Xvfb :99 -screen 0 1000x1000x24 &
export DISPLAY=:99
sleep 1
cd /repo/spikes/shell
./target/debug/spike-shell &
P=$!
for t in 4 5 6 8 12 16; do sleep 1; [ "$t" -ge 8 ] && sleep 3; import -window root -crop 400x820+0+0 "/out/t$t.png"; done
kill $P
SPIKE_REPORT=1 SPIKE_EXIT=1 timeout 60 ./target/debug/spike-shell > /out/report.json
