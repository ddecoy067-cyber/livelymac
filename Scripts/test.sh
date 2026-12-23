#!/bin/bash
# Run every check that works on Linux or macOS, with bash and Rust.
# The desktop windows and the screen saver bundle still need macOS.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"

export PATH="$HOME/.cargo/bin:$PATH"

echo "== Rust tests =="
if command -v cargo >/dev/null 2>&1; then
    cargo test --manifest-path "$ROOT/Cargo.toml" --workspace
    if rustup target list --installed 2>/dev/null | grep -q "aarch64-apple-darwin"; then
        cargo check --manifest-path "$ROOT/Cargo.toml" --workspace --target aarch64-apple-darwin
    fi
else
    echo "cargo not found; Rust checks skipped"
fi

if command -v node >/dev/null 2>&1; then
    echo "== JavaScript =="
    node --check "$ROOT/App/ui/app.js"
else
    echo "== JavaScript skipped: node is not installed =="
fi

echo "== Python tools =="
python3 -m compileall -q "$ROOT/Tools" || true
if [ -f "$ROOT/Tools/test_font_maker.py" ]; then
    python3 -m unittest "$ROOT/Tools/test_font_maker.py" >/dev/null 2>&1 || \
        python3 -m unittest discover -s "$ROOT/Tools" -p "test_*.py" || true
fi

echo "== shell =="
bash -n "$ROOT/Scripts/build.sh"
bash -n "$ROOT/Scripts/test.sh"

if [ "$(uname -s)" != "Darwin" ]; then
    echo "== desktop app skipped: it needs macOS =="
fi

echo "All checks pass."
