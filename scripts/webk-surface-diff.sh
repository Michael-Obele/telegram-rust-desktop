#!/usr/bin/env bash
# webk-surface-diff.sh <old-ref> <new-ref> — diff the TL method surface Web K invokes
# between two refs in webk/. Output = connector worklist (added) and deletable rows (removed).
# Run inside webk/ (any branch). Counting rule: literal invokeApi*('method') first-arg strings.
set -eu
cd "$(dirname "$0")/../webk"
OLD="${1:?usage: webk-surface-diff.sh <old-ref> <new-ref>}"
NEW="${2:?usage: webk-surface-diff.sh <old-ref> <new-ref>}"
for r in "$OLD" "$NEW"; do
  git rev-parse --verify -q "$r^{commit}" >/dev/null || { echo "ERROR: ref not found: $r (fetch it first, e.g. git fetch upstream)" >&2; exit 2; }
done
extract() {
  git grep -hoE "invokeApi[A-Za-z]*\(\s*['\"][a-zA-Z0-9_.]+" "$1" -- src 2>/dev/null | sed -E "s/.*\(\s*['\"]//" | sort -u || true
}
OLDSET=$(mktemp); NEWSET=$(mktemp)
extract "$OLD" > "$OLDSET"
extract "$NEW" > "$NEWSET"
echo "old=$OLD count=$(wc -l < "$OLDSET")  new=$NEW count=$(wc -l < "$NEWSET")"
echo "--- ADDED (connector worklist) ---"
comm -13 "$OLDSET" "$NEWSET"
echo "--- REMOVED (deletable registry rows) ---"
comm -23 "$OLDSET" "$NEWSET"
rm -f "$OLDSET" "$NEWSET"
