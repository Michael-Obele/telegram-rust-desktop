#!/usr/bin/env bash
# Reproduce the Web K fork: clone upstream at the pin, branch connector, apply the
# connector patch stored in this repo (scripts/webk-connector.patch).
# The fork shares history with upstream so future syncs are ordinary merges
# (see docs/CONNECTOR-PLAN.md). Run from repo root.
# The pin is fetched BY SHA with depth (git fetch --depth 300 origin $PIN, then
# checkout FETCH_HEAD) so pins older than the shallow clone boundary still work.
set -euo pipefail
PIN="${1:-9d427e7}"
rm -rf webk
git clone --depth 300 --no-checkout https://github.com/morethanwords/tweb.git webk
cd webk
git fetch --depth 300 origin "$PIN"
git checkout FETCH_HEAD
git tag "upstream-$PIN"
git checkout -b connector
git am ../scripts/webk-connector.patch
echo "webk/ ready: pin $PIN, branch connector, connector patch applied"
