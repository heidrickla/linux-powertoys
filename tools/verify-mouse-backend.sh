#!/bin/bash
# Optional isolated integration test. Never use a user's actual display/network.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
if [[ ${1:-} != --inside ]]; then
  backend=$(realpath -e -- "${1:-/usr/bin/deskflow-core}")
  mode=${2:-TERM}
  compiler=$(command -v rustc)
  if command -v rustup >/dev/null; then compiler=$(rustup which rustc); fi
  compiler=$(realpath -e -- "$compiler")
  [[ $mode = TERM || $mode = KILL ]]
  temp=$(mktemp -d /tmp/pt-mouse-fixture.XXXXXX)
  trap 'rm -rf -- "$temp"' EXIT
  mkdir -p "$temp/home"
  env -i PATH="$PATH" LANG=C.UTF-8 HOME="$temp/home" LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}" \
    QT_PLUGIN_PATH="${QT_PLUGIN_PATH:-}" timeout -k 3 60 unshare -Urn -- dbus-run-session -- \
    bash "$0" --inside "$backend" "$temp" "$mode" "$compiler"
  exit
fi
backend=$2
lab=$3
mode=$4
compiler=$5
# Refuse to touch a namespace with any pre-existing non-loopback interface.
[[ $(ip -o link show | wc -l) -eq 1 ]]
ip -o link show lo >/dev/null
[[ $(ip -4 addr show dev lo | grep -c 'inet ' || true) -le 1 ]]
ip link set lo up
ip address add 10.254.254.10/32 dev lo
ip address add 10.254.254.11/32 dev lo
umask 077
export QT_QPA_PLATFORM=xcb XDG_SESSION_TYPE=x11
unset WAYLAND_DISPLAY XAUTHORITY
pids=()
cleanup() {
  local status=$?
  if [[ $status != 0 ]]; then
    for f in "$lab"/{a,b}/*.log; do [[ -f $f ]] && tail -20 "$f" >&2 || true; done
  fi
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
  wait 2>/dev/null || true
}
trap cleanup EXIT
for peer in a b; do
  mkdir -p "$lab/$peer"/{home,config,cache,data,state,runtime,tls}
  chmod 700 "$lab/$peer/runtime"
  openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=fixture-$peer" -keyout "$lab/$peer/key.pem" -out "$lab/$peer/cert.pem" 2>/dev/null
  cat "$lab/$peer/cert.pem" "$lab/$peer/key.pem" >"$lab/$peer/tls/deskflow.pem"
  Xvfb -nolisten tcp -screen 0 800x600x24 -displayfd 3 3>"$lab/$peer/display" >"$lab/$peer/xvfb.log" 2>&1 & pids+=("$!")
done
for _ in {1..40}; do [[ -s $lab/a/display && -s $lab/b/display ]] && break; sleep .1; done
A=:$(cat "$lab/a/display"); B=:$(cat "$lab/b/display")
[[ $A =~ ^:[0-9]+$ && $B =~ ^:[0-9]+$ && $A != "$B" ]]
fingerprint() { openssl x509 -in "$lab/$1/cert.pem" -noout -fingerprint -sha256 | cut -d= -f2 | tr -d ':' | tr '[:upper:]' '[:lower:]'; }
"$compiler" --edition 2024 "$root/tests/fixtures/mouse-pair-config.rs" -o "$lab/generate"
"$lab/generate" "$lab" "$(fingerprint a)" "$(fingerprint b)"
# Check unauthenticated peers first. Only the fixture's exact trust record is moved.
mv "$lab/a/tls/trusted-clients" "$lab/expected-client"
run_peer() {
  local peer=$1 display=$2 role=$3
  exec env HOME="$lab/$peer/home" XDG_CONFIG_HOME="$lab/$peer/config" XDG_CACHE_HOME="$lab/$peer/cache" XDG_DATA_HOME="$lab/$peer/data" XDG_STATE_HOME="$lab/$peer/state" XDG_RUNTIME_DIR="$lab/$peer/runtime" DISPLAY="$display" "$backend" "$role" --new-instance --settings "$lab/$peer/settings.conf"
}
run_peer a "$A" server >"$lab/a/server.log" 2>&1 & server=$!; pids+=("$server")
sleep 1
run_peer b "$B" client >"$lab/b/rejected.log" 2>&1 & rejected=$!; pids+=("$rejected")
sleep 4
grep -qi 'fingerprint does not match trusted fingerprint' "$lab/a/server.log"
if grep -q 'client .* has connected' "$lab/a/server.log"; then
  echo 'Unauthenticated peer was accepted' >&2; exit 1
fi
kill "$rejected" 2>/dev/null || true; wait "$rejected" 2>/dev/null || true
mv "$lab/expected-client" "$lab/a/tls/trusted-clients"
printf 'fixture-a-local' | DISPLAY="$A" xclip -selection clipboard
printf 'fixture-b-local' | DISPLAY="$B" xclip -selection clipboard
run_peer b "$B" client >"$lab/b/client.log" 2>&1 & pids+=("$!")
sleep 5
grep -q 'client "fixture-b" has connected' "$lab/a/server.log"
grep -q 'connected to server' "$lab/b/client.log"
for f in "$lab/a/server.log" "$lab/b/client.log"; do
  grep -q 'fingerprint matches trusted fingerprint' "$f"
  grep -q 'network encryption protocol: TLSv1.3' "$f"
done
echo 'Generated configuration: unknown peer rejected, bilateral TLS1.3 passed'
a_clip=$(timeout 2 env DISPLAY="$A" xclip -selection clipboard -o 2>/dev/null || true)
b_clip=$(timeout 2 env DISPLAY="$B" xclip -selection clipboard -o 2>/dev/null || true)
[[ $a_clip != 'fixture-b-local' && $b_clip != 'fixture-a-local' ]]
printf 'Clipboard transfer disabled (fixture receiver retains clipboard: %s)\n' "$([[ $b_clip = fixture-b-local ]] && echo yes || echo no)"
DISPLAY="$B" stdbuf -oL xev -name 'Fixture receiver' -event keyboard >"$lab/b/events.log" 2>&1 & pids+=("$!")
sleep .4
receiver=$(DISPLAY="$B" xdotool search --onlyvisible --name 'Fixture receiver' | head -1)
DISPLAY="$B" xdotool windowfocus "$receiver"
DISPLAY="$A" xdotool mousemove 400 300
cross() {
  DISPLAY="$A" xdotool mousemove 799 300
  sleep .25
  DISPLAY="$A" xdotool mousemove_relative -- 12 0
  sleep .5
}
cross
DISPLAY="$A" xdotool key F8
sleep .5
grep -q 'switch from "fixture-a" to "fixture-b"' "$lab/a/server.log"
grep -q 'keysym 0xffc5, F8' "$lab/b/events.log"
DISPLAY="$A" xdotool key ctrl+alt+Escape
sleep .5
grep -q 'switch from "fixture-b" to "fixture-a"' "$lab/a/server.log"
cross
DISPLAY="$A" xdotool keydown Shift_L
sleep .25
kill "-$mode" "$server"
sleep 2
grep -A4 'KeyPress event' "$lab/b/events.log" | grep 'Shift_L'
grep -A4 'KeyRelease event' "$lab/b/events.log" | grep 'Shift_L'
echo "Edge crossing, synthetic keyboard, local return, $mode disconnect released held Shift"
