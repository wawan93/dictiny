#!/bin/bash
# Builds the installer target/Dictiny-<version>.pkg, for Apple silicon.
#
# To open without warnings on other Macs it has to be signed and notarized. That takes a paid Apple Developer account,
# two of its certificates in the keychain, "Developer ID Application" and "Developer ID Installer", and a password for
# the notary service, saved once with
#     xcrun notarytool store-credentials dictiny
# Without the certificates the app is signed ad hoc and the package isn't signed. With certificates of several teams,
# choose with SIGN_IDENTITY and INSTALLER_IDENTITY.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(plutil -extract CFBundleShortVersionString raw resources/Info.plist)
grep -qx "version = \"$version\"" Cargo.toml || { echo "Versions in Info.plist and Cargo.toml differ" >&2; exit 1; }
[[ $(uname -m) == arm64 ]] || { echo "The package is for Apple silicon and has to be built on it" >&2; exit 1; }

find_identity() { security find-identity -v | awk -v name="\"$1:" 'index($0, name) {print $2; exit}'; }
application=${SIGN_IDENTITY:-$(find_identity "Developer ID Application")}
installer=${INSTALLER_IDENTITY:-$(find_identity "Developer ID Installer")}
if [[ -n $installer && -z $application ]]; then
	echo "There is a Developer ID Installer certificate, but no Developer ID Application" >&2
	exit 1
fi

if [[ -n $application ]]; then
	scripts/bundle.sh "$application" --timestamp
else
	scripts/bundle.sh -
fi

build=target/pkg
package="target/Dictiny-$version.pkg"
rm -rf "$build" "$package"
mkdir -p "$build/root" "$build/scripts"
# Moved, because macOS may start any copy it finds.
mv target/Dictiny.app "$build/root/"
cp scripts/pkg/postinstall "$build/scripts/"
pkgbuild --root "$build/root" --component-plist scripts/pkg/component.plist --scripts "$build/scripts" \
	--identifier com.wawan93.inputmethod.dictiny --version "$version" \
	--install-location "/Library/Input Methods" "$build/component.pkg"
productbuild --distribution scripts/pkg/distribution.xml --package-path "$build" \
	${installer:+--sign "$installer"} "$package"
rm -rf "$build"

if [[ -n $installer ]]; then
	xcrun notarytool submit "$package" --keychain-profile dictiny --wait
	xcrun stapler staple "$package"
	spctl --assess --type install --verbose "$package"
	echo "Ready: $package"
else
	echo "Ready: $package"
	echo "It is NOT notarized: macOS will block it on other Macs until the user allows it in System Settings." >&2
fi
