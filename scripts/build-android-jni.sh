#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:?usage: build-android-jni.sh OUTPUT_DIRECTORY}"
ndk="${ANDROID_NDK_HOME:-${ANDROID_HOME:?Set ANDROID_HOME or ANDROID_NDK_HOME}/ndk/28.2.13676358}"
host="$(uname -s | tr '[:upper:]' '[:lower:]')-x86_64"
bin="$ndk/toolchains/llvm/prebuilt/$host/bin"
cc="$bin/aarch64-linux-android26-clang"
[[ -x "$cc" ]] || { echo "Missing NDK compiler: $cc" >&2; exit 1; }
export CC_aarch64_linux_android="$cc"
export AR_aarch64_linux_android="$bin/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$cc"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="${CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS:-} -C link-arg=-Wl,-z,max-page-size=16384"
cargo build --locked --release --target aarch64-linux-android -p summit-jni
native="${CARGO_TARGET_DIR:-$PWD/target}/aarch64-linux-android/release/libsummit_jni.so"
mkdir -p "$out/arm64-v8a"
install -m 755 "$native" "$out/arm64-v8a/libsummit_jni.so"
