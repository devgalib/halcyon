#!/usr/bin/env bash
# Private headless desktop for UI tests. Nothing appears on, or is typed into, the real screen.
# usage: desktop.sh   (runs until stopped; X display :77)
source "$(dirname "$0")/../env.sh"
export QT_LOGGING_RULES='*=false'
exec dbus-run-session -- kwin_wayland --virtual --width 1600 --height 1000 --no-lockscreen --no-global-shortcuts \
    --socket halcyon-test "$(dirname "$(realpath "$0")")/xserver.sh"
