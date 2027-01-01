#!/bin/bash
# A separate login environment and bus are essential. Never inject input into the current seat.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
bin=
if [[ -n ${PT_BINARY:-} ]]; then
  bin=$(realpath -e -- "$PT_BINARY")
  test -x "$bin"
fi
lab=$(mktemp -d)
trap 'rm -rf -- "$lab"' EXIT
ext="$lab/data/gnome-shell/extensions"
mkdir -p "$ext" "$lab/config/glib-2.0/settings" "$lab/runtime"
chmod 700 "$lab/runtime"
cp -R "$repo/tools/desk-test@local" "$ext/"
login=0
mirror=0
limit=55
left=1440x900
right=1280x800
enabled="['linux-powertoys@heidrickla', 'desk-test@local']"
case "${1:-}" in
  '') cp -R "$repo/extension/linux-powertoys@heidrickla" "$ext/" ;;
  --span|--span-4k|--span-mirror)
    test -n "$bin"
    login=2
    left=2560x1440
    if [[ $1 == --span-4k ]]; then left=3840x2160; fi
    right=$left
    if [[ $1 == --span-mirror ]]; then mirror=1; fi
    enabled="['desk-test@local']"
    ;;
  --login)
    if [[ -z $bin || ! -x /usr/libexec/gsd-media-keys ]]; then
      echo 'The login test needs PT_BINARY and /usr/libexec/gsd-media-keys.' >&2
      exit 2
    fi
    login=1
    limit=115
    enabled="['desk-test@local']"
    ;;
  *) echo "Usage: PT_BINARY=path $0 [--login|--span|--span-4k|--span-mirror]" >&2; exit 2 ;;
esac
cat > "$lab/config/glib-2.0/settings/keyfile" <<SETTINGS
[org/gnome/shell]
enabled-extensions=$enabled
disable-user-extensions=false
welcome-dialog-last-shown-version='999'
[org/gnome/desktop/interface]
enable-animations=false
SETTINGS
code=0
env -i HOME="$lab" PATH=/usr/bin:/bin XDG_DATA_HOME="$lab/data" \
  XDG_CONFIG_HOME="$lab/config" XDG_RUNTIME_DIR="$lab/runtime" LANG=C.UTF-8 \
  GSETTINGS_BACKEND=keyfile LIBGL_ALWAYS_SOFTWARE=1 GSK_RENDERER=cairo \
  GDK_BACKEND=wayland XDG_SESSION_TYPE=wayland GTK_A11Y=none GIO_USE_VFS=local \
  XDG_CURRENT_DESKTOP=GNOME DESKTOP_SESSION=gnome XDG_SESSION_DESKTOP=gnome \
  PT_MIRROR="$mirror" PT_LEFT="$left" PT_RIGHT="$right" PT_LAB="$lab" PT_FIXTURE="$repo/tools/fixture.js" PT_BINARY="$bin" PT_LOGIN="$login" \
  timeout -k 3 "$limit" dbus-run-session -- bash -seu > "$lab/shell.log" 2>&1 <<'SESSION' || code=$?
    if [[ $PT_LOGIN != 0 ]]; then
      # Reserve the first choice in the application shortcut portal. The media
      # keys daemon must activate PowerToys on the fallback after this login.
      global=org.gnome.settings-daemon.global-shortcuts
      other=$global.application:/org/gnome/settings-daemon/global-shortcuts/org.example.Other/
      gsettings set "$global" applications "['org.example.Other']"
      gsettings set "$other" shortcuts "[('launch', {'shortcuts': <['<Control><Alt>space']>})]"
      "$PT_BINARY" install
      export PT_BINARY="$HOME/.local/bin/linux-powertoys"
    fi
    shell=(gnome-shell --headless --wayland --no-x11)
    if [[ $PT_MIRROR == 0 ]]; then
      exec "${shell[@]}" --virtual-monitor "$PT_LEFT" --virtual-monitor "$PT_RIGHT"
    fi
    # Only the private session bus sees these virtual outputs. Give the
    # slower copy first so picking the first cable is an observable error.
    exec "${shell[@]}" --virtual-monitor 2560x1440@120 --virtual-monitor 2560x1440@60 --virtual-monitor 2560x1440@120
SESSION
if [[ -n ${PT_SCREENSHOT_DIR:-} && -n $bin ]]; then
  for png in "$lab"/*.png; do
    if [[ -f $png ]]; then install -m 644 -- "$png" "$PT_SCREENSHOT_DIR/"; fi
  done
fi
if (( code != 0 )) || ! grep -q '"ok":true' "$lab/result.json"; then
  echo "Test shell exited $code" >&2
  grep -ivE 'geolocation|fuse|accessibility bus|systemd1' "$lab/shell.log" | tail -30 || true
  test ! -e "$lab/result.json" || cat "$lab/result.json"
  exit 1
fi
cat "$lab/result.json"
echo
