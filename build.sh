#!/bin/zsh
# Builds Updraft.app beside this script.
set -e
cd "${0:a:h}"
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=26.0
cargo build --release
if [ ! -e target/release/updraft-ears ] || [ src/voice.swift -nt target/release/updraft-ears ]; then
  swiftc -O -swift-version 5 -parse-as-library -target arm64-apple-macosx26.0 src/voice.swift -o target/release/updraft-ears
fi
if [ ! -e target/updraft.icns ] || [ src/logo.rs -nt target/updraft.icns ]; then
  I=target/updraft.iconset; mkdir -p $I
  target/release/updraft --icon target/icon.png
  for n in 16 32 128 256 512; do
    sips -z $n $n target/icon.png --out $I/icon_${n}x$n.png >/dev/null
    sips -z $((n*2)) $((n*2)) target/icon.png --out $I/icon_${n}x$n@2x.png >/dev/null
  done
  iconutil -c icns $I -o target/updraft.icns
fi
rm -rf Updraft.app
mkdir -p Updraft.app/Contents/{MacOS,Resources}
cp target/release/updraft-ears Updraft.app/Contents/MacOS/
cp target/updraft.icns Updraft.app/Contents/Resources/
mkdir Updraft.app/Contents/Resources/voice && cp voice/*.m4a Updraft.app/Contents/Resources/voice/
# With a certificate of your own, macOS keeps Updraft's permissions when it is updated. Without one it is signed for this
# Mac only, and macOS may ask for the permissions again after each build.
K="${UPDRAFT_KEYCHAIN:-$HOME/Library/Keychains/updraft-signing.keychain-db}"
if [ -e "$K" ]; then
  printf 'unlock-keychain -p %s "%s"\n' "$(security find-generic-password -w -a updraft -s 'Updraft signing keychain')" "$K" | security -i >/dev/null
  ID=$(security find-identity -p codesigning "$K" | awk '/Updraft Local Signing/{print $2; exit}')
  [ -n "$ID" ] || { echo "error: the Updraft signing certificate is missing"; exit 1; }
  # codesign only looks in listed keychains: list this one while signing, then put the list back.
  LIST=("${(@f)$(security list-keychains -d user | sed 's/^ *"//; s/"$//')}")
  trap 'security list-keychains -d user -s "${LIST[@]}"' EXIT
  security list-keychains -d user -s "${LIST[@]}" "$K"
  SIGN=(--keychain "$K" -s "$ID")
else
  SIGN=(-s -)
fi
codesign --force $SIGN Updraft.app/Contents/MacOS/updraft-ears
cp target/release/updraft Updraft.app/Contents/MacOS/Updraft
cat > Updraft.app/Contents/Info.plist <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.updraft</string>
<key>CFBundleName</key><string>Updraft</string>
<key>CFBundleExecutable</key><string>Updraft</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>7.0</string>
<key>LSMinimumSystemVersion</key><string>26.0</string>
<key>NSMicrophoneUsageDescription</key><string>Updraft listens for its name and for what you say to it. The listening happens on this Mac, and you can switch it off in its menu.</string>
<key>CFBundleIconFile</key><string>updraft</string>
<key>LSUIElement</key><true/>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
P
codesign --force $SIGN Updraft.app
