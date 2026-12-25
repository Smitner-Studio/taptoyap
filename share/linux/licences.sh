#!/usr/bin/env bash
# Print the licence notices of every crate built into the x86_64 Linux program, which the release
# tarball carries beside it, or into what the MANIFEST of another workspace builds for TARGET. Each
# text is printed once, under the crates that ship it. A crate that ships no licence file is listed
# with the licence and the authors it declares.
#
# Usage: licences.sh [TARGET MANIFEST]
set -euo pipefail

target=${1:-x86_64-unknown-linux-gnu}
project=${2:-Cargo.toml}
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT

# `-e normal` leaves out what only builds or tests the program.
cargo tree --locked --manifest-path "$project" -e normal --target "$target" --prefix none -f '{p}' |
  awk '$1 !~ /^taptoyap/ { sub(/^v/, "", $2); print $1 " " $2 }' | sort -u > "$work/built"
cargo metadata --locked --manifest-path "$project" --format-version 1 --filter-platform "$target" |
  jq -r '.packages[] | [.name + " " + .version, .manifest_path, .license // "see its files",
    (.authors | join(", ") | if . == "" then "Its authors" else . end), .repository // ""] | @tsv' \
    > "$work/all"

mkdir "$work/texts"
: > "$work/bare"
while IFS=$'\t' read -r crate manifest licence authors home; do
  grep -qxF "$crate" "$work/built" || continue
  found=
  while IFS= read -r -d '' file; do
    found=1
    sum=$(sha256sum "$file" | cut -d ' ' -f 1)
    [ -e "$work/texts/$sum" ] || cp "$file" "$work/texts/$sum"
    printf '%s (%s)\n' "$crate" "$licence" >> "$work/texts/$sum.crates"
  done < <(find "$(dirname "$manifest")" -type f \
    \( -iname 'licen[sc]e*' -o -iname 'copying*' -o -iname 'copyright*' -o -iname 'notice*' -o -iname 'third-party*' -o -iname 'ofl*.txt' \) \
    ! -name '*.rs' ! -name '*.toml' ! -name '*.json' -print0)
  [ -n "$found" ] || printf '%s: %s. %s %s\n' "$crate" "$licence" "$authors" "$home" >> "$work/bare"
done < "$work/all"

echo "Tap to Yap is built with the software below. Its own licence is in LICENSE."
for crates in "$work"/texts/*.crates; do
  printf '\n%s\n' "================================================================"
  sort -u "$crates"
  printf '%s\n\n' "----------------------------------------------------------------"
  cat "${crates%.crates}"
done
printf '\n%s\n' "================================================================"
printf 'These ship no licence file, and declare:\n\n'
sort -u "$work/bare"
cat << 'MIT'

The Apache License 2.0 is in LICENSE. The MIT licence, copyright of the authors named above, reads:

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute,
sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or
substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT
NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT
OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
MIT
