# ABridge — task runner (see docs/conventions.md)

review *FLAGS='':
    @local/review/bin/review.sh {{FLAGS}}

review-strict:
    @local/review/bin/review.sh --strict

test-swift: check-core-arch
    #!/usr/bin/env bash
    set -euo pipefail
    # arm64-only (see main); build + test-without-building avoids destination ambiguity and pipe hangs.
    TZ=UTC xcodebuild build-for-testing -project ABridge.xcodeproj -scheme ABridge \
        -destination 'platform=macOS,arch=arm64' -quiet
    TZ=UTC xcodebuild test-without-building -project ABridge.xcodeproj -scheme ABridge \
        -only-testing:ABridgeTests -destination 'platform=macOS,arch=arm64' \
        -parallel-testing-enabled NO {{ if env("CI", "") == "true" { "" } else { "-quiet" } }}

test-swift-verbose: check-core-arch
    #!/usr/bin/env bash
    set -euo pipefail
    # arm64-only (see main); build + test-without-building avoids destination ambiguity and pipe hangs.
    TZ=UTC xcodebuild build-for-testing -project ABridge.xcodeproj -scheme ABridge \
        -destination 'platform=macOS,arch=arm64'
    TZ=UTC xcodebuild test-without-building -project ABridge.xcodeproj -scheme ABridge \
        -only-testing:ABridgeTests -destination 'platform=macOS,arch=arm64' \
        -parallel-testing-enabled NO

# Check the actual binary outside the app-hosted test process.
check-core-arch:
    #!/usr/bin/env bash
    set -euo pipefail
    archive=ABridgeCore/abridge_core.xcframework/macos-arm64/libabridge_core.a
    archs=$(xcrun lipo -archs "$archive")
    if [[ "$archs" != arm64 ]]; then
        echo "error: expected arm64 only in $archive, got: $archs" >&2
        exit 1
    fi

# Local hardware gate: require real OCR and document results, not just error translation.
test-live-vision: check-core-arch
    #!/usr/bin/env bash
    set -euo pipefail
    export TZ=UTC
    args=(-project ABridge.xcodeproj -scheme ABridge -destination platform=macOS,arch=arm64)
    xcodebuild build-for-testing "${args[@]}" -quiet
    log=$(mktemp)
    trap 'rm -f "$log"' EXIT
    xcodebuild test-without-building "${args[@]}" -parallel-testing-enabled NO \
        -only-testing:ABridgeTests/VisionRecognizeTextLiveTests \
        -only-testing:ABridgeTests/VisionTextTilesTests | tee "$log"
    if ! grep -q '^RECEIPT_SIZE documents_before=' "$log" || ! grep -q '^TALL_STRIP words_before=' "$log"; then
        echo "error: both live Vision fixtures must produce recognized content" >&2
        exit 1
    fi

# Guard: rust recipes require rust/Cargo.toml (lands with PR 2+)
_rust-workspace:
    @test -f rust/Cargo.toml || (echo "error: rust/Cargo.toml not found — Rust workspace lands in PR 2+" >&2 && exit 1)

test-rust: _rust-workspace
    cd rust && TZ=UTC cargo test --features test-sync

fmt-rust: _rust-workspace
    cd rust && cargo fmt --all

fmt-check-rust: _rust-workspace
    cd rust && cargo fmt --all --check

lint-rust: _rust-workspace
    just fmt-check-rust
    cd rust && cargo clippy --features test-sync -- -D warnings

ci-rust: _rust-workspace
    just lint-rust
    just test-rust

_swift-sources := "ABridge ABridgeTests"

# Trace icon/previews/mark.jpg → icon/vectors/mark.svg (needs magick + potrace).
gen-icon-svg:
    icon/scripts/trace-mark.sh

# Rasterize the mark SVG into ABridge/Assets.xcassets/MenuBarMark.imageset.
gen-menubar-icons:
    icon/scripts/gen-menubar-icons.sh

_swift-exclude := "--exclude ABridge/Services/abridge_core.swift --exclude ABridgeCore"

fmt-swift:
    swiftformat {{_swift-sources}} {{_swift-exclude}}

fmt-check-swift:
    swiftformat {{_swift-sources}} {{_swift-exclude}} --lint

lint-swift:
    swiftlint lint --strict --quiet

# macOS CI steps (no host guard — used by GitHub Actions macos runner)
ci-macos-steps: _rust-workspace
    just fmt-check-swift
    just lint-swift
    just build-rust
    just test-swift

# Local entry point; skips gracefully off-macOS
ci-macos:
    #!/usr/bin/env bash
    set -euo pipefail
    if ! uname | grep -qi darwin; then
      echo "skipped: ci-macos requires macOS" >&2
      exit 0
    fi
    just ci-macos-steps

ci:
    just ci-rust
    just ci-macos

# Full local CI — run before pushing to avoid failed macOS runner minutes
preflight:
    just ci

build-rust: _rust-workspace
    cd rust && ./build-macos.sh

# On the agent machine. No Apple frameworks or running ABridge instance required.
build-connector: _rust-workspace
    cd rust && cargo build --locked --release -p abridge-remote --bin abridge-connect

test-all:
    just test-swift
    @if [ -f rust/Cargo.toml ]; then just test-rust; fi

test-all-verbose:
    just test-swift-verbose
    @if [ -f rust/Cargo.toml ]; then just test-rust; fi

clean-rust: _rust-workspace
    cd rust && cargo clean
    rm -rf ABridgeCore

rebuild: clean-rust build-rust

# Developer ID signed + notarized DMG and Sparkle appcast in build/release (env vars: scripts/release.sh).
release-build VERSION *FLAGS:
    scripts/release.sh {{VERSION}} {{FLAGS}}
