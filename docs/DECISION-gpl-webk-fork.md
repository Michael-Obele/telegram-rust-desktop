# Decision D13 (2026-12-11) — Fork Telegram Web K under GPLv3, Rust connector underneath

Supersedes D3 (clean-room look port) at the owner's direction.

Owner rationale (verbatim gist): plan to keep the project open source, does not care to
monetise it; if output is faster and better looking with the Web K UI, do the work.

Verified facts:
- Web K (morethanwords/tweb) is GPL-3.0-only, actively pushed. Pinned snapshot in webk/:
  commit 9d427e7 (2026-12-04), 4289 TS/TSX files, ~808k lines, shallow-clone size 193 MB in-tree.
- GPL consequence accepted: the combined shipped work (Web K fork + Rust backend + glue) is
  distributed under GPLv3 with source. No closed-source distribution of the combined work.
- Ownership of remaining original Rust/Tauri code stays as-is; licence of the whole
  distribution is GPLv3. ATTRIBUTION/GPL text ships in installers (M8).

Architecture consequence:
- Web K UI + managers stay untouched. Its MTProto worker/data layer is replaced by a Rust
  connector: Tauri commands translate TL method calls (383 distinct invoked in-tree) to TDLib
  calls and synthesize TL update objects from TDLib updates. JS side is a worker-port shim
  implementing Web K's existing proxy/worker message protocol over Tauri invoke/events.
- Connector lands incrementally: core chat subset first (auth, dialogs, history, send, media,
  reactions), long tail after. Unsupported methods return typed TL errors.
- The Svelte spike shell (src/) becomes the fallback/dev harness, not the product UI, once
  the Web K connector slice boots. Tauri frontendDist switch is a deliberate later step.

Trade-offs accepted: maintaining a SolidJS fork, recurring upstream rebase tax, GPLv3
one-way door for the combined work. Rejected: staying clean-room (slower UI parity).
