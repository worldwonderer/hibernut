#!/bin/sh
# Build hibernut.app and hibernut-macos.dmg.
# usage: packaging/macos/bundle.sh <desktop-binary> <cli-binary> <version> <out-dir>
set -eu
desktop=$1; cli=$2; version=$3; out=$4
here=$(cd "$(dirname "$0")" && pwd)
app="$out/hibernut.app"
rm -rf "$app" && mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$desktop" "$app/Contents/MacOS/hibernut-desktop"
# One binary: run as `hibernut` it is the command line (see hibernut-desktop main).
# $cli is still taken so the call sites stay the same; the CLI tarball ships it.
ln -s hibernut-desktop "$app/Contents/MacOS/hibernut"
cp "$here/../hibernut.icns" "$app/Contents/Resources/hibernut.icns"
sed "s/__VERSION__/$version/g" "$here/Info.plist" > "$app/Contents/Info.plist"
# Ad-hoc signature (no Apple Developer ID yet): first launch needs right-click → Open.
codesign --force --deep --sign - "$app"
stage=$(mktemp -d)
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
rm -f "$out/hibernut-macos.dmg"
# ULMO (LZMA): about 30% smaller than UDZO; needs macOS 10.15+, and Info.plist asks for 11.0.
hdiutil create -quiet -volname hibernut -srcfolder "$stage" -ov -format ULMO "$out/hibernut-macos.dmg"
rm -rf "$stage"
echo "$app"
echo "$out/hibernut-macos.dmg"
