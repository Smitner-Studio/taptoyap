#!/bin/sh
# For a build without Nix: the speech library's crate, by the version and the checksum of Cargo.lock, with the patches
# beside this file, where .cargo/config.toml looks for it. With Nix, `nix develop` puts it there (flake.nix, speechFor).
set -eu
cd "$(dirname "$0")/../.."
lock() { sed -n '/^name = "transcribe-cpp-sys"$/,/^$/s/^'"$1"' = "\(.*\)"$/\1/p' Cargo.lock; }
crate=transcribe-cpp-sys-$(lock version)
mkdir -p target
curl -fsSL -o "target/$crate.crate" "https://static.crates.io/crates/transcribe-cpp-sys/$crate.crate"
echo "$(lock checksum)  target/$crate.crate" | sha256sum -c -
rm -rf "target/$crate" target/speech
tar -xzf "target/$crate.crate" -C target
for patch in ears/transcribe-cpp/*.patch; do
  patch -s -p1 -d "target/$crate" < "$patch"
done
mv "target/$crate" target/speech
