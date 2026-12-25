#!/usr/bin/env bash
# task ears-arm: run the tests of the ears and of the phone's library on an arm64 processor that qemu plays, then
# read a recording with the phone's model. It is built for arm64 Linux, not for Android: the same Rust and C++, with
# the same instructions, but another C library and compiler. The times it prints are qemu's and say nothing of a phone.
#
# Usage: arm.sh (from the repository's root, in the flake's `arm` shell, which brings the compiler as $ARM_CC, the
# model as $EARS_MODEL and the recording as $EARS_CLIP)
set -euo pipefail

export CC_aarch64_unknown_linux_gnu=${ARM_CC}gcc
export CXX_aarch64_unknown_linux_gnu=${ARM_CC}g++
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=${ARM_CC}gcc
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER=qemu-aarch64
export TRANSCRIBE_CMAKE_ARGS="-DGGML_NATIVE=OFF -DGGML_CPU_ARM_ARCH=armv8.2-a+dotprod+fp16"

run() { cargo test --locked --release --target aarch64-unknown-linux-gnu --target-dir target "$@"; }
run -p taptoyap-ears
run --manifest-path android/engine/Cargo.toml
run --manifest-path android/engine/Cargo.toml --test clip -- --ignored --nocapture
echo "ears-arm: ok"
