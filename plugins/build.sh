#!/usr/bin/env sh
# Builds the sample plugins for wasm32-wasip2 and copies them into rust/plugins/
# (the directory config.toml [plugins] dir = "plugins" points to).
set -e
HERE="$(cd "$(dirname "$0")" && pwd)"
rustup target add wasm32-wasip2 >/dev/null 2>&1 || true
cargo build --release --target wasm32-wasip2 --manifest-path "$HERE/hello/Cargo.toml"
cp "$HERE/hello/target/wasm32-wasip2/release/hello.wasm" "$HERE/hello.wasm"
echo "built $HERE/hello.wasm"
