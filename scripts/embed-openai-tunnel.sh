#!/bin/bash
set -euo pipefail

# Pin the official arm64 release. Never run or sign anything from an unchecked archive.
version=v0.0.23
sha256=945de1baef2786169f61ea487e6ba5d97ceaa675fa4d4be6f96908eba70232e7
name="tunnel-client-$version-darwin-arm64"
cache="$SRCROOT/build/openai"
archive="$cache/$name.zip"
helpers="$TARGET_BUILD_DIR/$CONTENTS_FOLDER_PATH/Helpers"
notices="$TARGET_BUILD_DIR/$UNLOCALIZED_RESOURCES_FOLDER_PATH/OpenAI-Tunnel"
mkdir -p "$cache" "$helpers" "$notices"
tmp=$(mktemp -d "$DERIVED_FILE_DIR/openai.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
if [[ -f "$archive" ]]; then
    cp "$archive" "$tmp/client.zip"
else
    /usr/bin/curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
        --connect-timeout 15 --max-time 180 --output "$tmp/client.zip" \
        "https://github.com/openai/tunnel-client/releases/download/$version/$name.zip"
fi
(cd "$tmp" && printf '%s  client.zip\n' "$sha256" | /usr/bin/shasum -a 256 -c -)
if [[ ! -f "$archive" ]]; then cp "$tmp/client.zip" "$archive"; fi
/usr/bin/unzip -p "$tmp/client.zip" tunnel-client > "$tmp/tunnel-client"
chmod 755 "$tmp/tunnel-client"
if [[ "${CODE_SIGNING_ALLOWED:-YES}" != NO ]]; then
    signing=(--force --options runtime --sign "${EXPANDED_CODE_SIGN_IDENTITY:--}")
    if [[ "${EXPANDED_CODE_SIGN_IDENTITY_NAME:-}" == 'Developer ID Application:'* ]]; then
        signing+=(--timestamp)
    fi
    /usr/bin/codesign "${signing[@]}" "$tmp/tunnel-client"
fi
mv -f "$tmp/tunnel-client" "$helpers/tunnel-client"
for file in LICENSE NOTICE "$name-licenses.txt"; do
    /usr/bin/unzip -p "$tmp/client.zip" "$file" > "$notices/$file"
done
