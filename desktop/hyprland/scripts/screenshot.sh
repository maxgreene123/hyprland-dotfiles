#!/bin/bash

SAVEDIR="$HOME/Screenshots"

fail() {
    notify-send "Screenshot failed" "$1"
    exit 1
}

GEOMETRY=$(slurp)
case $? in
    0) ;;
    # Cancel without capturing or notifying.
    1) exit 0 ;;
    127) fail "slurp is not installed." ;;
    # Above 128: a signal ended it.
    *) fail "slurp crashed." ;;
esac
[ -n "$GEOMETRY" ] || exit 0

mkdir -p -- "$SAVEDIR" || fail "Could not create $SAVEDIR."
FILENAME="$SAVEDIR/$(date +'%Y-%m-%d-%H%M%S_screenshot.png')"
grim -g "$GEOMETRY" "$FILENAME" || fail "grim could not capture the screen or save $FILENAME."
# Writes the file when it closes, saved or not. Without swappy the plain capture stays.
swappy -f "$FILENAME" -o "$FILENAME"

if wl-copy < "$FILENAME"; then
    COPIED="and copied to the clipboard."
else
    COPIED="but not copied: wl-copy failed."
fi
notify-send "Screenshot" "Saved as $FILENAME $COPIED" -i "$FILENAME"
