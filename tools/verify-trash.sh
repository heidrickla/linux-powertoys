#!/bin/bash
# Test the real GIO Trash call against one synthetic file in a private HOME.
set -euo pipefail
cd "$(dirname "$0")/.."
lab=$(mktemp -d)
trap 'rm -rf -- "$lab"' EXIT
chmod 700 "$lab"
mkdir "$lab/data"
touch "$lab/isolated-test.marker"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME="$lab" XDG_DATA_HOME="$lab/data" PT_ISOLATED_TRASH_HOME="$lab" GIO_USE_VFS=local
cargo test --locked -p linux-powertoys cleanup::tests::desktop_trash_fixture_if_isolated_home_requested -- --exact
