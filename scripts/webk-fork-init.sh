#!/usr/bin/env bash
# Reproduce the Web K fork: clone upstream at the pin, branch connector, apply the
# connector patch stored in this repo (scripts/webk-connector.patch).
# The fork shares history with upstream so future syncs are ordinary merges
# (see docs/CONNECTOR-PLAN.md). Run from repo root.
set -euo pipefail
PIN=9d427e7
rm -rf webk
git clone --depth 300 https://github.com/morethanwords/tweb.git webk
cd webk
git checkout $PIN
git tag upstream-$PIN
git checkout -b connector
git am ../scripts/webk-connector.patch
echo "webk/ ready: pin $PIN, branch connector, connector patch applied"
