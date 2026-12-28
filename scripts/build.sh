#!/bin/sh
# Builds everything from source.
#   ./scripts/build.sh           the desktop packages for this system, in target/release/bundle
#   ./scripts/build.sh server    only target/release/openbot-server
#   ./scripts/build.sh ui        only the interface, for running the server with cargo
# Extra arguments go to the Tauri bundler, for example: ./scripts/build.sh desktop --bundles deb
set -eu
cd "$(dirname "$0")/.."
what=${1:-desktop}
[ $# -gt 0 ] && shift

./scripts/build-wasm.sh
npm --prefix ui ci
npm --prefix ui run build
[ "$what" = ui ] && exit 0

cargo build --release -p openbot-server
[ "$what" = server ] && exit 0

# The stand-alone server is packed beside the app, for server kits and for use without a window.
host=$(rustc -vV | sed -n 's/^host: //p')
case $host in *windows*) exe=.exe ;; *) exe= ;; esac
mkdir -p src-tauri/binaries
cp "target/release/openbot-server$exe" "src-tauri/binaries/openbot-server-$host$exe"
npx --yes @tauri-apps/cli@2 build "$@"
