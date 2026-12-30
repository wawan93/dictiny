#!/bin/bash
# Builds target/Dictiny.app, signed with the given identity ("-" is ad hoc). Other arguments go to codesign.
set -euo pipefail
cd "$(dirname "$0")/.."

identity=$1
shift

scripts/fetch-models.sh
MACOSX_DEPLOYMENT_TARGET=14.0 cargo build --release --locked

bundle=target/Dictiny.app
rm -rf "$bundle"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources/models"
cp resources/Info.plist "$bundle/Contents/"
cp resources/icon.icns "$bundle/Contents/Resources/"
cp target/release/dictiny "$bundle/Contents/MacOS/"
cp models/{en-ru-uk.tzf,silero_vad.onnx,tinylid.bin,tinypar.tpar} "$bundle/Contents/Resources/models/"
cp vendor/tinyasr/LICENSE "$bundle/Contents/Resources/TinyASR-LICENSE"
codesign --force --options runtime --entitlements resources/entitlements.plist --sign "$identity" "$@" "$bundle"
