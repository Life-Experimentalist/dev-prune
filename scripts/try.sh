#!/bin/sh
# Copyright 2026 VKrishna04
# SPDX-License-Identifier: Apache-2.0

# Try dev-prune without installing it. Dry run only: nothing is deleted.
#
#   curl -fsSL https://devprune.vkrishna04.me/try.sh | sh
#
# Downloads the latest release into a temporary folder, checks its SHA-256, lists what a
# prune would reclaim, and removes the folder again. The registry goes into that folder
# too, and setup is switched off: no PATH change, scheduled job or Git hook.
# To scan one folder instead of guessing: DEV_PRUNE_TRY_PATH=~/code

# One function, called on the last line, so a truncated download runs nothing.
main() {
    set -eu
    repo="Life-Experimentalist/dev-prune"

    case "$(uname -s)" in
        Darwin) os=darwin ext=tar.gz bin=dev-prune ;;
        Linux) os=linux ext=tar.gz bin=dev-prune ;;
        MINGW* | MSYS* | CYGWIN*) os=windows ext=zip bin=dev-prune.exe ;;
        *) echo "No release for this system. Build from source: cargo install dev-prune" >&2; exit 1 ;;
    esac
    case "$(uname -m)" in
        x86_64 | amd64) arch=x64 ;;
        aarch64 | arm64) arch=arm64 ;;
        i386 | i686) arch=x86 ;;
        *) echo "No release for this CPU. Build from source: cargo install dev-prune" >&2; exit 1 ;;
    esac

    url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest")
    version=${url##*/v}
    asset="dev-prune-v$version-$os-$arch.$ext"

    dir=$(mktemp -d)
    trap 'rm -rf "$dir"' EXIT INT TERM
    echo "-> Downloading $asset to a temporary folder"
    curl -fsSL "https://github.com/$repo/releases/download/v$version/$asset" -o "$dir/$asset"
    curl -fsSL "https://github.com/$repo/releases/download/v$version/$asset.sha256" -o "$dir/$asset.sha256"
    expected=$(tr -d '\r' <"$dir/$asset.sha256" | cut -d' ' -f1)
    if command -v sha256sum >/dev/null 2>&1; then
        actual=$(sha256sum "$dir/$asset" | cut -d' ' -f1)
    else
        actual=$(shasum -a 256 "$dir/$asset" | cut -d' ' -f1)
    fi
    [ "$expected" = "$actual" ] || { echo "Checksum mismatch. Nothing was run." >&2; exit 1; }
    if [ "$ext" = zip ]; then
        unzip -q "$dir/$asset" -d "$dir"
    else
        tar -xzf "$dir/$asset" -C "$dir"
    fi

    export DEV_PRUNE_CONFIG_DIR="$dir/config" DEV_PRUNE_NO_AUTO_SETUP=1 DEV_PRUNE_OFFLINE=1 DEV_PRUNE_NO_TUI=1
    # stdin is this script itself under `curl | sh`, so the binary must not read it.
    if [ -n "${DEV_PRUNE_TRY_PATH:-}" ]; then
        "$dir/$bin" init "$DEV_PRUNE_TRY_PATH" </dev/null
    else
        "$dir/$bin" init --auto </dev/null
    fi
    "$dir/$bin" status </dev/null
    # In the temporary config only: list recent repositories too, so the trial has something to show.
    for key in idle_days build_idle_days; do "$dir/$bin" config set "$key" 0 >/dev/null </dev/null; done
    echo "The list below includes repositories you used recently. A real run waits until they are idle."
    "$dir/$bin" run --dry-run </dev/null

    echo
    echo "That was a dry run. Nothing was deleted and nothing was installed."
    echo "Keep it:  curl -fsSL https://devprune.vkrishna04.me/install.sh | sh"
}

main
