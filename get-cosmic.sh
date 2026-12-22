#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 zickrian
# Installs the latest ready-built Isle for the COSMIC desktop into the user's home folder, usually piped from curl.
# ISLE_PACKAGE=<tarball> installs a downloaded one, ISLE_REPO=<owner>/<name> takes another repository's releases.
set -euo pipefail

REPO="${ISLE_REPO:-mondwind/isle}"
NAME="isle-cosmic-$(uname -m)-linux"
# GitHub now and then times out or is busy for a moment: curl asks again a few times.
CURL=(curl -fsSL --retry 4 --retry-delay 3 --retry-max-time 120)

say() { printf '\033[1m==> %s\033[0m\n' "$*"; }
fail() { printf 'Isle: %s\n' "$*" >&2; exit 1; }

# The newest package's address: the latest release's, or, while there are only pre-releases, the newest of those.
find_package() {
    local url="https://github.com/$REPO/releases/latest/download/$NAME.tar.gz"
    if ! "${CURL[@]}" -I "$url" -o /dev/null 2>/dev/null; then
        url="$("${CURL[@]}" "https://api.github.com/repos/$REPO/releases?per_page=30" |
            grep -oE "\"browser_download_url\": *\"[^\"]*/$NAME\.tar\.gz\"" | head -n1 | cut -d'"' -f4)" || return 1
    fi
    printf '%s\n' "$url"
}

main() {
    [ "$(id -u)" -ne 0 ] || fail "run this as yourself, without sudo; Isle installs to your own home folder."
    command -v cosmic-comp >/dev/null || fail "COSMIC was not found; for GNOME, see github.com/$REPO."
    local tool url file
    for tool in curl tar gzip sha256sum; do
        command -v "$tool" >/dev/null || fail "please install $tool first."
    done
    WORK="$(mktemp -d)"
    trap 'rm -rf "$WORK"' EXIT

    if [ -n "${ISLE_PACKAGE:-}" ]; then
        cp "$ISLE_PACKAGE" "$WORK/$NAME.tar.gz"
    else
        say "Downloading Isle"
        url="$(find_package)" || fail "no ready-built Isle for $(uname -m) was found at github.com/$REPO; nothing was changed."
        for file in "" .sha256; do
            "${CURL[@]}" "$url$file" -o "$WORK/$NAME.tar.gz$file" ||
                fail "no ready-built Isle for $(uname -m) could be downloaded from github.com/$REPO; nothing was changed."
        done
        (cd "$WORK" && sha256sum --quiet -c "$NAME.tar.gz.sha256") ||
            fail "the download is damaged (checksum mismatch); please try again."
    fi
    tar -C "$WORK" -xzf "$WORK/$NAME.tar.gz"
    [ -f "$WORK/$NAME/scripts/install-cosmic.sh" ] || fail "the package has an unexpected layout."
    # Through bash: a /tmp mounted noexec runs no file in it directly.
    bash "$WORK/$NAME/scripts/install-cosmic.sh"
}

# All read before anything runs: a download cut short never runs half a script.
main "$@"
