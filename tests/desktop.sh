#!/bin/bash
# Run only inside the isolated desktop-test container on Xvfb. Uses a virtual microphone.
set -euo pipefail
export XDG_RUNTIME_DIR=/home/test/run
mkdir -m 700 "$XDG_RUNTIME_DIR"
pulseaudio -D --exit-idle-time=-1
pactl load-module module-null-sink sink_name=demo
pactl set-default-source demo.monitor
pactl list short sources
/app/myvoice & app=$!
trap 'kill "$app" 2>/dev/null || true' EXIT
window=$(xdotool search --sync --onlyvisible --name '^MyVoice$' | awk 'NR==1{print;exit}')
xdotool windowfocus "$window" sleep 1
import -window "$window" /results/window.png
xdotool key ctrl+shift+space sleep 1
import -window "$window" /results/record.png
paplay --device=demo /recording.wav
xdotool key ctrl+shift+space sleep 1
import -window "$window" /results/progress.png
# Observe the child lifetime; do not guess a fixed inference duration.
children=$(<"/proc/$app/task/$app/children")
for file in /proc/"$app"/task/*/children; do
  if [[ -r "$file" ]]; then children+=" $(<"$file")"; fi
done
for child in $children; do
  if [[ -r /proc/$child/comm && $(<"/proc/$child/comm") == whisper-cli ]]; then
    timeout 100s tail --pid="$child" -f /dev/null
  fi
done
xdotool sleep 1
import -window "$window" /results/after.png
xdotool mousemove --window "$window" 717 273 click 1 sleep 0.3
transcript=$(timeout 5 xclip -o -selection clipboard)
printf '%s\n' "$transcript"
[[ ${transcript,,} == *'your country'* ]]
# Record again while the editor owns focus. Attempt both typing and Clear.
# Check that capture really started, then cancel without replacing the text.
xdotool mousemove --window "$window" 134 367 click 1 key ctrl+a sleep 0.3
xdotool key ctrl+shift+space sleep 1
[[ -n $(pactl list short source-outputs) ]]
xdotool type --delay 40 'busyedit'
xdotool mousemove --window "$window" 506 273 click 1 sleep 0.3
xdotool key Escape sleep 1
[[ -z $(pactl list short source-outputs) ]]
# Seed an unrelated selection so a disabled Copy cannot produce a false pass.
printf 'sentinel' | xclip -selection clipboard -i
xdotool mousemove --window "$window" 717 273 click 1 sleep 0.3
[[ $(timeout 5 xclip -o -selection clipboard) == "$transcript" ]]
# Same Clear button and editor must work when idle.
xdotool mousemove --window "$window" 506 273 click 1 sleep 0.3
xdotool mousemove --window "$window" 134 367 click 1 sleep 0.3
xdotool type --delay 40 'idleedit'
printf 'sentinel' | xclip -selection clipboard -i
xdotool mousemove --window "$window" 717 273 click 1 sleep 0.3
[[ $(timeout 5 xclip -o -selection clipboard) == 'idleedit' ]]
printf 'Recording preserved the transcript; idle Clear and editing passed.\n'
xdotool mousemove --window "$window" 714 34 click 1 sleep 0.4
import -window "$window" /results/settings.png
