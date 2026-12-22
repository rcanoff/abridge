#!/usr/bin/env bash
# On a release tag, exercise the very same signed archives that will be published.
set -euo pipefail
cd "$(dirname "$0")/../.."
installer=skills/abridge-setup/scripts/install.sh
digest=$(sha256sum "$installer" | cut -d ' ' -f1)
if ! grep -Fq "$digest  install.sh" skills/abridge-setup/SKILL.md; then
    echo 'The installer checksum in the Grok setup instructions is stale.' >&2
    exit 1
fi
archive="abridge-connect-linux-$(uname -m).tar.gz"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export HOME="$work/home"
mkdir -p "$HOME/.abridge-connect" "$work/input"
printf 'existing pairing' > "$HOME/.abridge-connect/grok.key"
tag=${1:-v0.0.0}
path="$HOME/.local/share/abridge-connect/$tag/abridge-connect"

reject() {
    if bash "$installer" "$tag" "$work/input" >"$work/result" 2>"$work/error"; then
        echo "Installed a connector without valid provenance" >&2
        exit 1
    fi
    grep -q 'Cannot verify' "$work/error" || { cat "$work/error" >&2; exit 1; }
    test ! -s "$work/result"
    test "$(cat "$path")" = 'previous installation'
    test "$(cat "$HOME/.abridge-connect/grok.key")" = 'existing pairing'
}

mkdir -p "$(dirname "$path")"
printf 'previous installation' > "$path"
cp "build/connector/$archive" "$work/input/"
reject
if [[ $# == 0 ]]; then
    printf '{}\n' > "$work/input/$archive.jsonl"
else
    cp "build/connector/$archive.jsonl" "$work/input/"
fi
printf 'tampered' >> "$work/input/$archive"
reject
if [[ $# == 1 ]]; then
    # Both authentic packages have the same signer and tag. Swapping them must fail.
    case "$(uname -m)" in
        x86_64) other=aarch64 ;;
        aarch64) other=x86_64 ;;
    esac
    for suffix in '' .jsonl; do
        cp "build/connector/abridge-connect-linux-$other.tar.gz$suffix" "$work/input/$archive$suffix"
    done
    reject
    grep -q 'wrong architecture' "$work/error"
    rm "$path"
    rmdir "$(dirname "$path")"
    test "$(bash "$installer" "$tag" build/connector)" = "$path"
    test "$(bash "$installer" "$tag" build/connector)" = "$path"
    test "$(cat "$HOME/.abridge-connect/grok.key")" = 'existing pairing'
    test -s "$(dirname "$path")/Notices/Tailcat/THIRD_PARTY_NOTICES.md"
    if "$path" stdio unpaired >"$work/stdout" 2>"$work/stderr"; then exit 1; fi
    test ! -s "$work/stdout"
    grep -q 'profile' "$work/stderr"
fi
