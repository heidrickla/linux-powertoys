#!/bin/sh
set -eu
# Nautilus expands percent codes in script arguments. The URI list preserves
# literal percent signs and escapes newlines in filenames.
if [ -n "${NAUTILUS_SCRIPT_SELECTED_URIS:-}" ]; then
    set --
    while IFS= read -r uri; do
        [ -n "$uri" ] || continue
        set -- "$@" "$uri"
    done <<URIS
$NAUTILUS_SCRIPT_SELECTED_URIS
URIS
else
    for file do
        shift
        case $file in
            /*) set -- "$@" "$file" ;;
            *) set -- "$@" "$PWD/$file" ;;
        esac
    done
fi
exec "$HOME/.local/bin/linux-powertoys" @TOOL@ "$@"
