#!/bin/bash
# Run every check that works on Linux or macOS, with bash and Python 3.
# The desktop windows and the screen saver bundle still need macOS.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"

echo "== Python compile =="
python3 -m compileall -q "$ROOT/App" "$ROOT/Tools"

echo "== unit tests =="
python3 -m unittest discover -s "$ROOT/App/tests"

if command -v node >/dev/null 2>&1; then
    echo "== JavaScript =="
    node --check "$ROOT/App/ui/app.js"
else
    echo "== JavaScript skipped: node is not installed =="
fi

echo "== shell =="
bash -n "$ROOT/Scripts/build.sh"
bash -n "$ROOT/Scripts/test.sh"

if [ "$(uname -s)" != "Darwin" ]; then
    echo "== desktop app skipped: it needs macOS =="
fi

echo "All checks pass."
