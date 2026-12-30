#!/bin/bash
# Builds the app and installs it for the current user. Also updates an installed one.
#
# macOS ties the permissions to the signature, so it has to stay the same between builds: the first "Apple Development"
# certificate is used, or SIGN_IDENTITY. Without any, the app is signed ad hoc and the permissions have to be given
# again after every build.
set -euo pipefail
cd "$(dirname "$0")/.."

identity=${SIGN_IDENTITY:-$(security find-identity -v -p codesigning | awk '/Apple Development/ {print $2; exit}')}

scripts/fetch-models.sh
MACOSX_DEPLOYMENT_TARGET=14.0 cargo build --release

bundle=target/TGWispr.app
rm -rf "$bundle"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources/models"
cp resources/Info.plist "$bundle/Contents/"
cp target/release/tgwispr "$bundle/Contents/MacOS/"
cp models/{en-ru-uk.tzf,silero_vad.onnx,tinylid.bin,tinypar.tpar} "$bundle/Contents/Resources/models/"
cp vendor/tinyasr/LICENSE "$bundle/Contents/Resources/TinyASR-LICENSE"
codesign --force --options runtime --entitlements resources/entitlements.plist --sign "${identity:--}" "$bundle"

# macOS looks for input methods only here. The bundle is moved, because with two copies macOS may start the other one.
app="$HOME/Library/Input Methods/TGWispr.app"
mkdir -p "$(dirname "$app")"
rm -rf "$app"
mv "$bundle" "$app"
pkill -x tgwispr || true
while pgrep -qx tgwispr; do sleep 0.1; done

# System Settings ask the user to allow a new input method, but may have an outdated list without it. Then they open
# the Keyboard page and ask nothing. Without the file macOS builds the list anew.
pkill -x "System Settings" || true
while pgrep -qf KeyboardSettings.appex/; do sleep 0.1; done
rm -f "$(getconf DARWIN_USER_CACHE_DIR)com.apple.Keyboard-Settings.extension/com.apple.IntlDataCache.le"{,.kbdx}

open "$app"
