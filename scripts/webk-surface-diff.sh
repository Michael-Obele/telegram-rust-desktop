#!/usr/bin/env bash
# webk-surface-diff.sh <old-ref> <new-ref> — diff the TL method surface Web K invokes
# between two refs in webk/. Output = connector worklist (added) and deletable rows (removed).
# Run inside webk/ (any branch). Counting rule: BOTH the literal
# invokeApi*('method') first-arg strings AND the
# invokeApiSingleProcess({method: 'method'}) object form (DOTALL, so the
# object may span lines), extracted by python3 over git-archive temp trees.
# src/tests and src/vendor are excluded.
set -euo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../webk"
OLD="${1:?usage: webk-surface-diff.sh <old-ref> <new-ref>}"
NEW="${2:?usage: webk-surface-diff.sh <old-ref> <new-ref>}"
for r in "$OLD" "$NEW"; do
  git rev-parse --verify -q "$r^{commit}" >/dev/null || { echo "ERROR: ref not found: $r (fetch it first, e.g. git fetch upstream)" >&2; exit 2; }
done
TMPROOT=$(mktemp -d)
trap 'rm -rf "$TMPROOT"' EXIT
extract() {
  # $1 = ref, $2 = destination directory (filled from git archive of src/)
  mkdir -p "$2"
  git archive "$1" src | tar -x -C "$2"
  python3 - "$2" <<'PY'
import os
import re
import sys

root = sys.argv[1]
literal = re.compile(r"invokeApi[A-Za-z]*\s*\(\s*['\"]([A-Za-z0-9_.]+)['\"]", re.DOTALL)
object_form = re.compile(
    r"invokeApiSingleProcess\s*\(\s*\{\s*method\s*:\s*['\"]([A-Za-z0-9_.]+)['\"]",
    re.DOTALL,
)
extensions = (".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs")
methods = set()
for dirpath, dirnames, filenames in os.walk(root):
    rel = os.path.relpath(dirpath, root)
    parts = [] if rel == "." else rel.split(os.sep)
    # Exclude src/tests and src/vendor entirely.
    if parts[:2] in (["src", "tests"], ["src", "vendor"]):
        dirnames[:] = []
        continue
    if parts == ["src"]:
        dirnames[:] = [d for d in dirnames if d not in ("tests", "vendor")]
    for name in filenames:
        if not name.endswith(extensions):
            continue
        try:
            with open(os.path.join(dirpath, name), encoding="utf-8", errors="ignore") as fh:
                text = fh.read()
        except OSError:
            continue
        methods.update(literal.findall(text))
        methods.update(object_form.findall(text))
if methods:
    sys.stdout.write("\n".join(sorted(methods)) + "\n")
PY
}
extract "$OLD" "$TMPROOT/old" > "$TMPROOT/old.txt"
extract "$NEW" "$TMPROOT/new" > "$TMPROOT/new.txt"
echo "old=$OLD count=$(wc -l < "$TMPROOT/old.txt")  new=$NEW count=$(wc -l < "$TMPROOT/new.txt")"
echo "--- ADDED (connector worklist) ---"
comm -13 "$TMPROOT/old.txt" "$TMPROOT/new.txt"
echo "--- REMOVED (deletable registry rows) ---"
comm -23 "$TMPROOT/old.txt" "$TMPROOT/new.txt"
