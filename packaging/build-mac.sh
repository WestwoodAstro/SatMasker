#!/usr/bin/env bash
# Build SatMasker.app and installer/SatMasker-<version>.dmg on a Mac
# (Apple Silicon). Run from anywhere:
#
#     bash packaging/build-mac.sh
#
# Needs Rust (rustup), the Xcode command-line tools (xcode-select --install),
# and ONNX Runtime 1.24 for macOS: either put libonnxruntime.dylib in
# runtime/, or have the onnxruntime Python package installed
# (pip install "onnxruntime==1.24.*") and it is copied from there.
#
# The app is ad-hoc signed, which runs on your own Mac. To give it to other
# people without Gatekeeper warnings, set CODESIGN_IDENTITY to your
# "Developer ID Application: ..." identity and NOTARY_PROFILE to a profile
# saved with `xcrun notarytool store-credentials`; the script then signs
# with the hardened runtime, notarizes and staples the .dmg.
set -euo pipefail
cd "$(dirname "$0")/.."                       # the Rust folder

# tr -d '\r': files edited on Windows have CRLF line endings, and a stray
# carriage return would end up in the .dmg name and in Info.plist.
VERSION=$(tr -d '\r' < Cargo.toml | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)
MODEL=$(tr -d '\r' < src/support.rs | sed -n 's/.*DEFAULT_MODEL_NAME: &str = "\(.*\)";/\1/p')
echo "== SatMasker $VERSION, model $MODEL"

ORT=runtime/libonnxruntime.dylib
if [ ! -f "$ORT" ]; then
    PKG=$(python3 -c 'import onnxruntime, os; print(os.path.dirname(onnxruntime.__file__))' 2>/dev/null || true)
    CAND=$(ls "$PKG"/capi/libonnxruntime*.dylib 2>/dev/null | head -1 || true)
    if [ -z "$CAND" ]; then
        echo "ONNX Runtime not found: put libonnxruntime.dylib in runtime/, or pip install \"onnxruntime==1.24.*\"" >&2
        exit 1
    fi
    cp "$CAND" "$ORT"
    echo "== using ONNX Runtime from $CAND"
fi
# The model: Models/ in this repository, or (original project layout) one level up.
MODEL_SRC=""
for d in Models ../Models; do [ -f "$d/$MODEL" ] && { MODEL_SRC="$d/$MODEL"; break; }; done
[ -n "$MODEL_SRC" ] || { echo "default model not found: put $MODEL in Models/" >&2; exit 1; }
# Its FP16 copy, which the app runs on the GPU or Neural Engine (see
# make_fp16.py): made here when missing or older than the model. Needs
# Python with onnx and onnxconverter-common; set PYTHON to pick one.
MODEL_FP16="${MODEL_SRC%.onnx}_fp16.onnx"
if [ ! -f "$MODEL_FP16" ] || [ "$MODEL_SRC" -nt "$MODEL_FP16" ]; then
    echo "== making $MODEL_FP16"
    "${PYTHON:-python3}" packaging/make_fp16.py "$MODEL_SRC" "$MODEL_FP16" || {
        echo "could not make the FP16 model: pip install onnx onnxconverter-common (or set PYTHON)" >&2
        exit 1
    }
fi
# App icon: assets/Sat_Icon.icns, or made here from the 1024 px Sat_Icon.png
# with macOS's own sips + iconutil if it's missing.
if [ ! -f assets/Sat_Icon.icns ]; then
    SRC_PNG=""
    for f in Sat_Icon.png assets/icon-256.png; do [ -f "$f" ] && { SRC_PNG="$f"; break; }; done
    if [ -z "$SRC_PNG" ]; then
        echo "app icon not found: need Rust/assets/Sat_Icon.icns or Rust/Sat_Icon.png" >&2
        exit 1
    fi
    echo "== making assets/Sat_Icon.icns from $SRC_PNG"
    ICONSET=$(mktemp -d)/Sat_Icon.iconset
    mkdir -p "$ICONSET"
    for n in 16 32 128 256 512; do
        sips -z $n $n "$SRC_PNG" --out "$ICONSET/icon_${n}x${n}.png" >/dev/null
        sips -z $((n * 2)) $((n * 2)) "$SRC_PNG" --out "$ICONSET/icon_${n}x${n}@2x.png" >/dev/null
    done
    iconutil -c icns "$ICONSET" -o assets/Sat_Icon.icns
