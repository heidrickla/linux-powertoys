#!/bin/bash
# Isolated portal permissions regression. Does not grant or inject real input.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
if [[ ${1:-} != --inside ]]; then
  [[ $# = 1 ]] || { echo 'Usage: verify-wayland-backend.sh TRUSTED_BINARY' >&2; exit 2; }
  backend=$(realpath -e -- "$1")
  compiler=$(command -v rustc)
  if command -v rustup >/dev/null; then compiler=$(rustup which rustc); fi
  compiler=$(realpath -e -- "$compiler")
  temp=$(mktemp -d /tmp/pt-wayland-fixture.XXXXXX)
  trap 'rm -rf -- "$temp"' EXIT
  mkdir "$temp/home"
  env -i PATH="$PATH" LANG=C.UTF-8 HOME="$temp/home" LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}" \
    QT_PLUGIN_PATH="${QT_PLUGIN_PATH:-}" timeout -k 3 35 unshare -Urn -- dbus-run-session -- \
    bash "$0" --inside "$backend" "$temp" "$compiler"
  exit
fi
backend=$2
lab=$3
compiler=$4
[[ $(ip -o link show | wc -l) -eq 1 ]]
ip -o link show lo >/dev/null
ip link set lo up
ip address add 10.254.254.10/32 dev lo
ip address add 10.254.254.11/32 dev lo
umask 077
export QT_QPA_PLATFORM=offscreen XDG_SESSION_TYPE=wayland
unset DISPLAY WAYLAND_DISPLAY XAUTHORITY
version=$(timeout 5 "$backend" --version)
[[ ${version%%$'\n'*} = 'deskflow-core v1.27.0, protocol v1.8; PT_SESSION_ONLY=2' ]]
symbols=$(nm -D "$backend")
if grep -E 'xdp_.*(clipboard|restore_token|global_shortcut)' <<<"$symbols"; then
  echo 'Unexpected persistent/clipboard/global-shortcut symbol' >&2
  exit 1
fi
pid=
cleanup() {
  local status=$?
  if [[ $status != 0 ]]; then
    for f in "$lab"/*.log "$lab"/{a,b}/*.log; do [[ -f $f ]] && tail -35 "$f" >&2 || true; done
  fi
  [[ -z $pid ]] || kill "$pid" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap cleanup EXIT
python3 "$root/contrib/deskflow-session-only/mock-portal.py" >"$lab/portal.log" 2>&1 & pid=$!
for _ in {1..40}; do grep -q READY "$lab/portal.log" && break; sleep .1; done
grep -q READY "$lab/portal.log"
for peer in a b; do
  mkdir -p "$lab/$peer"/{home,config,cache,data,state,runtime,tls}
  chmod 700 "$lab/$peer/runtime"
  openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=fixture-$peer" -keyout "$lab/$peer/key.pem" -out "$lab/$peer/cert.pem" 2>/dev/null
  cat "$lab/$peer/cert.pem" "$lab/$peer/key.pem" >"$lab/$peer/tls/deskflow.pem"
done
fingerprint() { openssl x509 -in "$lab/$1/cert.pem" -noout -fingerprint -sha256 | cut -d= -f2 | tr -d ':' | tr '[:upper:]' '[:lower:]'; }
"$compiler" --edition 2024 "$root/tests/fixtures/mouse-pair-config.rs" -o "$lab/generate"
"$lab/generate" "$lab" "$(fingerprint a)" "$(fingerprint b)"
for peer in a b; do
  role=server; [[ $peer = b ]] && role=client
  timeout 8 env HOME="$lab/$peer/home" XDG_CONFIG_HOME="$lab/$peer/config" XDG_CACHE_HOME="$lab/$peer/cache" XDG_DATA_HOME="$lab/$peer/data" XDG_STATE_HOME="$lab/$peer/state" XDG_RUNTIME_DIR="$lab/$peer/runtime" \
    "$backend" "$role" --new-instance --settings "$lab/$peer/settings.conf" >"$lab/$peer/output.log" 2>&1
done
cat "$lab/portal.log"
if grep -q FORBIDDEN "$lab/portal.log"; then exit 1; fi
[[ $(grep -c '^InputCapture CreateSession' "$lab/portal.log") = 1 ]]
[[ $(grep -c '^RemoteDesktop CreateSession' "$lab/portal.log") = 1 ]]
[[ $(grep -c '^RemoteDesktop SelectDevices' "$lab/portal.log") = 1 ]]
[[ $(grep -c '^RemoteDesktop Start' "$lab/portal.log") = 1 ]]
grep -q "'capabilities': 3" "$lab/portal.log"
grep -q "'types': 3, 'persist_mode': 0" "$lab/portal.log"
grep -q 'CreateSession canceled' "$lab/a/output.log"
grep -Eq 'Remote desktop canceled|portal remote desktop session was closed, exiting' "$lab/b/output.log"
echo 'Portal fixture: session-only scope, no clipboard or restoration, denial ended both roles.'
