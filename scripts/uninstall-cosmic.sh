#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 zickrian
# Puts COSMIC's settings back and removes what scripts/install-cosmic.sh installed; reminders and events stay.
# Installed as ~/.local/bin/isle-cosmic-uninstall, so it needs nothing beside it.
set -euo pipefail

BINDIR="$HOME/.local/bin"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
UNITS="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"

[ "$(id -u)" -ne 0 ] || { echo "Run this as yourself, without sudo: Isle is in your own home folder." >&2; exit 1; }

# First, and nothing is removed where it fails: only the program knows what COSMIC's settings were.
[ ! -x "$BINDIR/isle-cosmic" ] || "$BINDIR/isle-cosmic" --undo
rm -f "$BINDIR/isle-cosmic" "$UNITS/isle-cosmic.service" "$DATA/applications/io.github.zickrian.isle.Settings.desktop" \
    "$DATA/icons/hicolor/scalable/apps/io.github.zickrian.isle.svg"
# isled is the GNOME extension's too: it goes only where that isn't installed.
if [ ! -d "$DATA/gnome-shell/extensions/isle@zickrian.github.io" ]; then
    systemctl --user disable --now isled.service 2>/dev/null || true
    rm -f "$BINDIR/isled" "$UNITS/isled.service" "$DATA/dbus-1/services/io.github.zickrian.isle.Daemon.service"
    rm -rf "$DATA/doc/isle"
fi
systemctl --user daemon-reload 2>/dev/null || true
rm -f "$BINDIR/isle-cosmic-uninstall"
echo "Isle is gone from COSMIC. Your reminders and events are still in $DATA/isle."
