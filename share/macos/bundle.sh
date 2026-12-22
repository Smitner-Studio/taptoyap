#!/usr/bin/env bash
# Build `target/Tap to Yap.app` from this checkout and sign it (`task app-build`). The signature is
# the certificate `task mac-cert` made when there is one, else ad hoc: macOS then takes every build
# for another app and asks for its permissions again.
set -euo pipefail

if [ -z "${TAPTOYAP_MODEL_DIR:-}" ]; then
  exec nix develop -c bash "$0"
fi

name="Tap to Yap Local Signing"
id=studio.smitner.taptoyap
app="$PWD/target/Tap to Yap.app"

# The home folder's name stays out of the program: the compilers write the paths of the sources into it.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~"
export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=~" CXXFLAGS="${CXXFLAGS:-} -ffile-prefix-map=$HOME=~"
cargo build --release --locked
if grep -qF "$HOME" target/release/taptoyap; then
  echo "app: the program holds the path of your home folder" >&2
  exit 1
fi

# Everything is made beside the app that is there, which is replaced only by one with a good
# signature; whatever stops this between the two moves at the end, the old one goes back.
new=$(mktemp -d "$PWD/target/app.XXXXXX")
tidy() {
  if [ ! -e "$app" ] && [ -e "$new/old.app" ]; then
    mv "$new/old.app" "$app"
  fi
  rm -rf "${new:?}"
}
trap tidy EXIT
in="$new/Tap to Yap.app/Contents"
mkdir -p "$in/MacOS" "$in/Resources"
cp target/release/taptoyap "$in/MacOS/taptoyap"
# The system's own library in place of the one in the Nix store, which may be collected.
iconv=$(/usr/bin/otool -L "$in/MacOS/taptoyap" | awk '/\/nix\/store\/.*libiconv/ { print $1 }')
if [ -n "$iconv" ]; then
  /usr/bin/install_name_tool -change "$iconv" /usr/lib/libiconv.2.dylib "$in/MacOS/taptoyap" 2> /dev/null
fi
# Read whole before the search: `grep -q` leaves at the first match, and under pipefail the tool it cut
# off then turns "found" into "not found".
libraries=$(/usr/bin/otool -L "$in/MacOS/taptoyap")
if grep -q /nix/store/ <<< "$libraries"; then
  echo "app: the binary still needs a library from the Nix store" >&2
  exit 1
fi
cp LICENSE "$in/Resources/LICENSE"

# The icon, in the sizes macOS draws it at.
icons="$new/icons"
mkdir -p "$icons/taptoyap.iconset"
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    suffix=$([ "$scale" = 2 ] && echo "@2x" || true)
    # Up to 32 pixels a simpler drawing stays clear.
    drawing=$([ $((size * scale)) -le 32 ] && echo icon-small || echo icon)
    /usr/bin/sips -s format png -z $((size * scale)) $((size * scale)) \
      "share/macos/$drawing.svg" \
      --out "$icons/taptoyap.iconset/icon_${size}x${size}${suffix}.png" > /dev/null
  done
done
/usr/bin/iconutil -c icns -o "$in/Resources/taptoyap.icns" "$icons/taptoyap.iconset"

# The model stays in the Nix store, held by a link here; the app finds it through its environment.
nix-store --realise "$TAPTOYAP_MODEL_DIR" --add-root "$PWD/target/models" > /dev/null
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
cp share/macos/Info.plist "$in/Info.plist"
/usr/bin/plutil -insert CFBundleShortVersionString -string "$version" "$in/Info.plist"
/usr/bin/plutil -insert CFBundleVersion -string "$version" "$in/Info.plist"
/usr/bin/plutil -insert LSEnvironment -json '{}' "$in/Info.plist"
/usr/bin/plutil -insert LSEnvironment.TAPTOYAP_MODEL_DIR -string "$PWD/target/models" "$in/Info.plist"

identities=$(/usr/bin/security find-identity -v -p codesigning)
if grep -qF "\"$name\"" <<< "$identities"; then
  identity=$name
else
  identity=-
fi
# The hardened runtime: no program can load its code into the app and so borrow its permissions. It
# closes the microphone too, but for the entitlement.
/usr/bin/codesign --force --sign "$identity" --identifier "$id" \
  --options runtime --entitlements share/macos/entitlements.plist "$new/Tap to Yap.app"
/usr/bin/codesign --verify --strict "$new/Tap to Yap.app"
signature=$(/usr/bin/codesign -dv "$new/Tap to Yap.app" 2>&1)
if ! grep -q 'flags=.*runtime' <<< "$signature"; then
  echo "app: the signature lacks the hardened runtime" >&2
  exit 1
fi
# The old one goes with `new`; it was built without the hardened runtime if it is from before that,
# and as long as a copy of such a one is about, code can be loaded into it.
if [ -e "$app" ]; then
  mv "$app" "$new/old.app"
fi
mv "$new/Tap to Yap.app" "$app"
if [ "$identity" = - ]; then
  echo "app: ok $version signed=ad-hoc (macOS asks again after every build; task mac-cert makes a certificate that ends that)"
else
  echo "app: ok $version signed=\"$identity\""
fi
