#!/usr/bin/env bash
# Resolve the notarized installer once at publish time, not in every visitor's browser.
set -euo pipefail
out=${1:?Provide an output directory}
version=$(gh api repos/rcanoff/abridge/releases/latest --jq '.tag_name as $tag | .assets[] | select(.browser_download_url == ("https://github.com/rcanoff/abridge/releases/download/" + $tag + "/ABridge-" + ($tag | ltrimstr("v")) + ".dmg")) | $tag')
if [[ ! $version =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo 'Latest release has no matching ABridge installer' >&2
  exit 1
fi
mkdir -p "$out"
cp -R site/. "$out/"
sed -e "s|releases/latest\"|releases/download/$version/ABridge-${version#v}.dmg\"|g" \
    -e "s|releases\">Latest release|releases/tag/$version\">$version|" \
    site/index.html > "$out/index.html"
