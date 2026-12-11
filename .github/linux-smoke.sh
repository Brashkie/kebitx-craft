#!/usr/bin/env bash
# Plays Kebitx Craft on a virtual X server and checks what is on the screen:
# the world is drawn, Escape opens the pause menu (which darkens it), and
# "Save and quit" ends the process cleanly.
set -euo pipefail
game=target/release/kebitx-craft
mkdir -p smoke
export DISPLAY=:99
Xvfb :99 -screen 0 1280x720x24 > smoke/xvfb.log 2>&1 &
xvfb=$!
trap 'kill $xvfb 2>/dev/null || true' EXIT
for _ in $(seq 50); do [ -S /tmp/.X11-unix/X99 ] && break; sleep 0.1; done

"$game" --bench 120 --no-save --shot smoke/render.png

"$game" --no-save > smoke/game.log 2>&1 &
pid=$!
sleep 6
brightness() { convert "$1" -colorspace Gray -format '%[fx:mean]' info:; }
import -window root smoke/world.png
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

xdotool key Up      # wraps to "Save and quit"
sleep 0.5
xdotool key Return
for _ in $(seq 50); do kill -0 $pid 2>/dev/null || break; sleep 0.1; done
if kill -0 $pid 2>/dev/null; then echo "::error::the game did not quit"; kill $pid; exit 1; fi
wait $pid
if grep -i "X11 error" smoke/game.log; then echo "::error::the X server reported errors"; exit 1; fi
echo "Linux smoke test passed"
