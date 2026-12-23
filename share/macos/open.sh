#!/usr/bin/env bash
# Open a Tap to Yap.app in place of the one that runs, wherever that one lies: open.sh APP LOG.
set -euo pipefail

app="$(cd "$1" 2> /dev/null && pwd -P)" || app="$1"
log="$2"
binary="$app/Contents/MacOS/taptoyap"
if [ ! -x "$binary" ]; then
  echo "app: $app is not there, run: task app" >&2
  exit 1
fi

# The running app holds this file open (src/control.rs); on a Mac it refuses a second one.
lock="${XDG_RUNTIME_DIR:-$(/usr/bin/getconf DARWIN_USER_TEMP_DIR)}/taptoyap.lock"
running() { /usr/sbin/lsof -t -- "$lock" 2> /dev/null || true; }

# TERM is the menu's Quit, and gives the old one the time it needs to land its last words: 150 s at most, as
# TERM_GRACE in src/control.rs, for a speech model that hangs.
for pid in $(running); do
  echo "app: asking the one that runs to quit: $(/bin/ps -o comm= -p "$pid" || true)"
  kill -TERM "$pid" 2> /dev/null || true
done
for _ in $(seq 600); do
  [ -n "$(running)" ] || break
  sleep 0.25
done
if [ -n "$(running)" ]; then
  echo "app: the one that runs did not quit; click Tap to Yap in the menu bar, Quit, and try again" >&2
  exit 1
fi

/usr/bin/open -n --stderr "$log" "$app"

# The speech model loads first, which takes a few seconds the first time.
for _ in $(seq 120); do
  pid=$(running | head -n 1)
  if [ -n "$pid" ] && [ "$(/bin/ps -o comm= -p "$pid")" = "$binary" ] && "$binary" status > /dev/null 2>&1; then
    echo "app: ok, this one runs now: $app"
    cat << 'SAY'
Tap to Yap is in the menu bar. macOS asks for two things: the microphone, and to let Tap to Yap
control this Mac, which is what typing into another app takes. A warning sign in the menu bar means
one is missing: click it.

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
