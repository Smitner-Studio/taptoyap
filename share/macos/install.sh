#!/usr/bin/env bash
# Build Tap to Yap.app with its speech models inside, put it into the folder given, and link its command
# line into ~/.local/bin (`task app-install`, which then opens it). It needs no password but the one
# codesign asks for, and the checkout may go afterwards.
set -euo pipefail

into="$1"
case "$into" in
  /*) ;;
  *) echo "app-install: TO is a full path, such as /Applications, not $into" >&2; exit 1 ;;
esac
mkdir -p "$into"
bash share/macos/bundle.sh "$into"

binary="$into/Tap to Yap.app/Contents/MacOS/taptoyap"
bin="$HOME/.local/bin"
link="$bin/taptoyap"
mkdir -p "$bin"
# Only a link this script made is replaced.
if [ ! -e "$link" ] && [ ! -L "$link" ] ||
  { [ -L "$link" ] && [[ "$(readlink "$link")" = *"/Tap to Yap.app/Contents/MacOS/taptoyap" ]]; }; then
  ln -sfn "$binary" "$link"
  echo "app-install: ok, linked $link"
else
  echo "app-install: $link is something else and stays; the command is \"$binary\""
fi

old="$PWD/target/Tap to Yap.app"
if [ -d "$old" ]; then
  cat << SAY
app-install: an older way left the app in $old.
  If Login Items or the Dock point there, point them to $into/Tap to Yap.app,
  or the old one starts again at the next login. Then you can delete it.
SAY
fi

case ":$PATH:" in
  *":$bin:"*) exit 0 ;;
esac
# The login shell as macOS knows it: `nix develop` sets SHELL to its own.
# The lines are for the person's shell to expand, not this one.
# shellcheck disable=SC2016
case "$(/usr/bin/id -P | awk -F: '{ print $NF }')" in
  */fish) line='fish_add_path ~/.local/bin' ;;
  */bash) line='echo '\''export PATH="$HOME/.local/bin:$PATH"'\'' >> ~/.bash_profile' ;;
  *) line='echo '\''export PATH="$HOME/.local/bin:$PATH"'\'' >> ~/.zshrc' ;;
esac
cat << SAY
app-install: ~/.local/bin is not on your PATH. Run this line once, then open a new terminal:

  $line

SAY
