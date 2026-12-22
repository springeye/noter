#!/usr/bin/env bash
# Build the noter-app iOS XCFramework (macOS only).
#
# Prerequisites:
#   - macOS with Xcode + iOS SDK
#   - rustup target add aarch64-apple-ios aarch64-apple-ios-sim
#
# Usage:
#   scripts/build-ios.sh sim      # Apple Silicon simulator slice (default)
#   scripts/build-ios.sh device   # physical device slice (aarch64-apple-ios)
#   scripts/build-ios.sh all      # device + sim, merged into one XCFramework
#
# Output: target/ios/NoterApp.xcframework
#
# NOTE: this script assumes the noter-app mobile shell compiles for iOS
# (see docs/build-ios.md for the current feasibility verdict and required
# cfg adaptations). It wraps rune's `scripts/ios-lib` from .verify/rune.
set -euo pipefail

RUNE_REPO="$(cd "$(dirname "$0")/../.verify/rune" && pwd)"
APP_CRATE="crates/app"
OUT="${OUT:-target/ios/NoterApp.xcframework}"
TARGET="${1:-sim}"

case "$TARGET" in
  sim)    IOS_TARGET="sim" ;;
  device) IOS_TARGET="device" ;;
  all)    IOS_TARGET="all" ;;
  *) echo "usage: $0 sim|device|all" >&2; exit 2 ;;
esac

rustup target add aarch64-apple-ios aarch64-apple-ios-sim

"$RUNE_REPO/scripts/ios-lib" "$APP_CRATE" \
  --target "$IOS_TARGET" \
  --release \
  --name NoterApp \
  --out "$OUT"

echo "Done: $OUT"
echo "Next: add the local Swift package (.verify/rune/ios/RuneView) to your Xcode"
echo "project, point its binaryTarget at the generated XCFramework, and embed"
echo "NoterApp with RuneHostView(factory: { noter_app_create_view() })."
