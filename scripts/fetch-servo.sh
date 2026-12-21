#!/usr/bin/env bash
# Fetch the pinned Servo engine build Fenovia renders with.
# Servo is MPL-2.0, from https://github.com/servo/servo
set -euo pipefail

SERVO_VERSION="v0.9.0"
SERVO_SHA256="c4426acafa27794883e852bda70a68abf04e26dbe1ffe8d8099571bba3bac9ab"
ARCHIVE="servo-x86_64-linux-gnu.tar.gz"
URL="https://github.com/servo/servo/releases/download/${SERVO_VERSION}/${ARCHIVE}"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$ROOT/vendor"
cd "$ROOT/vendor"

if [ -x servo/servoshell ]; then
  echo "Servo already present: vendor/servo/servoshell"
  exit 0
fi

echo "Downloading Servo ${SERVO_VERSION} ..."
curl -fL -o "$ARCHIVE" "$URL"
echo "${SERVO_SHA256}  ${ARCHIVE}" | sha256sum -c -
tar xzf "$ARCHIVE"
rm -f "$ARCHIVE"
echo "Done. Engine: vendor/servo/servoshell"
echo "System libraries needed on Debian/Ubuntu:"
echo "  sudo apt-get install libgstreamer1.0-0 libgstreamer-plugins-base1.0-0 libgstreamer-plugins-bad1.0-0"
