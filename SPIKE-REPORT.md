# Spike S1 report — telegram-rust-desktop (2026-12-11)

Candidate S1: Tauri 2 + Svelte 5 (Vite SPA, per D12) + Rust backend. Engine in this run:
**MockEngine** (deterministic demo data, persistent "SPIKE DEMO DATA" chip in UI) behind the
exact IPC contract in CONTRACT.md. Real tdlib-rs/TDLib was NOT linked in this run — see
Unmeasured. Nothing in this report claims real Telegram login, sync, or media bytes.

## Reference machine

Zorin OS 18.1 (Ubuntu base), GNOME on Wayland, Intel Core i7-1185G7, 8 logical CPUs visible,
WebKitGTK 2.52.6 installed, Node v26.15.0, Bun 1.4.5, cargo/rustc 1.97.1.
Browser-mode measurements used headless Chrome 158 via scripts/spike-measure.mjs —
Chrome is not WebKitGTK and proves nothing about G7 parity.

## Gate table (measured value beside every gate)

| Gate | Result | Measured evidence |
| --- | --- | --- |
| G1 Build | PASS for mock shell; real-engine bundle UNMEASURED | bunx tauri build --bundles deb wall 381.8 s (≤15 min), .deb 2.8 MB, binary 6.6 MB. tdjson not included; pinned Linux x86_64 tdlib zip is 49.8 MB upstream (plan/research.md), so a real-engine bundle must be re-measured in the tdlib spike step. |
| G2 Login | UNMEASURED (human) | Needs Michael's own api_id/api_hash + test account. Mock auth flow runs end-to-end in browser and Rust tests (16 cargo tests pass) — that is not G2 evidence. |
| G3 Sync | UNMEASURED (human) | Needs official-client comparison on a real account. Mock overlay/paging unit tests pass; no Telegram data exists in this run. |
| G4 Scroll | PARTIAL (browser mode only) | Chrome headless, scripted wheel scroll over the 10,000-message mock chat: run 1 — 59 fps avg, max frame 50 ms, 0 stalls >100 ms, max mounted rows 25. Run 2 (post-fix build) — 52 fps avg, max frame 117 ms, 2 stalls >100 ms, max mounted rows 27. Budget is ≤250 mounted rows (pass both runs) and 50 fps (pass both runs); stall rule failed marginally in run 2 under headless load. WebKitGTK scroll is UNMEASURED. Evidence: spike-evidence/measure.json (run 2), screenshots 01/02. |
| G5 Input | PARTIAL | Browser mode: Enter-send visible ✓, emoji picker insert ✓, synthetic clipboard paste created a photo bubble ("spike.png", visible in screenshot 03/04) ✓. Real clipboard permission in Tauri and IME composition are UNMEASURED (needs Michael + installed IME; composition guard code exists in Composer.svelte). |
| G6 Media | PARTIAL (UI only) | Media viewer opens from photo/video bubbles at runtime (screenshot 05, video viewer with prev/next + Download/Close). Download progress runs on the mock engine. Real media files, codecs (MP4 H.264/WebM play-pause-seek), voice playback, and a 100 MB download are UNMEASURED — fixtures are human-supplied. Q5 stays open. |
| G7 Parity | UNMEASURED | Screenshots exist for Linux browser mode only (light + dark, spike-evidence/01,02,04,05,06). No WebKitGTK GUI run, no Windows/macOS machines. No parity claim is made. |
| G8 Look port | UNMEASURED (Michael scores) | Coordinator self-check only (below). Tokens in src/app.css are INITIAL values, not verified Web K measurements (see "Web K note"). 18/20 by Michael is still owed. |

## Coordinator G8 self-check (provisional, NOT the G8 score)

1. Dialog list width token 320px, row 72px — present, unverified vs Web K.
2. Folder tabs All/Unread/Pinned/Archive — present.
3. Unread badges, pin/mute/online indicators — present.
4. Grouped bubbles (same author <3 min tightened) — present.
5. Bubble radius 18px / tail 6px, padding 6px 10px — present (tokens).
6. Sent vs received bubble colours, light + dark — present, readable in screenshots.
7. Centered 768px message column — present after forge fix F6.
8. Date separators — present ("Today" pill).
9. Ticks (single/double) + edited marker — present.
10. Reactions row + toggle + picker — present after F4.
11. Composer sticky at bottom, rounded, attach/emoji/send — present.
12. Emoji picker grid — present, closes on insert after F5.
13. Media placeholders labelled "no image bytes" — honest, present.
14. Media viewer dialog with prev/next — present.
15. Skeleton loading, empty, error+retry states — present on dialog list/chat/auth.
16. Keyboard: dialog arrows, Enter-to-send setting, Esc dialogs — present.
17. Focus-visible rings — present globally + per control.
18. Reduced-motion kill-switch — present in app.css.
19. IME composition guard (Enter blocked while composing) — code present, runtime UNMEASURED.
20. SPIKE DEMO labelling persistent — present (header chip + chat header + settings).

Self-assessment: layout mechanics mostly present; item 1/5/6 numeric fidelity to Web K is unverified.

