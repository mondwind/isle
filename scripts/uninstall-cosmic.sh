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
    # The AI alerts' hooks in Claude Code's and Codex's own settings would run an isled that is gone.
    [ ! -x "$BINDIR/isled" ] || "$BINDIR/isled" --unhook-all 2>/dev/null || true
    # The battery charge limit, set with isle-charge-limit, would outlive Isle.
    if [ -e /etc/systemd/system/isle-charge-limit.service ]; then
        echo "Lifting the battery charge limit Isle set (sudo asks for your password)."
        sudo systemctl disable --now isle-charge-limit.service 2>/dev/null || true
        sudo rm -f /etc/systemd/system/isle-charge-limit.service || true
        sudo systemctl daemon-reload 2>/dev/null || true
        for file in /sys/class/power_supply/BAT*/charge_control_end_threshold; do
            [ ! -e "$file" ] || echo 100 | sudo tee "$file" >/dev/null || true
        done
    fi
    # The assistant's speech models, its AIs' own homes, and Isle's caches.
    rm -rf "$DATA/isle/models" "$DATA/isle/assistant" "$DATA/isle/codex" "$DATA/isle/agy" "$DATA/isle/grok" \
        "$DATA/isle/opencode" "$DATA/isle/claude-sign-in.json" "${XDG_CACHE_HOME:-$HOME/.cache}/isle" \
        "${XDG_RUNTIME_DIR:-/nonexistent}/isle-covers"
    rm -f "$BINDIR/isle-whisper" "$BINDIR/isle-setup-voice" "$BINDIR/isle-charge-limit"
    rm -f "$BINDIR/isled" "$UNITS/isled.service" "$DATA/dbus-1/services/io.github.zickrian.isle.Daemon.service"
    rm -rf "$DATA/doc/isle"
fi
systemctl --user daemon-reload 2>/dev/null || true
rmdir "${XDG_STATE_HOME:-$HOME/.local/state}/isle" 2>/dev/null || true
rm -f "$BINDIR/isle-cosmic-uninstall"
echo "Isle is gone from COSMIC. Your reminders and events are still in $DATA/isle."
