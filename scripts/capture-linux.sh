#!/usr/bin/env bash
# Headless Linux screenshot of MiniGit (Xvfb + xdotool + ImageMagick).
#
#   scripts/capture-linux.sh OUT.png WIDTH HEIGHT [KEY ...] -- REPO
#
# Keys are xdotool key names sent after the first frame (e.g. a 3 shift+n).
# Environment: THEME=Dark|Light, BIN=path/to/minigit, WAIT=seconds before input,
# MINIGIT_VIEW=history|preferences|clone. Uses an isolated settings profile and
# ignores the global git config. Make a repository with scripts/demo-repo.sh.
set -euo pipefail
out=$1 width=$2 height=$3
shift 3
keys=()
while [ $# -gt 0 ] && [ "$1" != "--" ]; do keys+=("$1"); shift; done
[ "${1:-}" = "--" ] && shift
bin=${BIN:-target/debug/minigit}
profile=$(mktemp -d)
trap 'rm -rf "$profile"' EXIT
printf '{"window":"(inner_size_points:Some((x:%s.0,y:%s.0)))","app":"(theme:%s,auto_update:false,reopen_last:false,tools_detected:true)"}' \
  "$width" "$height" "${THEME:-Dark}" > "$profile/app.ron"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export MINIGIT_STORAGE_PATH="$profile/app.ron" OUT="$out" BIN="$bin" WAIT="${WAIT:-6}" KEYS="${keys[*]:-}"
xvfb-run -a -s "-screen 0 ${width}x${height}x24" bash -c '
  "$BIN" "$@" & pid=$!
  sleep "$WAIT"
  # No window manager: focus the window explicitly so it receives key events.
  xdotool search --sync --onlyvisible --class minigit windowfocus --sync >/dev/null 2>&1 || true
  xdotool mousemove $(( '"$width"' - 400 )) 16 click 1; sleep 0.5
  for k in $KEYS; do xdotool key --delay 80 "$k"; sleep 0.7; done
  sleep 1.5
  import -window root "$OUT"
  kill "$pid"' _ "$@"
