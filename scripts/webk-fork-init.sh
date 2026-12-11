#!/usr/bin/env bash
# Reproduce the Web K fork: clone upstream at the pin, branch connector, apply the
# connector patch stored in this repo (scripts/webk-connector.patch).
# The fork shares history with upstream so future syncs are ordinary merges
# (see docs/CONNECTOR-PLAN.md). Run from repo root.
# The pin is fetched BY SHA with depth (git fetch --depth 300 origin $PIN, then
# checkout FETCH_HEAD) so pins older than the shallow clone boundary still work.
set -euo pipefail
PIN="9d427e7"
PIN_FULL="${1:-9d427e76a688569596e495ab43873bf05513c45e}"  # full SHA: fetch-by-short-SHA is fatal on GitHub
rm -rf webk
git clone --depth 300 --no-checkout https://github.com/morethanwords/tweb.git webk
cd webk
git fetch --depth 300 origin "$PIN_FULL"
git checkout FETCH_HEAD
git tag "upstream-$PIN"
git checkout -b connector
git am ../scripts/webk-connector.patch
if [ ! -f .env.local ]; then
  # Seed gitignored local env with upstream PUBLIC demo defaults so a fresh
  # clone builds/bootable out of the box (upstream .env ships commented out;
  # missing VITE_VERSION crashes boot). Replace API_ID/API_HASH with your own
  # from my.telegram.org/apps. Demo values are Telegram public demo app creds.
  cat > .env.local <<'EOF'
VITE_API_ID=1025907
VITE_API_HASH=452b0359b988148995f22ff0f4229750
VITE_PUSH_SERVER_KEY=BB3JzmQIBTl8ZdTmLzhkZVnoYxoSvUmCe1CqqF53u2j0WbEFo2m--mOBagroDFdqMeESfz3ue1Z1e5PTIxMYH_g
VITE_VERSION=2.3
VITE_VERSION_FULL=2.3 (687)
VITE_BUILD=687
VITE_LANG_PACK_VERSION=378801
VITE_MTPROTO_WORKER=1
VITE_MTPROTO_SW=
VITE_MTPROTO_HTTP=
VITE_MTPROTO_HTTP_UPLOAD=
VITE_MTPROTO_AUTO=1
VITE_MTPROTO_HAS_HTTP=1
VITE_MTPROTO_HAS_WS=1
VITE_SAFARI_PROXY_WEBSOCKET=
PRODUCTION_BUILD_VERSION=2.1.4
EOF
fi
echo "webk/ ready: pin $PIN, branch connector, connector patch applied"
