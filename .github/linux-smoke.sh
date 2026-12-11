#!/usr/bin/env bash
# Plays Kebitx Craft on a virtual X server and checks what is on the screen:
# the world is drawn, Escape opens the pause menu (which darkens it), and
# "Save and quit" ends the process cleanly. A virtual sound card records what
# the game plays: opening the menu must be heard.
set -euo pipefail
game=target/release/kebitx-craft
mkdir -p smoke
export DISPLAY=:99
Xvfb :99 -screen 0 1280x720x24 > smoke/xvfb.log 2>&1 &
xvfb=$!
trap 'kill $xvfb $recorder 2>/dev/null || true; pulseaudio --kill 2>/dev/null || true' EXIT
recorder=
for _ in $(seq 50); do [ -S /tmp/.X11-unix/X99 ] && break; sleep 0.1; done

export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-$(mktemp -d)}"
pulseaudio --start --exit-idle-time=-1
pactl load-module module-null-sink sink_name=virtual > /dev/null
pactl set-default-sink virtual

"$game" --bench 120 --no-save --shot smoke/render.png
"$game" --bench 60 --no-save --vivid --shot smoke/vivid.png
cmp -s smoke/render.png smoke/vivid.png && { echo "::error::vivid mode changed nothing"; exit 1; }

cp -r modding/addons addons   # the example add-ons, compiled when the world opens
"$game" --no-save > smoke/game.log 2>&1 &
pid=$!
sleep 6
brightness() { convert "$1" -colorspace Gray -format '%[fx:mean]' info:; }
import -window root smoke/world.png
[ "$(grep -c "^add-on compiled" smoke/game.log)" = "$(ls addons/*.yaml addons/*.toml | wc -l)" ] || { echo "::error::an add-on did not load"; cat smoke/game.log; exit 1; }
grep "^audio: PulseAudio" smoke/game.log || { echo "::error::no sound output"; cat smoke/game.log; exit 1; }
pactl list sink-inputs > smoke/sound-streams.txt
grep -q "Kebitx Craft" smoke/sound-streams.txt || { echo "::error::the sound server has no stream from the game"; exit 1; }
parec --latency-msec=30 --device=virtual.monitor --format=s16le --rate=44100 --channels=2 > smoke/sound.raw &
recorder=$!
xdotool windowfocus --sync "$(xdotool search --name 'Kebitx Craft' | head -n1)"
sleep 1
xdotool key Escape
sleep 1
import -window root smoke/menu.png
world=$(brightness smoke/world.png)
menu=$(brightness smoke/menu.png)
echo "brightness: world $world, menu $menu"
cat smoke/game.log
awk -v w="$world" -v m="$menu" 'BEGIN { exit !(w > 0.1 && m < w * 0.75) }' \
  || { echo "::error::the world or the pause menu is not on the screen"; exit 1; }

kill $recorder
peak=$(od -An -v -t d2 -w2 smoke/sound.raw | awk '{ v = $1 < 0 ? -$1 : $1; if (v > m) m = v } END { print m + 0 }')
echo "loudest sample: $peak of 32767"
rm smoke/sound.raw
[ "$peak" -gt 500 ] || { echo "::error::opening the menu made no sound"; exit 1; }

xdotool key Up      # wraps to "Save and quit"
sleep 0.5
xdotool key Return
for _ in $(seq 50); do kill -0 $pid 2>/dev/null || break; sleep 0.1; done
if kill -0 $pid 2>/dev/null; then echo "::error::the game did not quit"; kill $pid; exit 1; fi
wait $pid
if grep -i "X11 error" smoke/game.log; then echo "::error::the X server reported errors"; exit 1; fi
echo "Linux smoke test passed"
