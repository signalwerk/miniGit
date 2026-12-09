#!/bin/sh
# Build MiniGit.app (release) into target/release/bundle/MiniGit.app
#
#   scripts/bundle-macos.sh            # native architecture
#   scripts/bundle-macos.sh universal  # arm64 + x86_64 (needs both rustup targets)
#   scripts/bundle-macos.sh --install  # also copy to /Applications and link the CLI
set -e
cd "$(dirname "$0")/.."

UNIVERSAL=0
INSTALL=0
for arg in "$@"; do
  case "$arg" in
    universal) UNIVERSAL=1 ;;
    --install) INSTALL=1 ;;
  esac
done

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
APP=target/release/bundle/MiniGit.app

if [ "$UNIVERSAL" = 1 ]; then
  cargo build --release --target aarch64-apple-darwin
  cargo build --release --target x86_64-apple-darwin
  mkdir -p target/release
  BIN=target/release/minigit-universal
  lipo -create -output "$BIN" \
    target/aarch64-apple-darwin/release/minigit \
    target/x86_64-apple-darwin/release/minigit
else
  cargo build --release
  BIN=target/release/minigit
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/minigit"
sed "s/__VERSION__/$VERSION/g" macos/Info.plist > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# Generated locally from assets/icon.svg; CI needs no SVG renderer.
cp assets/MiniGit.icns "$APP/Contents/Resources/MiniGit.icns"

# Ad-hoc signature so Gatekeeper / Apple Events treat the bundle consistently.
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
echo "Built $APP ($VERSION)"

if [ "$INSTALL" = 1 ]; then
  rm -rf /Applications/MiniGit.app
  cp -R "$APP" /Applications/
  # Re-register so Finder picks up the document types.
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f /Applications/MiniGit.app || true
  mkdir -p "$HOME/.local/bin"
  ln -sf /Applications/MiniGit.app/Contents/MacOS/minigit "$HOME/.local/bin/minigit"
  echo "Installed /Applications/MiniGit.app and ~/.local/bin/minigit"
fi
