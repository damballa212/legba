#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
target="${CARGO_TARGET_DIR:-$PWD/target}"
if [[ $(wasm-bindgen --version) != "wasm-bindgen 0.2.131" ]]; then
	echo "Build requires wasm-bindgen-cli 0.2.131" >&2
	exit 1
fi
cargo build --locked --manifest-path web/Cargo.toml --target-dir "$target" --target wasm32-unknown-unknown --release
wasm-bindgen --target web --out-dir web/dist --out-name quip --no-typescript "$target/wasm32-unknown-unknown/release/quip_ui.wasm"
