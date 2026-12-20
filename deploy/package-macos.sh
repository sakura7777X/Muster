#!/bin/sh
set -eu
[ "$(uname -s)" = Darwin ] || { echo 'Run on macOS with Xcode command line tools.' >&2; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
cargo build --release --locked --features desktop --bin muster-desktop --bin muster
stage=$(mktemp -d)
app="$stage/Muster.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
printf '{"product":"Muster","version":"0.2.1","git":"%s","arch":"%s"}\n' \
    "$(git rev-parse HEAD)" "$(uname -m)" > "$app/Contents/Resources/BUILD.json"
cp target/release/muster-desktop target/release/muster "$app/Contents/MacOS/"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>org.muster.workspace</string>
<key>CFBundleName</key><string>Muster</string>
<key>CFBundleExecutable</key><string>muster-desktop</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.2.1</string>
<key>CFBundleVersion</key><string>3</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app/Contents/MacOS/muster"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
ditto -c -k --keepParent "$app" "target/Muster-macOS-$(uname -m).zip"
