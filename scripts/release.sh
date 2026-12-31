#!/bin/bash
# Builds the disk image target/Dictiny-<version>.dmg, for Apple silicon.
#
# The app is signed ad hoc and isn't notarized, so other Macs block it until the user allows it in System Settings.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(plutil -extract CFBundleShortVersionString raw resources/Info.plist)
grep -qx "version = \"$version\"" Cargo.toml || { echo "Versions in Info.plist and Cargo.toml differ" >&2; exit 1; }
[[ $(uname -m) == arm64 ]] || { echo "The image is for Apple silicon and has to be built on it" >&2; exit 1; }

scripts/bundle.sh

contents=target/dmg
image="target/Dictiny-$version.dmg"
rm -rf "$contents" "$image"
mkdir -p "$contents"
# Moved, because macOS may start any copy it finds.
mv target/Dictiny.app "$contents/"
ln -s /Applications "$contents/Applications"
hdiutil create -volname Dictiny -srcfolder "$contents" -format UDZO "$image"
rm -rf "$contents"
echo "Ready: $image"
