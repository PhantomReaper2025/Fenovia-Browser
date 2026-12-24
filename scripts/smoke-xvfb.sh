#!/usr/bin/env bash
# Headless smoke test + screenshot for Fenovia under Xvfb (requires xvfb-run,
# xdotool, and ImageMagick `import`). Uses a throwaway config dir so it never
# touches the user's real state.json.
#
# Usage: scripts/smoke-xvfb.sh <output.png> [fenovia args...]
#   FENOVIA_BIN=/path/to/fenovia scripts/smoke-xvfb.sh docs/shot.png
#   scripts/smoke-xvfb.sh docs/settings.png fenovia://settings
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${FENOVIA_BIN:-$ROOT/shell/target/release/fenovia}"
if [[ $# -lt 1 ]]; then
  echo "usage: $0 <output.png> [fenovia args...]" >&2
  exit 2
fi
OUT="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
shift
if [[ ! -x "$BIN" ]]; then
  echo "missing executable: $BIN (run: cd shell && cargo build --release --locked)" >&2
  exit 2
fi
for tool in xvfb-run xdotool import; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "missing tool: $tool" >&2
    exit 2
  fi
done

CONFIG_DIR="$(mktemp -d /tmp/fenovia-smoke-config.XXXXXX)"
RUNTIME_DIR="$(mktemp -d /tmp/fenovia-smoke-runtime.XXXXXX)"
LOG="${FENOVIA_SMOKE_LOG:-/tmp/fenovia-smoke.log}"
chmod 700 "$RUNTIME_DIR"
trap 'rm -rf "$CONFIG_DIR" "$RUNTIME_DIR"' EXIT

export FENOVIA_BIN="$BIN"
export FENOVIA_OUT="$OUT"
export FENOVIA_SMOKE_LOG="$LOG"
if [[ $# -gt 0 ]]; then
  export FENOVIA_ARGS_B64="$(printf '%s\n' "$@" | base64 -w0)"
else
  export FENOVIA_ARGS_B64=""
fi
export XDG_CONFIG_HOME="$CONFIG_DIR/config"
export XDG_RUNTIME_DIR="$RUNTIME_DIR"
export LIBGL_ALWAYS_SOFTWARE=1
export FENOVIA_STILL=1

xvfb-run -a -s "-screen 0 1280x800x24" bash -s <<'INNER'
set -euo pipefail
if [[ -n "$FENOVIA_ARGS_B64" ]]; then
  mapfile -t args < <(printf '%s' "$FENOVIA_ARGS_B64" | base64 -d)
else
  args=()
fi
"$FENOVIA_BIN" "${args[@]}" >"$FENOVIA_SMOKE_LOG" 2>&1 &
pid=$!
cleanup() {
  if kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
}
trap cleanup EXIT

found=0
for _ in $(seq 1 120); do
  if ! kill -0 "$pid" 2>/dev/null; then
    echo "fenovia exited before showing a window" >&2
    cat "$FENOVIA_SMOKE_LOG" >&2
    exit 1
  fi
  if xdotool search --onlyvisible --name "Fenovia" >/dev/null 2>&1; then
    found=1
    break
  fi
  sleep 0.25
done
if [[ "$found" != 1 ]]; then
  echo "timed out waiting for Fenovia window" >&2
  cat "$FENOVIA_SMOKE_LOG" >&2
  exit 1
fi
sleep "${FENOVIA_SMOKE_SETTLE:-2}"
xdotool search --onlyvisible --name "Fenovia" getwindowgeometry | head -5 || true
import -window root "$FENOVIA_OUT"
if [[ -s "$FENOVIA_SMOKE_LOG" ]]; then
  echo "--- fenovia log ---" >&2
  cat "$FENOVIA_SMOKE_LOG" >&2
fi
echo "saved screenshot: $FENOVIA_OUT"
INNER
