#!/usr/bin/env bash
# webk-smoke.sh — connector acceptance gate (docs/CONNECTOR-PLAN.md):
# Rust contract tests, then a VITE_CONNECTOR=tauri vite build of Web K,
# then the Playwright browser smoke (login -> dialogs -> open chat ->
# send round-trip) against the built dist. Any step failing exits
# nonzero (set -e). Run from the repo root.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

echo "==> [1/3] cargo test connector::"
(cd src-tauri && cargo test connector::)

echo "==> [2/3] vite build (VITE_CONNECTOR=tauri)"
(cd webk && VITE_CONNECTOR=tauri pnpm exec vite build && bun ../scripts/strip-webk-gate.mjs)

echo "==> [3/3] browser smoke (bun scripts/webk-smoke.mjs)"
bun scripts/webk-smoke.mjs

echo "==> webk-smoke: all steps passed"
