#!/bin/bash
# Runs what CI runs, from any folder.
#
#   scripts/check.sh          fmt, the syntax of the scripts, clippy, all tests and the live test
#   scripts/check.sh --quick  skip tests that start a lock
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
    echo "Usage: scripts/check.sh [--quick]" >&2
}

case $# in
    0) quick=false ;;
    1)
        case "$1" in
            --quick) quick=true ;;
            *) usage; exit 2 ;;
        esac
        ;;
    *) usage; exit 2 ;;
esac

cargo fmt --check
scripts/check-js.sh
python3 scripts/module-map.py --check
cargo clippy --all-targets --locked -- -D warnings
if [ "$quick" = true ]; then
    cargo test --locked -- --skip needs_lock
else
    cargo test --locked
    # The built program, used like a new user would.
    cargo build --locked
    scripts/live-test.sh target/debug/conyard
fi
