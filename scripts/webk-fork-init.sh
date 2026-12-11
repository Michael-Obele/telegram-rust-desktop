#!/usr/bin/env bash
# Reproduce the pinned Web K fork snapshot into webk/ (see docs/CONNECTOR-PLAN.md).
set -euo pipefail
PIN=9d427e7
rm -rf webk
git clone --depth 1 https://github.com/morethanwords/tweb.git webk
cd webk
git checkout $PIN
rm -rf .git
git init -q -b connector
git add -A
git commit -qm 'upstream snapshot 9d427e7 (2026-12-04)'
git tag upstream-9d427e7
echo "webk/ ready at pin $PIN on branch connector"
