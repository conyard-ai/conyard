#!/bin/bash
# Uses Conyard the way a new user would: the built program, an empty home for its data,
# a new project, and one whole task. A fake agent does the work, so no model is called.
#
#   scripts/live-test.sh                  builds and tests this copy
#   scripts/live-test.sh path/to/conyard  tests a program that is already built
set -euo pipefail
cd "$(dirname "$0")/.."
source_dir=$PWD

if [ $# -gt 0 ]; then
    built=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
else
    cargo build --release --locked
    built=$source_dir/target/release/conyard
fi

place=$(mktemp -d)
trap 'rm -rf "$place"' EXIT
export CONYARD_HOME=$place/home
mkdir -p "$place/bin" "$place/home" "$place/project/tests"
cp "$built" "$place/bin/conyard"
cp "$source_dir/crates/cli/tests/fake_agent.py" "$place/bin/fake-agent"
chmod +x "$place/bin/fake-agent"
conyard=$place/bin/conyard

worker() {
    printf '[[workers]]\nname = "%s"\ncli = "opencode"\nmodel = "fake/%s"\nprogram = "%s"\n' \
        "$1" "$1" "$place/bin/fake-agent"
}
{ worker fix; worker claim; worker forge; } > "$CONYARD_HOME/settings.toml"

step() { printf '\n== %s\n' "$1"; }
# Runs a command, shows its output, and compares its exit code and one expected text.
expect() {
    local code=$1 text=$2 out got=0
    shift 2
    out=$("$@" 2>&1) || got=$?
    printf '%s\n' "$out"
    if [ "$got" != "$code" ] || [[ $out != *"$text"* ]]; then
        printf '\nLIVE TEST FAILED: wanted exit %s and "%s", got exit %s\n' "$code" "$text" "$got"
        exit 1
    fi
}

step "The program starts"
expect 0 "conyard" "$conyard" --version

cd "$place/project"
git init -q -b main
git config user.name test
git config user.email test@localhost
printf 'def add(a, b):\n    return a - b\n' > calc.py
printf '__pycache__/\n' > .gitignore
touch tests/__init__.py
cat > tests/test_calc.py <<'PY'
import unittest
from calc import add


class CalcTests(unittest.TestCase):
    def test_zero(self):
        self.assertEqual(add(0, 0), 0)
PY
cat > "$place/task.toml" <<'TOML'
goal = "add adds its two numbers"
done_when = "A new test shows that add(2, 3) is 5."
paths = ["calc.py"]
kind = "code"
bug = true
TOML

step "A new project is set up"
expect 0 "unittest" "$conyard" init
git add -A
git commit -qm "A small project"

step "Nothing runs before approval"
expect 2 "conyard enable" "$conyard" run "$place/task.toml" --worker fix
expect 0 "Enabled" "$conyard" enable --yes
expect 0 "1 tests pass" "$conyard" check

step "Good work is verified"
expect 0 "VERIFIED" "$conyard" run "$place/task.toml" --worker fix

step "The project itself is untouched, and the patch applies"
[ -z "$(git status --porcelain)" ] || { echo "LIVE TEST FAILED: the project changed"; exit 1; }
git apply "$(ls -t "$CONYARD_HOME"/runs/*/1/changes.patch | head -1)"
expect 0 "OK" python3 -m unittest discover -s tests -t .
git stash -q -u

step "False claims and forged results are rejected"
expect 1 "the agent changed nothing" "$conyard" run "$place/task.toml" --worker claim
expect 1 "stopped before its own summary" "$conyard" run "$place/task.toml" --worker forge

step "Nothing is left behind"
[ -z "$(find "$CONYARD_HOME/work" -mindepth 2 -print -quit)" ] ||
    { echo "LIVE TEST FAILED: work folders remain"; exit 1; }

printf '\nLIVE TEST PASSED\n'
