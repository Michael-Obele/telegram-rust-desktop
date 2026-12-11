#!/usr/bin/env bash
# webk-sync.sh — merge upstream tweb into the connector branch.
# Permanence contract (docs/CONNECTOR-PLAN.md): conflicts may ONLY occur in the touchpoint
# allowlist (apiManager.ts, apiManagerProxy.ts, src/config/state.ts).
# Any other conflict aborts the merge and exits 3.
# Usage: scripts/webk-sync.sh [upstream-ref]   (default FETCH_HEAD after fetch)
set -euo pipefail
cd "$(dirname "$0")/../webk" || exit 2
REF="${1:-FETCH_HEAD}"
case "$REF" in
  -*) echo "ERROR: ref must not start with '-': $REF" >&2; exit 2 ;;
esac
git remote get-url upstream >/dev/null 2>&1 || git remote add upstream https://github.com/morethanwords/tweb.git
git fetch --quiet upstream master || exit 2
git rev-parse --verify -q "$REF^{commit}" >/dev/null || { echo "ERROR: ref does not resolve: $REF (fetch it first, e.g. git fetch upstream)" >&2; exit 2; }
BEFORE=$(git rev-parse --short HEAD)
echo "merging $REF into $(git branch --show-current) (base $BEFORE)"
MERGE_OUT=$(mktemp)
trap 'rm -f "$MERGE_OUT"' EXIT
set +e
git merge --no-commit --no-edit "$REF" >"$MERGE_OUT" 2>&1
MERGE_EXIT=$?
set -e
CONFLICTS=$(git diff --name-only --diff-filter=U)
if [ "$MERGE_EXIT" -ne 0 ]; then
  echo "merge output (exit $MERGE_EXIT):"
  cat "$MERGE_OUT"
fi
if [ -z "$CONFLICTS" ]; then
  if [ "$MERGE_EXIT" -ne 0 ]; then
    echo "RESULT: FAIL — merge failed without conflicts (exit $MERGE_EXIT); see output above." >&2
    git merge --abort >/dev/null 2>&1 || true
    exit 2
  fi
  echo "RESULT: clean merge. Next: bash ../scripts/webk-smoke.sh gates (connector contract tests + webk build) before committing."
  exit 0
fi
echo "conflict files:"
echo "$CONFLICTS"
BAD=$(echo "$CONFLICTS" | grep -v -E '^src/lib/appManagers/apiManager\.ts$|^src/lib/apiManagerProxy\.ts$|^src/config/state\.ts$' || true)
if [ -n "$BAD" ]; then
  echo "RESULT: FAIL — conflicts outside touchpoint allowlist:"
  echo "$BAD"
  git merge --abort >/dev/null 2>&1 || true
  exit 3
fi
echo "RESULT: conflicts only in touchpoints (allowed). Resolve, run gates, then commit the merge."
exit 0
