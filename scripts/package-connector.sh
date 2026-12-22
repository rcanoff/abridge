#!/usr/bin/env bash
# Build one Linux release archive. Defaults to the native Rust target on GitHub runners.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C
target=${1:-$(rustc -vV | awk '/^host:/ { print $2 }')}
case "$target" in
    x86_64-unknown-linux-gnu|aarch64-unknown-linux-gnu) ;;
    *) echo "Unsupported Linux target: $target" >&2; exit 2 ;;
esac
out="$PWD/build/connector"
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
bundle="$work/package"
notices="$bundle/Notices"
mkdir -p "$notices/Dependencies"
cp LICENSE.md "$bundle/"
cp -R ABridge/Resources/Tailcat "$notices/"

cd rust
args=(--locked -p abridge-remote --target "$target")
cargo build "${args[@]}" --release --bin abridge-connect
install -m 755 "${CARGO_TARGET_DIR:-target}/$target/release/abridge-connect" "$bundle/abridge-connect"

# Tailcat's license inventory covers its locked graph. Include notices for ABridge's
# exact resolved versions and any extra CLI dependencies not already covered.
cargo tree "${args[@]}" --edges normal,build --prefix none | awk '{print $1,substr($2,2)}' | sort -u > "$notices/locked-versions.txt"
awk '$2 ~ /^[0-9]+\.[0-9]+\.[0-9]+/ {print $1,$2}' "$notices/Tailcat/DEPENDENCY_LICENSES.txt" | sort -u > "$work/covered"
cargo metadata --locked --format-version 1 --filter-platform "$target" | \
    jq -r '.packages[] | [.name, .version, .manifest_path] | @tsv' > "$work/packages"
comm -23 "$notices/locked-versions.txt" "$work/covered" > "$work/extra"
while read -r crate version; do
    case "$crate" in abridge-remote|tailcat-rust) continue ;; esac
    path=$(awk -F '\t' -v n="$crate" -v v="$version" '$1 == n && $2 == v {print $3}' "$work/packages")
    [[ -n $path ]] || { echo "Missing package: $crate $version" >&2; exit 1; }
    dir=${path%/Cargo.toml}
    dest="$notices/Dependencies/$crate-$version"
    license=LICENSE
    if [[ -f $dir/LICENSE-MIT ]]; then license=LICENSE-MIT
    elif [[ -f $dir/LICENSE-APACHE ]]; then license=LICENSE-APACHE; fi
    cp "$dir/$license" "$dest-$license"
    for extra in COPYRIGHT LICENSE-UNICODE NOTICE; do
        if [[ -f $dir/$extra ]]; then cp "$dir/$extra" "$dest-$extra"; fi
    done
done < "$work/extra"

tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner \
    -czf "$out/abridge-connect-linux-${target%%-*}.tar.gz" -C "$bundle" abridge-connect LICENSE.md Notices
