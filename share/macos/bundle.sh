#!/usr/bin/env bash
# Build `target/Tap to Yap.app` from this checkout and sign it (`task app-build`). It finds its speech
# models through a link in `target`, so it needs the checkout. With a folder as its argument
# (`install.sh`) the app goes there with the models inside, and needs nothing else. The signature is
# the certificate `task mac-cert` made when there is one, else ad hoc: macOS then takes every build
# for another app and asks for its permissions again.
set -euo pipefail

if [ -z "${TAPTOYAP_MODEL_DIR:-}" ]; then
  exec nix develop -c bash "$0" "$@"
fi

name="Tap to Yap Local Signing"
id=studio.smitner.taptoyap
into="${1:-}"
app="${into:-$PWD/target}/Tap to Yap.app"

# The home folder's name stays out of the program: the compilers write the paths of the sources into it.
# With a space in that name, each needs a way of its own to be told: cargo's list, and a file for clang.
read -ra flags <<< "${RUSTFLAGS:-}"
flags+=("--remap-path-prefix=$HOME=~")
CARGO_ENCODED_RUSTFLAGS=$(IFS=$'\037' && echo "${flags[*]}")
export CARGO_ENCODED_RUSTFLAGS
map="-ffile-prefix-map=$HOME=~"
case "$HOME" in
  *" "*)
    clang=$(mktemp -d /tmp/taptoyap.XXXXXX)
    echo "\"$map\"" > "$clang/home.cfg"
    map="--config=$clang/home.cfg"
    ;;
esac
export CFLAGS="${CFLAGS:-} $map" CXXFLAGS="${CXXFLAGS:-} $map"
# What `taptoyap --version` says behind the version. Only a checkout has a commit, and only there is
# git asked: a Mac without it answers the name with an offer to install it.
if [ -e .git ]; then
  TAPTOYAP_COMMIT=$(git describe --always --dirty --abbrev=7 --exclude '*' 2> /dev/null || true)
  export TAPTOYAP_COMMIT
fi
cargo build --release --locked
if grep -qF "$HOME" target/release/taptoyap; then
  echo "app: the program holds the path of your home folder" >&2
  exit 1
fi

# The trial's library and no other (.cargo/config.toml): a word its second look leaves in the program.
if ! grep -q respell target/release/taptoyap; then
  echo "app: the program lacks the patched speech library" >&2
  exit 1
fi

# Everything is made beside the app that is there, which is replaced only by one with a good
# signature; whatever stops this between the two moves at the end, the old one goes back. The folder is on the
# same disk as the app, so that both moves are renames and no half app is ever there.
new=$(mktemp -d "${into:-$PWD/target}/.taptoyap.XXXXXX")
tidy() {
  if [ ! -e "$app" ] && [ -e "$new/old.app" ]; then
    mv "$new/old.app" "$app"
  fi
  rm -rf "${new:?}"
  if [ -n "${clang:-}" ]; then rm -rf "${clang:?}"; fi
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
    # Up to 32 pixels a flat drawing stays clear; above that it is the Linux launchers' picture.
    icon=macos/icon-small.svg
    [ $((size * scale)) -le 32 ] || icon=icons/hicolor/512x512/apps/taptoyap.png
    /usr/bin/sips -s format png -z $((size * scale)) $((size * scale)) \
      "share/$icon" \
      --out "$icons/taptoyap.iconset/icon_${size}x${size}${suffix}.png" > /dev/null
  done
done
/usr/bin/iconutil -c icns -o "$in/Resources/taptoyap.icns" "$icons/taptoyap.iconset"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
cp share/macos/Info.plist "$in/Info.plist"
/usr/bin/plutil -insert CFBundleShortVersionString -string "$version" "$in/Info.plist"
/usr/bin/plutil -insert CFBundleVersion -string "$version" "$in/Info.plist"
if [ -n "$into" ]; then
  mkdir "$in/Resources/models"
  cp -L "$TAPTOYAP_MODEL_DIR"/*.gguf "$in/Resources/models/"
  chmod 644 "$in/Resources/models"/*
else
  # The models stay in the Nix store, held by a link here; the app finds them through its environment.
  nix-store --realise "$TAPTOYAP_MODEL_DIR" --add-root "$PWD/target/models" > /dev/null
  /usr/bin/plutil -insert LSEnvironment -json '{}' "$in/Info.plist"
  /usr/bin/plutil -insert LSEnvironment.TAPTOYAP_MODEL_DIR -string "$PWD/target/models" "$in/Info.plist"
fi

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
# One that does not start never takes the place of one that does.
built=$("$in/MacOS/taptoyap" --version)
# The old one goes with `new`; it was built without the hardened runtime if it is from before that,
# and as long as a copy of such a one is about, code can be loaded into it.
if [ -e "$app" ]; then
  mv "$app" "$new/old.app"
fi
mv "$new/Tap to Yap.app" "$app"
if [ "$identity" = - ]; then
  echo "app: ok $built signed=ad-hoc (macOS asks again after every build; task mac-cert makes a certificate that ends that)"
else
  echo "app: ok $built signed=\"$identity\""
fi
