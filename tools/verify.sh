#!/bin/bash
# Drive a real GTK process, entirely outside the user's display, home and session bus.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
bin=$(realpath -e -- "${1:-$repo/target/debug/linux-powertoys}")
test -x "$bin"
mode=${2:-desktop}
case $mode in
  desktop|--app-only|--gnome) ;;
  *) echo "Usage: $0 [binary] [--app-only|--gnome]" >&2; exit 2 ;;
esac
lab=$(mktemp -d)
trap 'rm -rf -- "$lab"' EXIT
mkdir -p "$lab/home space" "$lab/data/applications" "$lab/config" "$lab/runtime"
chmod 700 "$lab/runtime"
env -i PATH="$PATH" HOME="$lab/home space" LANG=C.UTF-8 GIO_USE_VFS=local \
  XDG_RUNTIME_DIR="$lab/runtime" XDG_DATA_HOME="$lab/data" XDG_CONFIG_HOME="$lab/config" \
  GSETTINGS_BACKEND=keyfile GTK_A11Y=none GDK_BACKEND=x11 GSK_RENDERER=cairo \
  LIBGL_ALWAYS_SOFTWARE=1 LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}" \
  timeout -k 2 60 dbus-run-session -- bash -seu -o pipefail -- "$bin" "$mode" 2>"$lab/check.log" <<'CHECKS' || { tail -16 "$lab/check.log" >&2; exit 1; }
bin=$1
"$bin" --version
cd "$HOME"
if [[ $2 != --app-only ]]; then
  media=org.gnome.settings-daemon.plugins.media-keys
  base=/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings
  mine=$base/linux-powertoys/
  other=$base/fixture/
  key=$media.custom-keybinding:$mine
  foreign=$media.custom-keybinding:$other
  exe=$HOME/.local/bin/linux-powertoys
  entry=$XDG_DATA_HOME/applications/com.heidrickla.LinuxPowerToys.desktop
  ext=$XDG_DATA_HOME/gnome-shell/extensions/linux-powertoys@heidrickla
  scripts=$XDG_DATA_HOME/nautilus/scripts
  shelf="$scripts/PowerToys - File shelf"
  workshop="$scripts/PowerToys - File workshop"
  mkdir -p "$scripts"
  echo fixture > "$scripts/My other script"
  mkdir -p "$XDG_CONFIG_HOME/linux-powertoys"
  prefs=$XDG_CONFIG_HOME/linux-powertoys/desk.json
  echo fixture > "$prefs"
  gsettings set org.gnome.shell enabled-extensions "['unrelated@local']"
  gsettings set "$media" custom-keybindings "['$other']"
  gsettings set "$foreign" binding "'<Alt><Primary>space'"
  "$bin" install
  test "$(gsettings get "$key" binding)" = "'<Super><Alt>space'"
  "$exe" uninstall
  test "$(gsettings get "$media" custom-keybindings)" = "['$other']"
  gsettings set "$foreign" binding "'<Shift>F10'"
  portal=org.gnome.settings-daemon.global-shortcuts
  portal_app=$portal.application:/org/gnome/settings-daemon/global-shortcuts/org.example.Other/
  if gsettings list-schemas | grep -Fx "$portal" >/dev/null; then
    gsettings set "$portal" applications "['org.example.Other']"
    gsettings set "$portal_app" shortcuts "[('launch', {'shortcuts': <['<Alt><Primary>space']>})]"
    reserved=$(gsettings get "$portal_app" shortcuts)
    gsettings set "$foreign" binding "'<Alt><Super>Space'"
    "$bin" install
    test "$(gsettings get "$media" custom-keybindings)" = "['$other']"
    test "$(gsettings get "$foreign" binding)" = "'<Alt><Super>Space'"
    "$exe" uninstall
    gsettings set "$foreign" binding "'<Shift>F10'"
    "$bin" install
    test "$(gsettings get "$key" binding)" = "'<Super><Alt>space'"
    test "$(gsettings get "$portal_app" shortcuts)" = "$reserved"
    "$exe" uninstall
    test "$(gsettings get "$portal_app" shortcuts)" = "$reserved"
    gsettings reset "$portal_app" shortcuts
    gsettings reset "$portal" applications
  fi
  "$bin" install
  "$exe" doctor
  test -x "$shelf"
  test -x "$workshop"
  cmp "$bin" "$exe"
  desktop-file-validate "$entry"
  grep -Fq '" run' "$entry"
  test "$(gsettings get "$key" binding)" = "'<Control><Alt>space'"
  gsettings set "$key" binding "'<Shift>F11'"
  "$bin" install
  test "$(gsettings get "$key" binding)" = "'<Shift>F11'"
  test "$(gsettings get "$media" custom-keybindings)" = "['$other', '$mine']"
  test "$(gsettings get org.gnome.shell enabled-extensions)" = "['unrelated@local', 'linux-powertoys@heidrickla']"
  cp "$ext/extension.js" original
  echo '// local edit' >> "$ext/extension.js"
  for action in install uninstall; do
    if "$bin" "$action" >/dev/null 2>&1; then
      echo "The installer ignored a local edit during $action" >&2
      exit 1
    fi
    grep -q 'local edit' "$ext/extension.js"
    cmp "$bin" "$exe"
  done
  cp original "$ext/extension.js"
  "$exe" uninstall
  [[ ! -e $exe && ! -e $entry && ! -e $ext/extension.js ]]
  test "$(gsettings get "$media" custom-keybindings)" = "['$other']"
  test "$(gsettings get "$foreign" binding)" = "'<Shift>F10'"
  test "$(gsettings get org.gnome.shell enabled-extensions)" = "['unrelated@local']"
  test "$(cat "$prefs")" = fixture
  [[ ! -e $shelf && ! -e $workshop ]]
  test "$(cat "$scripts/My other script")" = fixture
  rm -- "$prefs"
  echo 'Install, occupied shortcut, upgrade, edited files, uninstall and user settings passed.'
