#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 zickrian
# Builds Isle for the COSMIC desktop and installs it for the user, no root: isled, the island and their service files.
# Usage: scripts/install-cosmic.sh [--uninstall]
# To package it for a whole system: DESTDIR=<folder> scripts/install-cosmic.sh --system puts the same under
# $DESTDIR/usr and turns nothing on.
set -euo pipefail

cd "$(dirname "$0")/.."
BINDIR="$HOME/.local/bin"
DBUS="${XDG_DATA_HOME:-$HOME/.local/share}/dbus-1/services"
UNITS="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
DOCS="${XDG_DATA_HOME:-$HOME/.local/share}/doc/isle"
SYSTEM=0

step() { printf '\033[1m==> %s\033[0m\n' "$*"; }

case "${1:-}" in
    "") ;;
    --system)
        [ -n "${DESTDIR:-}" ] || { echo "--system needs DESTDIR, the folder to put usr/ in." >&2; exit 2; }
        SYSTEM=1
        DBUS="$DESTDIR/usr/share/dbus-1/services"
        UNITS="$DESTDIR/usr/lib/systemd/user"
        DOCS="$DESTDIR/usr/share/doc/isle"
        ;;
    --uninstall)
        systemctl --user disable --now isle-cosmic.service 2>/dev/null || true
        rm -f "$BINDIR/isle-cosmic" "$UNITS/isle-cosmic.service"
        # isled is the GNOME extension's too: it goes only where that isn't installed.
        if [ ! -d "${XDG_DATA_HOME:-$HOME/.local/share}/gnome-shell/extensions/isle@zickrian.github.io" ]; then
            systemctl --user disable --now isled.service 2>/dev/null || true
            rm -f "$BINDIR/isled" "$UNITS/isled.service" "$DBUS/io.github.zickrian.isle.Daemon.service"
        fi
        systemctl --user daemon-reload 2>/dev/null || true
        echo "Isle is gone from COSMIC. Your reminders and events are still in ~/.local/share/isle."
        exit 0
        ;;
    *) echo "Usage: $0 [--uninstall | --system]" >&2; exit 2 ;;
esac

if [ "$SYSTEM" = 0 ] && [ "$(id -u)" -eq 0 ]; then
    echo "Run this as yourself, without sudo: Isle installs to your own home folder." >&2
    exit 1
fi

step "Building (needs Rust 1.89 or newer, and libxkbcommon's development files)"
cargo build --release --locked -p isle-daemon -p isle-cosmic
BUILT="${CARGO_TARGET_DIR:-target}/release"

step "Installing"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
# A service file from data/, pointing at where the programs run from and at the README's place.
service() {
    if [ "$SYSTEM" = 1 ]; then
        sed -e 's|@BINDIR@|/usr/bin|' -e 's|file://%h/.local/share/doc/isle|file:///usr/share/doc/isle|' "data/$1"
    else
        sed "s|@BINDIR@|$BINDIR|" "data/$1"
    fi > "$WORK/$1"
    install -Dm644 "$WORK/$1" "$2/$1"
}
# In place whole or not at all: copied beside it, then renamed over it, so one that runs is no obstacle.
for program in isled isle-cosmic; do
    to="$BINDIR/$program"
    [ "$SYSTEM" = 0 ] || to="$DESTDIR/usr/bin/$program"
    install -Dm755 "$BUILT/$program" "$to.new"
    mv -f "$to.new" "$to"
done
service io.github.zickrian.isle.Daemon.service "$DBUS"
service isled.service "$UNITS"
service isle-cosmic.service "$UNITS"
install -Dm644 -t "$DOCS" README.md CHANGELOG.md
[ "$SYSTEM" = 0 ] || exit 0

if systemctl --user daemon-reload 2>/dev/null; then
    systemctl --user enable isled.service isle-cosmic.service
    # Running already: the new ones take over.
    systemctl --user try-restart isled.service
    if systemctl --user --quiet is-active cosmic-session.target; then
        systemctl --user restart isle-cosmic.service
        echo "Isle is at the top of your screen."
    else
        echo "Isle comes with your next COSMIC session."
    fi
else
    echo "Isle is installed; it starts with your next COSMIC session once 'systemctl --user enable isled isle-cosmic' has run."
fi
echo "COSMIC's own clock sits where the island hangs: take it out in Settings → Desktop → Panel → Configure panel applets."
echo "To have the island show notifications instead of COSMIC, run: isle-cosmic --notifications isle"
echo "For a shortcut, add one in Settings → Input Devices → Keyboard → Custom that runs: isle-cosmic --open"
