#!/bin/sh
# Cross-build an ARMv6 (Pi 1) static musl binary from an x86_64 Debian/Ubuntu PC.
# Needs: rustup target add arm-unknown-linux-musleabihf; apt install gcc-arm-linux-gnueabihf
# gcc only compiles the C parts of `ring`, for ARMv6. Rust's own linker and musl do the
# linking, because Ubuntu's libgcc and startup files are built for ARMv7.
set -eu
export CARGO_TARGET_ARM_UNKNOWN_LINUX_MUSLEABIHF_LINKER=rust-lld
export CC_arm_unknown_linux_musleabihf=arm-linux-gnueabihf-gcc
export CFLAGS_arm_unknown_linux_musleabihf="-march=armv6 -marm -mfpu=vfp -mfloat-abi=hard -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=0 -U_TIME_BITS -U_FILE_OFFSET_BITS"
cargo build --locked --release --target arm-unknown-linux-musleabihf "$@"
