#!/bin/sh
# Build a Linux release archive: target/release/MiniGit-linux-<arch>.tar.gz (+ .sha256)
#
#   scripts/package-linux.sh            # build and package
#   scripts/package-linux.sh --install  # also install into ~/.local (bin, icon, .desktop)
#
# The archive holds MiniGit/{minigit, minigit.desktop, minigit.png, LICENSE, README.md}.
set -e
cd "$(dirname "$0")/.."

ARCH=$(uname -m)
NAME="MiniGit-linux-$ARCH"
OUT=target/release
STAGE="$OUT/linux/MiniGit"

cargo build --release
rm -rf "$OUT/linux"
mkdir -p "$STAGE"
cp "$OUT/minigit" "$STAGE/minigit"
strip "$STAGE/minigit" 2>/dev/null || true
cp linux/minigit.desktop "$STAGE/"
cp assets/icon-256.png "$STAGE/minigit.png"
cp LICENSE README.md "$STAGE/"

tar -C "$OUT/linux" -czf "$OUT/$NAME.tar.gz" MiniGit
(cd "$OUT" && sha256sum "$NAME.tar.gz" | cut -d' ' -f1 > "$NAME.tar.gz.sha256")
echo "$OUT/$NAME.tar.gz"

if [ "${1:-}" = "--install" ]; then
  install -Dm755 "$STAGE/minigit" "$HOME/.local/bin/minigit"
  install -Dm644 "$STAGE/minigit.png" "$HOME/.local/share/icons/hicolor/256x256/apps/minigit.png"
  install -Dm644 "$STAGE/minigit.desktop" "$HOME/.local/share/applications/minigit.desktop"
  echo "Installed to ~/.local (make sure ~/.local/bin is on your PATH)"
fi