fi

coproc XV { exec Xvfb -nolisten tcp -screen 0 1600x1050x24 -displayfd 1; }
xp=$XV_PID
teardown() {
  local status=$?
  if [[ $status != 0 ]]; then tail -30 app.log >&2 || true; fi
  if [[ -n ${app:-} ]]; then kill "$app" 2>/dev/null || true; fi
  kill "$xp" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap teardown EXIT
read -r -t 10 number <&"${XV[0]}"
[[ "$number" =~ ^[0-9]+$ ]]
export DISPLAY=:$number
dbus-update-activation-environment DISPLAY
focus_window() {
  local handle
  handle=$(timeout 8 xdotool search --sync --onlyvisible --all --pid "$app" --name "^$1$" | tail -1)
  xdotool windowfocus --sync "$handle"
  sleep .16
}
"$bin" desk >app.log 2>&1 & app=$!
focus_window 'Linux PowerToys'
for page in focus lights display mouse usbip awake text diff image zoom color ocr qr files locksmith cleanup disk calc time keys desk; do
  "$bin" "$page"
done
"$bin" guide
focus_window 'Shortcut Guide'
xdotool key Escape
focus_window 'Linux PowerToys'
xdotool key ctrl+k
focus_window 'PowerToys Run'
xdotool type --delay 20 '2.5 Gbps to MB/s'
xdotool key Return
sleep .20
test "$(timeout 3 xclip -selection clipboard -o)" = '312.5 MB/s'
xdotool key Escape
focus_window 'Linux PowerToys'
printf '%s' 'https://example.com/notes?ref=keep&utm_source=app#part' | xclip -selection clipboard
xdotool key ctrl+k
focus_window 'PowerToys Run'
xdotool type ':clean'
xdotool key Return
sleep .28
test "$(timeout 3 xclip -selection clipboard -o)" = 'https://example.com/notes?ref=keep&utm_source=app#part'
xdotool key ctrl+Return
sleep .12
test "$(timeout 3 xclip -selection clipboard -o)" = 'https://example.com/notes?ref=keep#part'
xdotool key Escape
focus_window 'Linux PowerToys'
test_preview_rejected() {
  local original
  original=$(sha256sum "$1" | cut -d' ' -f1)
  xclip -selection clipboard -in < "$1"
  xdotool key ctrl+k
  focus_window 'PowerToys Run'
  xdotool type ':format json'
  xdotool key Return
  sleep .3
  xdotool key ctrl+Return
  sleep .15
  test "$(timeout 3 xclip -selection clipboard -o | sha256sum | cut -d' ' -f1)" = "$original"
  xdotool key Escape
  focus_window 'Linux PowerToys'
}
printf '{"a":}' > invalid
test_preview_rejected invalid
printf '{"value":"%01048576d"}' 1 > oversized
test_preview_rejected oversized
printf 'hello\n' > 'Price #4 – 50%.txt'
if [[ $2 != --app-only ]]; then
  "$bin" install
  "$workshop" 'Price #4 – 50%.txt'
  "$shelf" 'Price #4 – 50%.txt' "$PWD/Price #4 – 50%.txt"
  # GNOME Files 51 rewrites %. in argv. Its URI selection must win.
  NAUTILUS_SCRIPT_SELECTED_URIS="file://${HOME// /%20}/Price%20%234%20%E2%80%93%2050%25.txt" "$shelf" 'Price #4 – 50txt'
else
  "$bin" shelf 'Price #4 – 50%.txt' 'Price #4 – 50%.txt'
fi
focus_window 'File shelf'
xdotool key ctrl+c
sleep .15
uri=$(timeout 3 xclip -selection clipboard -o -target text/uri-list | tr -d '\r')
test "$uri" = "file://${HOME// /%20}/Price%20%234%20%E2%80%93%2050%25.txt"
test "$(timeout 3 xclip -selection clipboard -o -target x-special/gnome-copied-files)" = "copy
$uri"
xdotool key ctrl+w
focus_window 'Linux PowerToys'
xdotool key ctrl+w
wait "$app"
unset app
if [[ $2 != --app-only ]]; then "$exe" uninstall; fi
if grep -E 'panicked|Gtk-(CRITICAL|WARNING)|GLib(-GObject)?-CRITICAL' app.log; then exit 1; fi
echo 'All GTK pages, single-instance launch, calculator, shelf, clipboard and exit passed.'
CHECKS
if [[ $mode == --gnome ]]; then
  PT_BINARY="$bin" "$repo/tools/check-gnome.sh"
fi
