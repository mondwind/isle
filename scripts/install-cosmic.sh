#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 zickrian
# Builds Isle for the COSMIC desktop (or takes a package's ready-built programs from bin/), installs it for the user,
# no root, and sets it up: isle-cosmic --setup. scripts/uninstall-cosmic.sh takes all of it away again.
# Usage: scripts/install-cosmic.sh
# To package it for a whole system: DESTDIR=<folder> scripts/install-cosmic.sh --system puts the same under
# $DESTDIR/usr and turns nothing on.
set -euo pipefail

cd "$(dirname "$0")/.."
BINDIR="$HOME/.local/bin"
DBUS="${XDG_DATA_HOME:-$HOME/.local/share}/dbus-1/services"
UNITS="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
DOCS="${XDG_DATA_HOME:-$HOME/.local/share}/doc/isle"
SHARE="${XDG_DATA_HOME:-$HOME/.local/share}"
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
        SHARE="$DESTDIR/usr/share"
        ;;
    *) echo "Usage: $0 [--system]" >&2; exit 2 ;;
esac

if [ "$SYSTEM" = 0 ] && [ "$(id -u)" -eq 0 ]; then
    echo "Run this as yourself, without sudo: Isle installs to your own home folder." >&2
    exit 1
fi

PROGRAMS=(isled isle-cosmic)
if [ -f bin/isle-cosmic ]; then
    BUILT=bin
    [ ! -f bin/isle-whisper ] || PROGRAMS+=(isle-whisper)
else
    step "Building (needs Rust 1.89 or newer, and libxkbcommon's development files)"
    cargo build --release --locked -p isle-daemon -p isle-cosmic
    BUILT="${CARGO_TARGET_DIR:-target}/release"
    # The assistant's speech recognition: whisper.cpp, built with cmake; Vulkan for the GPU. Typing works without it.
    if command -v cmake >/dev/null && command -v c++ >/dev/null; then
        step "Building isle-whisper"
        FEATURES=()
        if ! command -v glslc >/dev/null || ! pkg-config --exists vulkan; then
            echo "Vulkan headers or glslc not found: speech recognition will use the processor only."
            FEATURES=(--no-default-features)
        fi
        if cargo build --release --locked -p isle-whisper "${FEATURES[@]}"; then
            PROGRAMS+=(isle-whisper)
        else
            echo "isle-whisper did not build (it needs libclang too): the assistant understands typing only."
        fi
    else
        echo "cmake or a C++ compiler not found: skipping isle-whisper, so the assistant understands typing only."
    fi
fi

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
for program in "${PROGRAMS[@]}"; do
    to="$BINDIR/$program"
    [ "$SYSTEM" = 0 ] || to="$DESTDIR/usr/bin/$program"
    install -Dm755 "$BUILT/$program" "$to.new"
    mv -f "$to.new" "$to"
done
service io.github.zickrian.isle.Daemon.service "$DBUS"
service isled.service "$UNITS"
service isle-cosmic.service "$UNITS"
service io.github.zickrian.isle.Settings.desktop "$SHARE/applications"
ICON=data/isle.svg
[ -f "$ICON" ] || ICON=packaging/windows/isle.svg
install -Dm644 "$ICON" "$SHARE/icons/hicolor/scalable/apps/io.github.zickrian.isle.svg"
install -Dm644 -t "$DOCS" README.md CHANGELOG.md
# The assistant: isle-setup-voice downloads the speech model once, isle-charge-limit spares the battery when asked to.
TOOLS="$BINDIR"
[ "$SYSTEM" = 0 ] || TOOLS="$DESTDIR/usr/bin"
install -Dm755 scripts/setup-voice.sh "$TOOLS/isle-setup-voice"
install -Dm755 scripts/isle-charge-limit "$TOOLS/isle-charge-limit"
[ "$SYSTEM" = 0 ] || exit 0

install -Dm755 scripts/uninstall-cosmic.sh "$BINDIR/isle-cosmic-uninstall"

step "Setting it up"
# Running already: the new one takes over.
if systemctl --user daemon-reload 2>/dev/null; then
    systemctl --user try-restart isled.service || true
fi
"$BINDIR/isle-cosmic" --setup
echo "To remove Isle altogether: $BINDIR/isle-cosmic-uninstall"
