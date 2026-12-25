#!/usr/bin/env bash
# task ears-android: build the ears' tests for a 64-bit Android phone, C++ and all, and link them, then build the
# phone app's libyap.so and put it where the app's build takes it; nothing is run. It takes Google's NDK from
# $ANDROID_NDK, else (on x86-64 Linux) fetches it into target/ (784 MB from dl.google.com, by its checksum), which is
# under the licence of the Android SDK.
#
# Usage: android.sh (from the repository's root, in the flake's `android` shell)
set -euo pipefail

triple=aarch64-linux-android
work=$PWD/target/android
ndk=${ANDROID_NDK:-$work/android-ndk-r29}
mkdir -p "$work/link"
if [ ! -d "$ndk" ]; then
  curl -fsSL --retry 3 -o "$work/ndk.zip" https://dl.google.com/android/repository/android-ndk-r29-linux.zip
  echo "87e2bb7e9be5d6a1c6cdf5ec40dd4e0c6d07c30b  $work/ndk.zip" | sha1sum -c
  unzip -q "$work/ndk.zip" -d "$work"
  rm "$work/ndk.zip"
fi
bin=$(echo "$ndk"/toolchains/llvm/prebuilt/*/bin)

# transcribe.cpp asks for the C++ runtime and the threads by the names other systems have. Here the first
# is called c++_static, and the second is in libc.
echo 'INPUT(-lc++_static -lc++abi)' > "$work/link/libstdc++.so"
printf '!<arch>\n' > "$work/link/libpthread.a"

export CC_aarch64_linux_android=$bin/${triple}33-clang
export CXX_aarch64_linux_android=$bin/${triple}33-clang++
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$CC_aarch64_linux_android
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-L native=$work/link"
export CMAKE_TOOLCHAIN_FILE_aarch64_linux_android=$ndk/build/cmake/android.toolchain.cmake
# The processor of a phone from 2021 or later; an app has to refuse one without these instructions.
export TRANSCRIBE_CMAKE_ARGS="-DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-33 -DANDROID_STL=c++_static -DGGML_NATIVE=OFF -DGGML_CPU_ARM_ARCH=armv8.2-a+dotprod+fp16"

crates=$(cargo tree --locked -p taptoyap-ears --target "$triple" -e normal --prefix none | sort -u)
if grep -q '^gpui' <<< "$crates"; then
  echo "ears-android: red: the ears need the window toolkit" >&2
  exit 1
fi
cargo build --locked --release -p taptoyap-ears --target "$triple"
built=$(cargo test --locked --release --no-run -p taptoyap-ears --target "$triple" --message-format json |
  jq -r 'select(.executable != null) | .executable')
about=$("$bin/llvm-readelf" -hd "$built")
grep -E 'Machine:|NEEDED' <<< "$about"
grep -q 'Machine:.*AArch64' <<< "$about"

yap=(--locked --release --manifest-path android/engine/Cargo.toml --target "$triple" --target-dir target)
cargo fmt --check --manifest-path android/engine/Cargo.toml
cargo clippy "${yap[@]}" --all-targets -- -D warnings
cargo build "${yap[@]}"
lib=target/$triple/release/libyap.so
about=$("$bin/llvm-readelf" -ldW "$lib")
grep NEEDED <<< "$about"
if awk '$1 == "LOAD" && $NF != "0x4000" { bad = 1 } END { exit !bad }' <<< "$about"; then
  echo "ears-android: red: libyap.so does not load on a phone with pages of 16 KB" >&2
  exit 1
fi
names=$("$bin/llvm-nm" -D --defined-only "$lib" | awk '{ print $NF }')
if grep -v '^Java_studio_smitner_taptoyap_Engine_' <<< "$names"; then
  echo "ears-android: red: libyap.so shows more than the names Java calls" >&2
  exit 1
fi
out=android/app/src/main/jniLibs/arm64-v8a
mkdir -p "$out"
cp "$lib" "$out/"
# What is in it goes into the app beside it.
bash share/linux/licences.sh "$triple" android/engine/Cargo.toml |
  sed 's/ in LICENSE\./ in Apache-2.0.txt./' > android/licences/EARS.txt
grep -q '^jni-sys ' android/licences/EARS.txt
echo "ears-android: ok crates=$(wc -l <<< "$crates") tests=$(stat -c %s "$built") bytes, linked and not run;" \
  "libyap.so=$(stat -c %s "$lib") bytes, $(wc -l <<< "$names") names"
