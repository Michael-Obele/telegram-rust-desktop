# Connector plan — Web K drop-in replacement that survives upstream UI churn (LOCKED 2026-12-11)

Status: locked. Supersedes the frontend-shell parts of plan/architecture.md; licence direction is
D13 (docs/DECISION-gpl-webk-fork.md, GPLv3 fork). Seam evidence: CONNECTOR-SEAM.md (696 lines).
Correction to earlier counts: Web K invokes 443 unique TL methods literally (568 including the
invokeApiSingleProcess object form), not 383. MVP subset is ~45 (CONNECTOR-SEAM.md section 7).

## The problem, measured (upstream tweb, 180 days, 849-fetched-commit window)

| Area | Commits / 180d | File touches | Meaning for us |
| --- | --- | --- | --- |
| src/components | 555 | 5678 | UI churns constantly — must cost us zero |
| src/scss | 161 | 686 | Styling churns — zero cost required |
| src/lib/appManagers | 257 | 743 | Managers churn — must flow through untouched |
| src/config | 56 | 77 | Defaults churn — acceptable, mergeable |
| src/lib/apiManagerProxy.ts | 26 | 26 | One of our two touchpoints lives here |
| src/lib/mtproto | 18 | 58 | Transport is 30x calmer than UI |
| src/lib/superMessagePort.ts | 7 | 7 | Realm protocol is very calm |

Telegram-side stability (researched): MTProto API evolves by TL layers (~layer 180 at time of
writing); methods are added, then deprecated, then removed after a 6–12 month window; clients
handle layer bumps centrally (tg-on.com MTProto article; core.telegram.org schema). TDLib absorbs
layer bumps in its own upgrades — our connector pins Web K snapshot layer + TDLib version together.

## Permanence thesis

Hook BELOW the churn. Managers (257 commits/180d) and UI (555) sit above one function:
ApiManager.invokeApi (webk/src/lib/appManagers/apiManager.ts:1000). If the connector replaces only
networker acquisition inside that path (fake networker -> Rust tl_invoke) plus one realm branch in
ApiManagerProxy.registerWorker (webk/src/lib/apiManagerProxy.ts:1163, mirroring the existing
Modes.noWorker loopback), then:

- Every upstream UI/SCSS/manager change merges with zero connector edits (files untouched).
- A new TL method upstream starts calling costs exactly one Rust registry row.
- Upstream dropping the worker realm (Modes.noWorker trend) does not break us: the fake-networker
  hook is realm-agnostic.

"Drop-in" done-when (checkable): given a newer upstream pin, (a) connector commits replay with
conflicts ONLY in the three touchpoint files, (b) scripts/webk-surface-diff.sh output lists every
added/removed TL method, (c) Rust contract tests + Web K smoke (login -> dialogs -> history ->
send round-trip on mock) pass. If (a) ever fails outside touchpoints, the plan has failed loudly,
not silently — that is the permanence mechanism.

## Connector-owned files (the entire blast radius)

NEW files (upstream never touches these):
- webk/src/lib/connectors/tauriBridge.ts — Tauri invoke/listen wrappers + browser-mock fallback.
- webk/src/lib/connectors/tauriNetworker.ts — fake networker: wrapApiCall -> tl_invoke bridge;
  registers the updates callback ApiManager already uses (setUpdatesProcessor path).
- connector/ (repo root) — Rust-side registry/fixtures live with src-tauri; fixtures JSON shared
  with the JS smoke harness.

Edited upstream files (three small functions — grown from two by forge fix 2026-12-11):
- webk/src/lib/appManagers/apiManager.ts — getNetworker early-return when connector enabled
  (VITE_CONNECTOR env, default off; plain upstream web build unchanged).
- webk/src/lib/apiManagerProxy.ts — registerWorker Tauri/in-process branch.
- webk/src/config/state.ts — connector builds seed phone auth (authStateSignIn) instead of the
  desktop QR default; one conditional, inert without the connector flag.

## Rust connector design

- Command tl_invoke({method, params}) -> TL-shaped JSON result, dispatched through a data-driven
  registry in src-tauri/src/connector/. Each row: TL method -> translation to Engine/TDLib calls ->
  TL result constructor (shared helpers build TL user/chat/peer/message objects once).
- Unknown/unimplemented method -> typed RPC error that invokeApi's existing wrapper surfaces as a
  normal API error. NEVER emit 303/401-other-DC/420/500 shapes (seam map: those trigger retry/DC
  branches in invokeApi and would loop).