fi

echo "== cargo build --release"
cargo build --release

APP=dist/SatMasker.app
rm -rf dist
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Frameworks" "$APP/Contents/Resources/Models"
cp target/release/SatMasker target/release/satmasker-cli "$APP/Contents/MacOS/"
cp "$ORT" "$APP/Contents/Frameworks/libonnxruntime.dylib"
cp "$MODEL_SRC" "$APP/Contents/Resources/Models/"
cp "$MODEL_FP16" "$APP/Contents/Resources/Models/"
cp assets/Sat_Icon.icns "$APP/Contents/Resources/SatMasker.icns"
cp -R packaging/licenses "$APP/Contents/Resources/licenses"
cp LICENSE "$APP/Contents/Resources/licenses/SatMasker-LICENSE.txt"

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>               <string>SatMasker</string>
    <key>CFBundleDisplayName</key>        <string>SatMasker</string>
    <key>CFBundleIdentifier</key>         <string>com.sat.masker</string>
    <key>CFBundleExecutable</key>         <string>SatMasker</string>
    <key>CFBundleIconFile</key>           <string>SatMasker</string>
    <key>CFBundlePackageType</key>        <string>APPL</string>
    <key>CFBundleShortVersionString</key> <string>$VERSION</string>
    <key>CFBundleVersion</key>            <string>$VERSION</string>
    <key>LSMinimumSystemVersion</key>     <string>12.0</string>
    <key>NSHighResolutionCapable</key>    <true/>
    <key>NSPrincipalClass</key>           <string>NSApplication</string>
    <key>NSHumanReadableCopyright</key>   <string>© 2026 Loran Hughes WestwoodAstro.net</string>
</dict>
</plist>
EOF

IDENTITY="${CODESIGN_IDENTITY:--}"
SIGN_OPTS=(--force --timestamp=none --sign "$IDENTITY")
[ "$IDENTITY" != "-" ] && SIGN_OPTS=(--force --timestamp --options runtime --sign "$IDENTITY")
echo "== signing ($([ "$IDENTITY" = "-" ] && echo ad-hoc || echo "$IDENTITY"))"
codesign "${SIGN_OPTS[@]}" "$APP/Contents/Frameworks/libonnxruntime.dylib"
codesign "${SIGN_OPTS[@]}" "$APP/Contents/MacOS/satmasker-cli"
codesign "${SIGN_OPTS[@]}" "$APP"
codesign --verify --strict "$APP"

echo "== building the .dmg"
mkdir -p installer
DMG="installer/SatMasker-$VERSION.dmg"
STAGING=$(mktemp -d)
cp -R "$APP" "$STAGING/"
ln -s /Applications "$STAGING/Applications"     # drag-to-install
# Newer macOS prints a deprecation notice for `hdiutil create` (pointing at
# `diskutil image create`). hdiutil still works there and also on macOS
# 12-15, so keep it and drop just that notice; real errors still show.
hdiutil create -volname "SatMasker" -srcfolder "$STAGING" -ov -format UDZO "$DMG" 2>&1 >/dev/null \
    | grep -v "is deprecated" >&2 || true
[ -f "$DMG" ] || { echo "hdiutil could not create $DMG" >&2; exit 1; }
rm -rf "$STAGING"

if [ -n "${NOTARY_PROFILE:-}" ] && [ "$IDENTITY" != "-" ]; then
    echo "== notarizing"
    codesign --force --timestamp --sign "$IDENTITY" "$DMG"
    xcrun notarytool submit "$DMG" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$DMG"
fi
echo "== done: $APP and $DMG"
