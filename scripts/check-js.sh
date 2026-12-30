#!/bin/bash
# Parses the scripts of the board, so that one with a syntax error is noticed before a
# browser refuses to run it. The Rust tests only search their text.
#
#   scripts/check-js.sh          every script of the board
#   scripts/check-js.sh FILE...  only these
set -euo pipefail
if [ $# -eq 0 ]; then
    # Called as `bash check-js.sh`, the name has no folder in it.
    case "$0" in
        */*) cd "${0%/*}/.." ;;
        *) cd .. ;;
    esac
    set -- crates/web/assets/*.js
    # A check that finds nothing must not look like one that passed.
    [ -e "$1" ] || { echo "No scripts found in crates/web/assets." >&2; exit 1; }
fi

if ! command -v node > /dev/null; then
    # GitHub has it. There a check that is left out must not look like one that passed.
    if [ -n "${CI:-}" ]; then
        echo "node is missing, so the scripts of the board cannot be checked." >&2
        exit 1
    fi
    echo "Not checked: the scripts of the board, because node is not installed." >&2
    exit 0
fi
bad=0
for file in "$@"; do
    node --check "$file" || { echo "Syntax error in $file" >&2; bad=1; }
done
exit $bad
