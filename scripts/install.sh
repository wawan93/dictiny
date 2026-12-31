#!/bin/bash
# Builds the app, puts it into /Applications and starts it. Also updates an installed one.
#
# macOS ties the microphone permission to the signature, and an ad hoc one changes with every build. To keep the
# permission, name your own certificate in SIGN_IDENTITY.
set -euo pipefail
cd "$(dirname "$0")/.."

scripts/bundle.sh

user=$(id -u)
pkill -x -U "$user" dictiny || true
for _ in {1..50}; do
	pgrep -qx -U "$user" dictiny || break
	sleep 0.1
done

# Moved, because with two copies macOS may start the other one.
rm -rf /Applications/Dictiny.app
mv target/Dictiny.app /Applications/
open /Applications/Dictiny.app
