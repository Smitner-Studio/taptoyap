#!/usr/bin/env bash
# task ears-android: build the ears and their tests for a 64-bit Android phone, C++ and all, and link them;
# nothing is run. It takes Google's NDK from $ANDROID_NDK, else fetches it into target/ (784 MB from
# dl.google.com, by its checksum), which is under the licence of the Android SDK.
#
# Usage: android.sh (from the repository's root, in the flake's `android` shell, on x86-64 Linux)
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
bin=$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin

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
echo "ears-android: ok crates=$(wc -l <<< "$crates") tests=$(stat -c %s "$built") bytes, linked and not run"
