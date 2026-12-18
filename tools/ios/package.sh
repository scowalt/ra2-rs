#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "usage: RA2_IOS_BUNDLE_ID=<bundle id> tools/ios/package.sh device|simulator <output.app> [--version X.Y.Z --build N]" >&2
  exit 2
}

[[ $# -ge 2 ]] || usage
kind=$1
app=$2
shift 2
version=0.0.0
build=0
while [[ $# -gt 0 ]]; do
  case $1 in
    --version) version=$2; shift 2 ;;
    --build) build=$2; shift 2 ;;
    *) usage ;;
  esac
done

case $kind in
  device) target=aarch64-apple-ios; platform=iPhoneOS ;;
  simulator) target=aarch64-apple-ios-sim; platform=iPhoneSimulator ;;
  *) usage ;;
esac

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
rustup target add "$target" >/dev/null
export IPHONEOS_DEPLOYMENT_TARGET=$(plutil -extract MinimumOSVersion raw tools/ios/Info.plist)
cargo build --release --target "$target" ${CARGO_EXTRA:-}

rm -rf "$app"
mkdir -p "$app"
cp "target/$target/release/ra2-rs" "$app/ra2-rs"
cp tools/ios/Info.plist "$app/Info.plist"
plutil -replace CFBundleIdentifier -string "${RA2_IOS_BUNDLE_ID:?set RA2_IOS_BUNDLE_ID to your App ID, e.g. com.example.ra2rs}" "$app/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$app/Info.plist"
plutil -replace CFBundleVersion -string "$build" "$app/Info.plist"
plutil -replace CFBundleSupportedPlatforms -json "[\"$platform\"]" "$app/Info.plist"

if [[ $kind == simulator ]]; then
  codesign --force --sign - "$app"
fi
echo "$app"
