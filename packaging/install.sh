#!/usr/bin/env bash
# Install Fenovia for the current user (builds the Servo engine on first run).
set -euo pipefail
cd "$(dirname "$0")/../shell"
cargo build --release --locked
install -Dm755 target/release/fenovia "$HOME/.local/bin/fenovia"
install -Dm644 ../packaging/fenovia.desktop "$HOME/.local/share/applications/fenovia.desktop"
install -Dm644 ../packaging/fenovia.png "$HOME/.local/share/icons/hicolor/512x512/apps/fenovia.png"
echo "Fenovia installed: ~/.local/bin/fenovia"
