#!/usr/bin/env bash
# Usage: bash install.sh vX.Y.Z [directory containing the release archive and bundle]
set -euo pipefail
umask 077
if [[ $# -lt 1 || $# -gt 2 || ! $1 =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ || ${HOME:-} != /* ]]; then
    echo 'Usage: bash install.sh vX.Y.Z [release-directory] (requires an absolute HOME)' >&2
    exit 2
fi
tag=$1
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) arch=amd64; machine=3e00; digest=09e70fd99387e52be0194131aafbac111d3404970ccc0a936f77654bba5f691e ;;
    Linux-aarch64) arch=arm64; machine=b700; digest=46bb1b078dc84ce817b6a14dc1eeb3e1d7c7e6c16f61a84b73ed8a2f4466df02 ;;
    *) echo 'ABridge requires x86_64 or aarch64 Linux on the Bot computer.' >&2; exit 1 ;;
esac
repo=rcanoff/abridge
name="abridge-connect-linux-$(uname -m).tar.gz"
root="$HOME/.local/share/abridge-connect"
mkdir -p "$root"
stage=$(mktemp -d "$root/.install.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT

fetch() {
    curl --disable --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
        --max-time 120 --output "$2" "$1"
}

for asset in "$name" "$name.jsonl"; do
    if [[ $# == 2 ]]; then
        if [[ ! -s $2/$asset ]]; then echo "Cannot verify $name: missing $asset" >&2; exit 1; fi
        cp -- "$2/$asset" "$stage/$asset"
    else
        fetch "https://github.com/$repo/releases/download/$tag/$asset" "$stage/$asset"
    fi
done

# Pin the verifier itself. A local Sigstore bundle needs no GitHub login or API token.
verifier="gh_2.108.0_linux_$arch"
fetch "https://github.com/cli/cli/releases/download/v2.108.0/$verifier.tar.gz" "$stage/gh.tar.gz"
(
    cd "$stage"
    printf '%s  gh.tar.gz\n' "$digest" | sha256sum --check --status
    tar -xzf gh.tar.gz "$verifier/bin/gh"
)
if ! env -u GH_TOKEN -u GITHUB_TOKEN GH_CONFIG_DIR="$stage/config" GH_NO_UPDATE_NOTIFIER=1 \
    "$stage/$verifier/bin/gh" attestation verify "$stage/$name" --bundle "$stage/$name.jsonl" \
        --hostname github.com --repo "$repo" --deny-self-hosted-runners --source-ref "refs/tags/$tag" \
        --cert-identity "https://github.com/$repo/.github/workflows/release.yml@refs/tags/$tag" >&2; then
    echo "Cannot verify $name from $repo $tag. Nothing was installed." >&2
    exit 1
fi

mkdir "$stage/verified"
tar --no-same-owner -xzf "$stage/$name" -C "$stage/verified"
# Both archives share a signer and tag. Check the ELF e_machine bytes before installing.
binary="$stage/verified/abridge-connect"
if [[ ! -x $binary || $(od -An -tx1 -j18 -N2 "$binary" | tr -d ' ') != "$machine" ]]; then
    echo "Cannot verify $name: missing executable or wrong architecture." >&2
    exit 1
fi
installed="$root/$tag/abridge-connect"
# Publish atomically and never replace a different install or a paired identity.
if [[ ! -e $root/$tag ]]; then
    mv -T -- "$stage/verified" "$root/$tag"
elif ! cmp -s "$binary" "$installed"; then
    echo "Existing installation at $installed differs from the verified release. Stop and inspect it." >&2
    exit 1
fi
test -x "$installed"
printf '%s\n' "$installed"