## Web K note (why the UI is not "pulled" from Web K)

Decisions.md D3 (2026-12-10) rejected embedding/forking Web K because its GPLv3 licence would
cover the shipped product. The plan's port is clean-room: measurements (numbers) only, components
written fresh. The many first-pass UI fixes in this run (forge F4–F8) came from defects in that
fresh first pass, not from Web K itself. Additionally, this run used initial Telegram-like token
values rather than extracted Web K measurements — closing that gap is a follow-up measurement
pass (numbers only, still clean-room) followed by Michael's G8 scoring.

## Branch verdicts (decisions.md open questions)

- Q1 QR login: UNSETTLED — default Branch B (phone code + two-step only) until measured with the pinned TDLib.
- Q2 static vs dynamic tdjson: UNMEASURED — default static; no tdjson build ran.
- Q3 Linux webview G4/G5/G7: UNSETTLED — WebKitGTK was never exercised (browser-mode Chrome only). Tauri proceeds provisionally; Slint branch (S2) remains available. Do not read Branch A from this report.
- Q5 video formats: UNMEASURED — mock placeholders only; Branch B (external player) applies per format until fixtures say otherwise.

## Download ledger

- create-tauri-app template + bun dependencies (node_modules 183 MB on disk after install; bun.lock pins exact versions).
- shadcn-svelte init (preset nova) + add button,input,avatar,badge,separator,scroll-area,dialog,dropdown-menu,tooltip,skeleton via CLI from shadcn-svelte.com registry (components.json records registry).
- Extra deps added: @lucide/svelte, @tanstack/svelte-virtual, valibot, tailwindcss v4 + @tailwindcss/vite, playwright-core (measurement only, devDependency).
- tdlib-rs precompiled tdjson: NOT downloaded in this run (0 MB). No download exceeded 300 MB.

## Forge review (ui/ux/flow, correctness, security)

Panel: forge-logic, forge-security, forge-quality(+UX) as parallel subagents on Muse 1.1 Go,
merged and spot-checked by the coordinator against the code and screenshots.
Confirmed findings fixed in one fixer pass (F1–F10), then re-verified:
- F1 auth state-machine divergence TS↔Rust + broken resend → identical tables, 5-attempt lockout.
- F2 logout did not wipe frontend drafts/stores; Rust logout swallowed keychain-delete errors → drafts wiped on success, delete errors now abort logout typed.
- F3 persisted settings.json auth trusted without keychain check → startup verifies keychain presence, settings sanitized on load.
- F4 stray "+" reaction-button row on every bubble → reactions-only row, hover "+".
- F5 emoji picker stayed open → closes on insert, focus returns to composer.
- F6 message column not centered → 768px centered column.
- F7 dark dialogs nearly invisible (no surface classes) → explicit popover surface/border/shadow on Settings/MediaViewer/logout dialogs; verified readable in screenshot 06.
- F8 jump-to-bottom pill overlapped SpikePanel → panel moved bottom-left.
- F9 unvalidated casts in ipc/client.ts → Valibot schemas for those responses.
- Media viewer "runtime failure" suspicion refuted by coordinator runtime test: viewer opens (screenshot 05); earlier misses were virtualizer viewport window, not click wiring.
Verification after fixes: cargo test 16 passed; bun run build pass; svelte-check 0 errors (1 tsconfig deprecation warning); playwright runtime: auth flow, 10k chat scroll, send/emoji/paste, media viewer, dark settings all exercised.
Remaining LOW nits: video bubble shows filename both inside player and below (duration text can overlap filename); viewer transform-origin animation not captured mid-flight in evidence; G4 headless run-2 marginal stalls (above).

## Motion checklist (motion-psychology)

- Enter animations ≤160ms ease-out; keyboard-initiated panels get no decorative enter.
- Media viewer uses transform-origin from the clicked bubble rect (spatial origin).
- No celebratory motion on send success (bubble simply appears; ticks come from state).
- prefers-reduced-motion disables transitions/animations globally.
- Jump-to-bottom pill preserves scroll context while reading history (spatial consistency).

## Mobile-product-page-ui adapted subset

Applicable here (desktop messenger, min window 940px): sticky composer (=sticky buy bar analogue),
hierarchy title>preview>composer, spacing tokens, scroll-context preservation (jump pill + unread
below), one-tap emoji inserts. Inapplicable and intentionally not forced: product imagery, price/unit,
quantity selector, ratings/trust badges, PDP gallery. This app has no commerce surface.

## Unmeasured section (hard boundary on claims)

Real TDLib build/link/login (Q1/Q2/G2/G3), WebKitGTK GUI scroll/IME/parity (G4/G5/G7 in the real
webview), real media/codecs/100 MB download (G6/Q5), Windows/macOS (G7/M8), Michael's G8 score,
multi-account runtime supervision behaviour under real engines, updater, calls/stories/mini-apps/
secret chats (out of product scope per D6), screen-reader audit.
Next step to settle Q3 cheaply: run the same build in the real Tauri webview on the Linux reference
machine and repeat G4/G5 with the spike panel visible; that decides Tauri vs Slint before M1.