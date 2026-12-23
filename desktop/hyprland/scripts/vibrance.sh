#!/bin/bash

# Full redraw prevents shader flicker.

set_damage() {
    hyprctl eval "hl.config({ debug = { damage_tracking = $1 } })" > /dev/null
}

fail() {
    notify-send "Vibrance" "hyprshade could not turn it $1."
    exit 1
}

case "$1" in
    on)
        hyprshade on vibrance || fail on
        set_damage 0
        ;;
    off)
        # Repaint before restoring damage tracking.
        set_damage 0
        hyprshade off || fail off
        sleep 0.25
        set_damage 2
        ;;
    *)
        echo "usage: ${0##*/} on|off" >&2
        exit 1
        ;;
esac
