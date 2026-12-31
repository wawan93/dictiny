#!/bin/bash
# Builds target/Dictiny.app. It is signed ad hoc, or with the certificate named in SIGN_IDENTITY.
set -euo pipefail
cd "$(dirname "$0")/.."

identity=${SIGN_IDENTITY:--}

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

# The app installs this one by itself. The name is without .app, because macOS may start any copy it finds.
input_method="$bundle/Contents/Resources/InputMethod"
mkdir -p "$input_method/Contents/MacOS" "$input_method/Contents/Resources"
cp resources/InputMethod-Info.plist "$input_method/Contents/Info.plist"
cp resources/icon.icns "$input_method/Contents/Resources/"
cp target/release/dictiny-input-method "$input_method/Contents/MacOS/"
for key in CFBundleShortVersionString CFBundleVersion; do
	plutil -replace $key -string "$(plutil -extract $key raw resources/Info.plist)" "$input_method/Contents/Info.plist"
done

codesign --force --options runtime --sign "$identity" "$input_method"
codesign --force --options runtime --entitlements resources/entitlements.plist --sign "$identity" "$bundle"
