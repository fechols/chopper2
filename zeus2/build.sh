#!/bin/sh
# Run from Git Bash in a VS developer shell, or on Linux. See MANUAL.md.
set -eu
cd "$(dirname "$0")/.."
: "${ZEUS2:=$PWD/../zeus2}"
: "${ZEUS_BIN:=$ZEUS2/target/release}"
: "${RUST_TOOLCHAIN:=nightly-2026-11-09}"
: "${PYTHON:=python3}"
# The Rust code uses option_env! to compile diagnostics only for test carts.
if [ -z "${CHOPPER_SCENARIO:-}" ]; then unset CHOPPER_SCENARIO; fi
case "${CHOPPER_FIXED_QUALITY:-}" in
    "") unset CHOPPER_FIXED_QUALITY ;;
    standard|reduced) ;;
    *) echo "CHOPPER_FIXED_QUALITY must be standard or reduced" >&2; exit 1 ;;
esac
out=$PWD/build-zeus2
mkdir -p "$out/world"
world=$out/world
cargo_home=${CARGO_HOME:-$HOME/.cargo}
sysroot=$(rustc "+$RUST_TOOLCHAIN" --print sysroot | tr -d '\r')
if command -v cygpath >/dev/null; then
    # The Git for Windows hard-link utility also happens to be named link.exe.
    if command -v cl.exe >/dev/null; then PATH=$(dirname "$(command -v cl.exe)"):$PATH; fi
    world=$(cygpath -am "$world")
    cargo_home=$(cygpath -aw "$cargo_home")
    ZEUS2=$(cygpath -au "$ZEUS2")
    ZEUS_BIN=$(cygpath -au "$ZEUS_BIN")
fi
# Cargo caches the compiled index. Regenerate it and the island together.
if [ ! -s "$out/world/island-v1.zst" ] || [ ! -f "$out/world.stamp" ]; then
    touch "$out/world.stamp"
fi
(
    CHOPPER_WORLD_DIR="$world" CHOPPER_BLOCK_KB=2048 POPULATION=auto \
    CARGO_ENCODED_RUSTFLAGS="$(printf '%s\037%s\037%s' '-Ctarget-feature=+atomics,+bulk-memory,+mutable-globals,+simd128' \
        "--remap-path-prefix=$cargo_home=cargo" "--remap-path-prefix=$sysroot=rust")" \
    cargo "+$RUST_TOOLCHAIN" build -p chopper2 --locked --release --target-dir build-zeus2/rust \
        --target wasm32-unknown-unknown -Zbuild-std=std,panic_abort
)
ZEUS_TURBO=1 ZEUS_CACHE_DIR="$out/sdk-cache" sh "$ZEUS2/sdk/build.sh" -O2 -Wl,-z,stack-size=8388608 \
    -DCHOPPER_Y_UP -DCHOPPER_RENDER_HEIGHT=720 \
    zeus2/host.c zeus2/zg.c zeus2/island.c zeus2/messages.c \
    "$out/rust/wasm32-unknown-unknown/release/libchopper2.a" -o "$out/main.wasm"
"$PYTHON" zeus2/pack.py "$ZEUS_BIN" "$@"
