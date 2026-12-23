#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 zickrian
# Packs dist/isle-cosmic-<arch>-linux.tar.gz (+ .sha256): Isle for COSMIC ready built, as get-cosmic.sh installs it.
# Needs libxkbcommon's development files, and cmake g++ libclang-dev libvulkan-dev glslc for isle-whisper. The name has no version, so the latest release's has one address.
set -euo pipefail

cd "$(dirname "$0")/.."
NAME="isle-cosmic-$(uname -m)-linux"
OUT="dist/$NAME"
BUILT="${CARGO_TARGET_DIR:-target}/release"

cargo build --release --locked -p isle-daemon -p isle-cosmic -p isle-whisper

rm -rf "$OUT" "$OUT.tar.gz" "$OUT.tar.gz.sha256"
install -Dm755 -t "$OUT/bin" "$BUILT/isled" "$BUILT/isle-cosmic" "$BUILT/isle-whisper"
install -Dm755 -t "$OUT/scripts" scripts/install-cosmic.sh scripts/uninstall-cosmic.sh scripts/setup-voice.sh \
    scripts/isle-charge-limit
install -Dm644 -t "$OUT/data" data/io.github.zickrian.isle.Daemon.service data/isled.service data/isle-cosmic.service \
    data/io.github.zickrian.isle.Settings.desktop
install -Dm644 packaging/windows/isle.svg "$OUT/data/isle.svg"
install -Dm644 -t "$OUT" README.md CHANGELOG.md LICENSE data/fonts/Inter-LICENSE.txt

tar -C dist --owner=0 --group=0 -cf - "$NAME" | gzip -9n > "$OUT.tar.gz"
(cd dist && sha256sum "$NAME.tar.gz" > "$NAME.tar.gz.sha256")
rm -rf "$OUT"
echo "$OUT.tar.gz"
