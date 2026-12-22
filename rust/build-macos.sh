#!/bin/bash
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(dirname "$SCRIPT_DIR")"
OUTPUT_DIR="$PROJECT_DIR/ABridgeCore"
XCFRAMEWORK_DIR="$OUTPUT_DIR/abridge_core.xcframework"

cd "$SCRIPT_DIR"

TARGET="aarch64-apple-darwin"
# Match project.yml so AWS-LC and other native dependencies don't target the build host's newer OS.
export MACOSX_DEPLOYMENT_TARGET=26.0
RELEASE_DIR="target/$TARGET/release"
ARM64_LIB="$RELEASE_DIR/libabridge_core.a"

echo "Building macOS arm64..."
cargo build --release -p abridge_core --target "$TARGET" --lib --bin uniffi-bindgen

mkdir -p "$OUTPUT_DIR/Sources"
mkdir -p "$OUTPUT_DIR/Headers"

MACOS_LIB_DIR="$OUTPUT_DIR/lib-macos-arm64"
mkdir -p "$MACOS_LIB_DIR"
cp "$ARM64_LIB" "$MACOS_LIB_DIR/libabridge_core.a"

echo "Generating Swift bindings..."
# The target is native on Apple Silicon. A separate cargo run would rebuild for the host.
"$RELEASE_DIR/uniffi-bindgen" generate \
  --library "$ARM64_LIB" \
  --language swift \
  --out-dir "$OUTPUT_DIR/Sources"

if [ -f "$OUTPUT_DIR/Sources/abridge_coreFFI.h" ]; then
  mv "$OUTPUT_DIR/Sources/abridge_coreFFI.h" "$OUTPUT_DIR/Headers/"
fi

cat > "$OUTPUT_DIR/Headers/module.modulemap" << 'EOF'
module abridge_coreFFI {
    header "abridge_coreFFI.h"
    export *
}
EOF

rm -rf "$XCFRAMEWORK_DIR"
xcodebuild -create-xcframework \
  -library "$MACOS_LIB_DIR/libabridge_core.a" \
  -headers "$OUTPUT_DIR/Headers" \
  -output "$XCFRAMEWORK_DIR"

rm -rf "$MACOS_LIB_DIR" "$OUTPUT_DIR/Headers"

cp "$OUTPUT_DIR/Sources/abridge_core.swift" \
  "$PROJECT_DIR/ABridge/Services/abridge_core.swift"

echo "Done: $XCFRAMEWORK_DIR"