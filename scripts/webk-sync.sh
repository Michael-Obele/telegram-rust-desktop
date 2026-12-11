#!/usr/bin/env bash
# webk-sync.sh — merge upstream tweb into the connector branch.
# Permanence contract (docs/CONNECTOR-PLAN.md): conflicts may ONLY occur in the two
# touchpoint files. Any other conflict aborts the merge and exits 3.
# Usage: scripts/webk-sync.sh [upstream-ref]   (default FETCH_HEAD after fetch)
set -u
cd "$(dirname "$0")/../webk" || exit 2
git remote get-url upstream >/dev/null 2>&1 || git remote add upstream https://github.com/morethanwords/tweb.git
git fetch --quiet upstream master || exit 2
REF="${1:-FETCH_HEAD}"
BEFORE=$(git rev-parse --short HEAD)
echo "merging $REF into $(git branch --show-current) (base $BEFORE)"
git merge --no-commit --no-edit "$REF" >/dev/null 2>&1
CONFLICTS=$(git diff --name-only --diff-filter=U)
if [ -z "$CONFLICTS" ]; then
  echo "RESULT: clean merge. Next: bash ../scripts/webk-smoke.sh equivalent gates (connector contract tests + webk build) before committing."
  exit 0
fi
echo "conflict files:"
echo "$CONFLICTS"
BAD=$(echo "$CONFLICTS" | grep -v -E '^src/lib/appManagers/apiManager\.ts$|^src/lib/apiManagerProxy\.ts$' || true)
if [ -n "$BAD" ]; then
  echo "RESULT: FAIL — conflicts outside touchpoint allowlist:"
  echo "$BAD"
  git merge --abort
  exit 3
fi
echo "RESULT: conflicts only in touchpoints (allowed). Resolve, run gates, then commit the merge."
exit 0
