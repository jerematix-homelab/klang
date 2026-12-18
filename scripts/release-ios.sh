#!/bin/sh
# Builds klang for the App Store and ships it to TestFlight with the shared
# `testflight` tool (team API key on Jeremy's Mac, skill "testflight").
# The build number is assigned at upload; bump MARKETING_VERSION in
# ios/project.yml for a new version.
#   scripts/release-ios.sh "what to test in this build"
set -e
cd "$(dirname "$0")/.."
[ -n "$1" ] || { echo 'usage: scripts/release-ios.sh "what to test"'; exit 1; }
TESTFLIGHT="${TESTFLIGHT:-$HOME/.claude/skills/testflight/testflight}"
export PATH="$HOME/.cargo/bin:$PATH"
# One deployment target for Rust and the C parts (aws-lc), or the link fails.
export IPHONEOS_DEPLOYMENT_TARGET=16.0
cargo build --release --target aarch64-apple-ios --bin klang
(cd ios && xcodegen generate >/dev/null)
"$TESTFLIGHT" archive target/ios/klang.xcarchive -project ios/klang.xcodeproj -scheme klang \
  -derivedDataPath target/ios/xcode-archive
"$TESTFLIGHT" ship target/ios/klang.xcarchive --notes "$1"
