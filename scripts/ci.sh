#!/usr/bin/env bash
# Local CI for Fenovia: release build and tests, with Cargo.lock held fixed.
#
# Usage: scripts/ci.sh
#   CARGO_TARGET_DIR and CARGO_NET_OFFLINE are honored if set; neither is set here.
#
# Not included on purpose:
#   cargo fmt --check  not clean today: 8 differences, all in shell/src/downloads.rs
#   cargo clippy       never verified here: it would first check all of Servo
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT/shell"
rustc --version
cargo --version
cargo build --release --locked
cargo test --release --locked
echo "ci: PASS"
