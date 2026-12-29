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

# Publish the user guide from the installed release, not unreleased features on main.
blob="https://github.com/rcanoff/abridge/blob/$version"
gh api -H 'Accept: application/vnd.github.raw+json' "repos/rcanoff/abridge/readme?ref=$version" |
  sed -E "s@\\]\\(#@]($blob/README.md#@g; s@\\]\\((docs|skills)/@]($blob/\\1/@g" |
  awk -v out="$out" -v version="$version" '
    BEGIN { print "# ABridge " version " — Apple MCP server for macOS\n" }
    /^## Install$/ { page = "setup" }
    /^### Remote connections \(experimental\)$/ { page = "remote" }
    /^## Privacy and permissions$/ { page = "permissions" }
    /^## MCP tools$/ { page = "tools" }
    /^## Contributing$/ { page = "" }
    !page { next }
    /^<summary>View settings screenshots/, /^<\/details>$/ { next }
    /^<\/?details>$/ { next }
    /^<summary>/ { gsub(/<\/?(summary|strong)>/, ""); $0 = "#### " $0 }
    {
      file = out "/" page ".md"
      print
      if (!seen[page]++) {
        sections++
        sub(/^#+ /, "# ABridge " version " — ")
      }
      print > file
    }
    END {
      if (sections != 4) {
        print "Expected setup, remote, permissions and tools in the release README" > "/dev/stderr"
        exit 1
      }
    }
  ' > "$out/llms-full.txt"
