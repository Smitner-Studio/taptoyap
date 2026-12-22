#!/usr/bin/env bash
# Open the `target/Tap to Yap.app` that was built, in place of one that runs (`task app-open`).
set -euo pipefail

app="$PWD/target/Tap to Yap.app"
binary="$app/Contents/MacOS/taptoyap"
log="$PWD/target/taptoyap.log"
if [ ! -x "$binary" ]; then
  echo "app: not built yet, run: task app" >&2
  exit 1
fi

# The old one gets the time it needs to land its last words.
/usr/bin/pkill -TERM -f "$binary" || true
for _ in $(seq 80); do
  /usr/bin/pgrep -f "$binary" > /dev/null || break
  sleep 0.25
done

/usr/bin/open --stderr "$log" "$app"

# The speech model loads first, which takes a few seconds the first time.
for _ in $(seq 120); do
  if "$binary" status > /dev/null 2>&1; then
    cat << 'SAY'
Tap to Yap is in the menu bar. macOS asks for two things: the microphone, and to let Tap to Yap
control this Mac, which is what typing into another app takes. An exclamation mark in its icon means one
is missing: click it.

Then tap Command twice, speak, and tap it once to end; three seconds of quiet end it too. One tap of a
Bluetooth earbud can do the same: turn it on in the settings.
SAY
    exit 0
  fi
  sleep 0.5
done
echo "app: it did not start; the end of $log:" >&2
tail -n 15 "$log" >&2
exit 1