- Updates synthesizer: emits TL Updates envelopes ({_:updates, updates, users, chats, date, seq})
  with monotonic pts/seq per account into the same callback real transport uses
  (networkerFactory.updatesProcessor). A pts gap parks updates in Web K's difference loop — the
  synthesizer owns that contract (apiUpdatesManager), tested by contract fixtures.
- Auth: seed phone auth at connector init (override QR default state.ts:661-663 via connector
  config); account.getPassword/checkPassword intercepted at the PasswordManager seam — mock accepts
  any proof in spike; real TDLib path uses TDLib password check (no SRP round-trip through TL JSON).
- Layer pin: const TL_LAYER in connector registry = layer of the Web K pin. Bump procedure =
  Web K pin bump + TDLib bump + surface-diff worklist, one commit each.

## Sync system (what makes it permanent in practice)

- Fork hygiene: webk/ is its own git repo SHARING HISTORY with upstream (a snapshot commit with
  no merge base makes every future sync conflict everywhere — drill-proven 2026-12-11 and fixed).
  Tag upstream-9d427e7 sits on the real upstream commit; branch connector carries ONLY connector
  commits (new files + 2 touchpoints) cherry-picked onto it. scripts/webk-connector.patch in this
  repo reproduces those commits on a fresh clone (scripts/webk-fork-init.sh).
  scripts/webk-fork-init.sh reproduces webk/ from upstream at the pin for a fresh clone.
- scripts/webk-sync.sh: fetch upstream master, merge into connector branch, print conflict files;
  FAILS if any conflict file is outside the touchpoint allowlist (the three edited files).
- scripts/webk-surface-diff.sh <old-pin> <new-pin>: diffs the invokeApi method set between pins;
  output is the connector worklist (added methods to implement, removed methods to delete rows for).
- Contract fixtures connector/fixtures/<method>.json: request params + required response shape
  (TL type tags and required fields). Rust tests assert every registry row's output shape; the JS
  smoke asserts the same fixtures through the fake networker. Shared fixtures = one source of truth.
- Smoke gate scripts/webk-smoke.sh: vite build Web K with VITE_CONNECTOR=tauri, serve, Playwright:
  boot -> phone login (mock) -> dialog list renders -> open chat -> send -> message appears via
  synthesized update. This is the rebase acceptance test.

## Method roadmap

MVP-45 (CONNECTOR-SEAM.md section 7): auth (sendCode/signIn/getPassword/checkPassword/exportLoginToken
stub), account.getWebAuthorizations stub, messages.getDialogs/getHistory/sendMessage/readHistory/
getPeerPhotos etc., updates.getDifference stub-safe. Long tail (remaining ~500): rows added as
surface-diff or feature work demands; unimplemented methods degrade to typed errors, never crashes,
never fake success.

## Nonstop task graph (phase 2)

- C1 Fork hygiene: base snapshot commit + tag + connector branch in webk/; root .gitignore webk/;
  webk-fork-init.sh. Evidence: git log in webk/ shows tag; fresh-clone script reproduces pin.
- C2 Rust registry skeleton + MVP batch 1 (auth + getDialogs + getHistory + sendMessage) with
  fixture tests. Evidence: cargo test green incl. connector tests; fixtures pass.
- C3 JS fake networker + Bridge + two touchpoint edits behind VITE_CONNECTOR. Evidence: webk
  typecheck/build green with flag on and off.
- C4 Updates synthesizer (pts/seq) + send/receive round-trip. Evidence: smoke script green in
  browser preview against JS-mock bridge; dialog list + sent message visible.
- C5 Sync system: webk-sync.sh + surface-diff + first rebase drill against current upstream HEAD.
  Evidence: drill report lists conflicts (expected: touchpoints only) and method delta.
- C6 Tauri integration: frontendDist switch plan + boot Web K build in Tauri window (WebKitGTK =
  real G4/G5/G7 evidence at last). Evidence: deb builds; GUI-run gate numbers recorded.
- C7 Forge review of connector diff (logic/security — fake networker is a trust boundary).
- Parked (human): real TDLib link + login (G2/G3), IME pass (G5), Michael G8-equivalent scoring
  of the real Web K UI, Windows/macOS (G7/G8).

## Honest limits

Web K's invokeApi layer is internal, not a public stable API — permanence is engineered (minimal
touchpoints + loud failure + surface-diff automation), not guaranteed by upstream. appManagers churn
(257/180d) can still move internals around getNetworker; contract tests are the tripwire. No
precedent was found of a tweb fork replacing the backend (searches returned unrelated proxy
projects) — this architecture is our design, evidenced from the seam map, not copied practice.