#!/usr/bin/env bash
# task check-red: does `task check` notice a broken app? Each break is one edit to a copy of the
# committed source, built as the package is; the check must go red on it, and for that reason.
#
# Usage: red.sh (from the repository's root, in the flake's `check` shell)
set -euo pipefail

dir=$(mktemp -d)
trap 'rm -rf "${dir:?}"' EXIT

# broken NAME FILE SED WHY: WHY is what the check's last line must say.
broken() {
  local copy="$dir/$1" out last
  mkdir "$copy"
  git archive HEAD | tar -x -C "$copy"
  sed -i "$3" "$copy/$2"
  if git show "HEAD:$2" | cmp -s - "$copy/$2"; then
    echo "check-red: the break '$1' changes nothing in $2 any more" >&2
    return 1
  fi
  out=$(nix build --no-link --print-out-paths "path:$copy#default")
  last=$(python3 nix/check/check.py "$out/bin/taptoyap" "target/check-$1" | tee >(cat >&2) | tail -n 1) || true
  case $last in
    "check: red: "*"$4"*) echo "check-red: '$1' was noticed" ;;
    *)
      echo "check-red: '$1' was not noticed for what it is: $last" >&2
      return 1
      ;;
  esac
}

broken half-the-words src/core.rs \
  's/self\.sink\.end(&text);/self.sink.end(\&text[..text.len() \/ 2]);/' \
  'words are wrong'
broken any-window src/typing/mod.rs \
  's/let away = self\.only_start_window$/let away = false \&\& self.only_start_window/' \
  'while the person was in another window'
broken enter-after src/typing/desk.rs \
  's/args(paste_keys(shift))/args(paste_keys(shift)).args(["-k", "Return"])/' \
  'Enter was pressed'
# 192.0.2.1 is kept for documentation and is nobody's (RFC 5737).
broken calls-out src/core.rs \
  's/self\.sink\.end(&text);/let _ = std::net::TcpStream::connect_timeout(\&([192, 0, 2, 1], 9).into(), Duration::from_millis(50)); self.sink.end(\&text);/' \
  'inet_addr("192.0.2.1")'
echo "check-red: ok, all breaks went red"
