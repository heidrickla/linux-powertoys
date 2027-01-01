#!/bin/bash
# Build an optional, independently installed backend from a trusted local source checkout.
# This script never downloads, installs, elevates privileges, or starts the backend.
set -euo pipefail
[[ $# = 2 ]] || { echo 'Usage: build-session-only-deskflow.sh CHECKOUT OUTPUT_DIRECTORY' >&2; exit 2; }
root=$(cd "$(dirname "$0")/.." && pwd)
source=$(realpath -e -- "$1")
output=$(realpath -e -- "$2")
[[ -d $output && -w $output ]]
target="$output/deskflow-core-session-only"
[[ ! -e $target ]] || { echo 'Refusing to overwrite an existing backend.' >&2; exit 1; }
expected=081f6478e654a112168879e67a41ce7d7e4ae3af
[[ $(git -C "$source" rev-parse HEAD) = "$expected" ]] || {
  echo 'Expected the exact upstream Deskflow v1.27.0 source commit.' >&2; exit 1;
}
work=$(mktemp -d /tmp/pt-deskflow-build.XXXXXX)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/source"
git -C "$source" archive "$expected" | tar -x -C "$work/source"
git -C "$work/source" apply --check "$root/contrib/deskflow-session-only/session-only.patch"
git -C "$work/source" apply "$root/contrib/deskflow-session-only/session-only.patch"
cmake -S "$work/source" -B "$work/build" -G Ninja -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_TESTS=OFF -DBUILD_INSTALLER=OFF -DBUILD_X11_SUPPORT=OFF
cmake --build "$work/build" --target deskflow-core -j 3
# No backend execution is needed to copy the build result. Use the isolated verification script next.
install -m 0755 -- "$work/build/bin/deskflow-core" "$target"
echo "Built $target; not installed or started."
