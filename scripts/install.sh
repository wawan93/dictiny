#!/bin/bash
# Builds the app and installs it for the current user. Also updates an installed one.
#
# macOS ties the permissions to the signature, so it has to stay the same between builds: the first "Apple Development"
# certificate is used, or SIGN_IDENTITY. Without any, the app is signed ad hoc and the permissions have to be given
# again after every build.
set -euo pipefail
cd "$(dirname "$0")/.."

identity=${SIGN_IDENTITY:-$(security find-identity -v -p codesigning | awk '/Apple Development/ {print $2; exit}')}
scripts/bundle.sh "${identity:--}"

# macOS looks for input methods only here. The bundle is moved, because with two copies macOS may start the other one.
folder="$HOME/Library/Input Methods"
mkdir -p "$folder"
rm -rf "$folder/Dictiny.app"
mv target/Dictiny.app "$folder/"
# The app used to be called TGWispr. Both at once would compete for 🎤.
rm -rf "$folder/TGWispr.app"

scripts/pkg/postinstall "" "$folder"
