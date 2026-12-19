#!/usr/bin/env bash
# Builds the universal macOS binary (Apple Silicon and Intel) into target/release/open-rustide and
# the app bundle zipped in saida/. Run on macOS from the repository root, after `cargo build --release`.
set -euo pipefail
rustup target add x86_64-apple-darwin
cargo build --release --locked --target x86_64-apple-darwin
lipo -create target/release/open-rustide target/x86_64-apple-darwin/release/open-rustide -output open-rustide-universal
lipo -info open-rustide-universal
mv open-rustide-universal target/release/open-rustide
v=$(grep -m1 '^version = ' Cargo.toml | cut -d'"' -f2)
app="saida-app/Open RustIDE.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" icone.iconset
cp target/release/open-rustide "$app/Contents/MacOS/open-rustide"
for n in 16 32 128 256 512; do
  sips -z $n $n assets/open-rustide.png --out "icone.iconset/icon_${n}x${n}.png" > /dev/null
  sips -z $((n*2)) $((n*2)) assets/open-rustide.png --out "icone.iconset/icon_${n}x${n}@2x.png" > /dev/null
done
iconutil -c icns icone.iconset -o "$app/Contents/Resources/open-rustide.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Open RustIDE</string>
  <key>CFBundleDisplayName</key><string>Open RustIDE</string>
  <key>CFBundleIdentifier</key><string>lab.openworld.rustide</string>
  <key>CFBundleExecutable</key><string>open-rustide</string>
  <key>CFBundleIconFile</key><string>open-rustide</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$v</string>
  <key>CFBundleVersion</key><string>$v</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --deep -s - "$app"
mkdir -p saida
ditto -c -k --keepParent "$app" "saida/open-rustide-${v}-macos.app.zip"
