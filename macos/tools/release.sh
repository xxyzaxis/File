#!/bin/sh
# Builds the Mac release into build/Releases, as release.yml does for Windows:
#   1. build.sh, for Apple silicon and Intel in one app (the version comes from the
#      workspace Cargo.toml);
#   2. vpk download: the previous osx release, so the new one gets a delta package;
#   3. vpk pack, channel osx: the app with Velopack's updater inside, signed with the
#      Developer ID, notarized (profile "foldwick"), as a .nupkg, releases.osx.json and
#      foldwick-osx-Portable.zip;
#   4. make-dmg.sh: that app in foldwick-mac.dmg, signed and notarized too, and the same
#      file as foldwick-mac-arm64.dmg, the name older links point to.
# Upload afterwards, once the Windows workflow has made the release:
#   cd build/Releases && gh release upload vX.Y.Z foldwick-X.Y.Z-osx-*.nupkg releases.osx.json \
#       assets.osx.json RELEASES-osx foldwick-osx-Portable.zip ../foldwick-mac.dmg ../foldwick-mac-arm64.dmg
# (not the previous version's full package, which vpk download fetched to make the delta)
# Needs vpk 1.2.161, the version release.yml uses: dotnet tool install -g vpk --version 1.2.161
set -eu
cd "$(dirname "$0")/.."
REPO=${REPO:?set REPO to your release repository}
OUT=build/Releases
export PATH="$PATH:$HOME/.dotnet/tools"
# Homebrew's dotnet@8 is keg-only: vpk needs to be told where the runtime is
[ -d /opt/homebrew/opt/dotnet@8/libexec ] && export DOTNET_ROOT="${DOTNET_ROOT:-/opt/homebrew/opt/dotnet@8/libexec}"
command -v vpk >/dev/null || { echo "vpk not found: dotnet tool install -g vpk --version 1.2.161" >&2; exit 1; }

FW_UNIVERSAL=1 ./build.sh
VERSION="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' build/foldwick.app/Contents/Info.plist)"
ID="$(security find-identity -v -p codesigning | awk '/"Developer ID Application: / { print $2; exit }')"
[ -n "$ID" ] || { echo "no Developer ID Application certificate in the keychain" >&2; exit 1; }

rm -rf "$OUT"
mkdir -p "$OUT"
# (none yet for the first Mac release: then there is simply no delta)
vpk download github --repoUrl "$REPO" -c osx -o "$OUT" || true

# no Developer ID Installer certificate: no .pkg, the .dmg below is the installer
vpk pack -u foldwick -v "$VERSION" -c osx -o "$OUT" -p build/foldwick.app -e Foldwick \
    --packTitle foldwick --packAuthors "Foldwick" -i build/foldwick.app/Contents/Resources/AppIcon.icns \
    --signAppIdentity "$ID" --signEntitlements foldwick.entitlements --notaryProfile foldwick --noInst

# the disk image carries the app vpk made (it has the updater in it)
rm -rf build/vpk-app
mkdir -p build/vpk-app
ditto -x -k "$OUT/foldwick-osx-Portable.zip" build/vpk-app
APP="$(find build/vpk-app -maxdepth 1 -name '*.app' | head -1)" tools/make-dmg.sh
cp build/foldwick-mac.dmg build/foldwick-mac-arm64.dmg
ls -la "$OUT" build/foldwick-mac.dmg build/foldwick-mac-arm64.dmg
