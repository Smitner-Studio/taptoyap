#!/usr/bin/env bash
# task try: run BIN (`taptoyap run`) in the foreground, pausing an installed Tap to Yap meanwhile.
#
# The binds are not touched. The Home Manager module's Hyprland binds run the installed
# `taptoyap tap down|up` and `taptoyap sent`, which talk to whichever instance owns
# `$XDG_RUNTIME_DIR/taptoyap.sock`: with the installed service paused, that is this one. Without
# those binds (no module, another compositor) this says what to bind.
#
# Usage: try.sh BIN        Exit: BIN's own.
set -u
bin=${1:?usage: try.sh BIN}

pid=
timer=
unit=0
# The app is stopped and the service started again however this ends. A launcher that stops this
# with TERM follows with KILL (a runner's 1 h limit did), so the cleanup is the exit trap.
# shellcheck disable=SC2329 # run by the EXIT trap
restore() {
  [ -n "$timer" ] && kill "$timer" 2> /dev/null
  timer=
  # The app runs in the background so the traps fire on a signal; stop it here, by force after
  # 5 s, so a stuck app cannot keep the installed service paused.
  if [ -n "$pid" ]; then
    kill "$pid" 2> /dev/null
    for _ in $(seq 50); do
      kill -0 "$pid" 2> /dev/null || break
      sleep 0.1
    done
    kill -9 "$pid" 2> /dev/null
    wait "$pid" 2> /dev/null
    pid=
  fi
  # After the trial has let go of the socket and the lock.
  if [ "$unit" = 1 ]; then
    unit=0
    # A service that failed to start while the try held the lock may be past its start limit.
    systemctl --user reset-failed taptoyap.service 2> /dev/null
    if systemctl --user start taptoyap.service; then
      echo "try: the installed Tap to Yap is running again"
    else
      echo "try: the installed Tap to Yap is still stopped; run: systemctl --user start taptoyap.service" >&2
    fi
  fi
}
trap restore EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

# An installed Tap to Yap (the Home Manager module's user service) holds the socket, the lock and
# the earbud: pause it for the try and start it again when the try ends, however it ends. An
# installed, enabled service found stopped is started again too, so the desk ends as the module
# meant. An instance running outside the service needs no handling here: `run` replaces it.
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
if systemctl --user is-active --quiet taptoyap.service 2> /dev/null; then
  systemctl --user stop taptoyap.service || exit 1
  unit=1
  echo "try: the installed Tap to Yap is paused for this try; it starts again when the try ends"
  echo "try: if this dies without that, run: systemctl --user start taptoyap.service"
elif systemctl --user is-enabled --quiet taptoyap.service 2> /dev/null; then
  unit=1
  echo "try: the installed Tap to Yap was found stopped; it starts when the try ends"
fi

# A launcher may start this without the session's environment (a runner that gives no
# HYPRLAND_INSTANCE_SIGNATURE). Find the running instance by its socket and export it, so the
# app's typing reaches Hyprland.
if [ -z "${HYPRLAND_INSTANCE_SIGNATURE:-}" ] && command -v hyprctl > /dev/null; then
  for sock in "$XDG_RUNTIME_DIR"/hypr/*/.socket.sock; do
    [ -S "$sock" ] || continue
    sig=$(basename "$(dirname "$sock")")
    if HYPRLAND_INSTANCE_SIGNATURE=$sig hyprctl version > /dev/null 2>&1; then
      export HYPRLAND_INSTANCE_SIGNATURE=$sig
      echo "try: found Hyprland instance $sig"
      break
    fi
  done
fi

# Without the module's binds nothing here reaches the app from a key: say what to bind.
if ! { [ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ] && hyprctl binds -j 2> /dev/null | grep -q 'taptoyap: '; }; then
  echo "try: no Tap to Yap binds found; bind Super's press to 'taptoyap tap down', its release to 'taptoyap tap up' and Enter to 'taptoyap sent' (the installed taptoyap, or $bin)"
fi

# Each reading (place, length, peak, text) is traced, and kept in a log on the runtime tmpfs
# (gone at logout) so a run can be read back.
log="$XDG_RUNTIME_DIR/taptoyap-try.log"
echo "try: the piece trace goes to $log"
TAPTOYAP_TRACE=1 "$bin" run 2> >(tee "$log" >&2) &
pid=$!
# A runner may stop a line at 1 h with a kill; end first, cleanly, and say so.
sleep 3300 &
timer=$!
wait -n "$pid" "$timer"
status=$?
if ! kill -0 "$timer" 2> /dev/null; then
  timer=''
  echo "try: 55 minutes are up, so this try ends here (the runner's limit is 1 h); run it again to go on"
fi
exit "$status"
