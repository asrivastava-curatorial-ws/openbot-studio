#!/bin/sh
# Builds the engine for exported websites into ui/public/openbot.wasm.
# Needs the target once: rustup target add wasm32-unknown-unknown
set -eu
cd "$(dirname "$0")/.."
cargo build -p openbot-wasm --profile wasm --target wasm32-unknown-unknown
mkdir -p ui/public
cp "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/wasm/openbot_wasm.wasm" ui/public/openbot.wasm
ls -l ui/public/openbot.wasm
