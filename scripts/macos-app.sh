#!/bin/bash
# Makes "Campus LMS.app" and a disk image to drag it from: scripts/macos-app.sh <program> <output folder>
set -euo pipefail
program=$1; out=$2; here=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n '1,10 s/^version = "\(.*\)"/\1/p' "$here/Cargo.toml")
work=$(mktemp -d); app="$work/disk/Campus LMS.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$work/i.iconset" "$out"
cp "$program" "$app/Contents/MacOS/campus-lms"; chmod 755 "$app/Contents/MacOS/campus-lms"
for s in 16 32 128 256 512; do
  sips -z $s $s "$here/assets/icon-mac.png" --out "$work/i.iconset/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) "$here/assets/icon-mac.png" --out "$work/i.iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$work/i.iconset" -o "$app/Contents/Resources/icon.icns"
cat > "$app/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Campus LMS</string>
<key>CFBundleDisplayName</key><string>Campus LMS</string>
<key>CFBundleIdentifier</key><string>lk.krag.campus-lms</string>
<key>CFBundleExecutable</key><string>campus-lms</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>11.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
P
codesign --force --deep --sign - "$app"
codesign --verify --strict "$app"
ln -s /Applications "$work/disk/Applications"
hdiutil create -quiet -ov -volname "Campus LMS" -srcfolder "$work/disk" -format UDZO "$out/campus-lms-macos.dmg"
rm -rf "$work"
