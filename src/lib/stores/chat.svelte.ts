import type { DialogSummary, Message, MessageMedia } from "../ipc/types";
import { appStore, errorMessage } from "./app.svelte";
import { dialogsStore } from "./dialogs.svelte";

const DRAFT_KEY = "tg-drafts-v1";
function loadDrafts(): Record<string, string> {
  try { const raw = localStorage.getItem(DRAFT_KEY); if (raw) return JSON.parse(raw) as Record<string, string>; } catch { /* ignore */ }
  return {};
}
function saveDrafts(d: Record<string, string>) {
  try { localStorage.setItem(DRAFT_KEY, JSON.stringify(d)); } catch { /* ignore */ }
}

export interface FailedSend { chatId: string; text: string; replyToId: string | null; media?: MessageMedia }

export class ChatStore {
  openChatId: string | null = $state(null);
  openDialog: DialogSummary | null = $state(null);
  messages: Message[] = $state([]);
  loading: boolean = $state(false);
  loadingOlder: boolean = $state(false);
  hasOlder: boolean = $state(false);
  error: string | null = $state(null);
  replyTo: Message | null = $state(null);
  editing: Message | null = $state(null);
  drafts: Record<string, string> = $state(loadDrafts());
  failed: FailedSend | null = $state(null);
  scrollRequest: { type: "oldest" | "bottom"; nonce: number } = $state({ type: "bottom", nonce: 0 });

  setDraft(chatId: string, text: string) {
    if (!chatId) return;
    const next = { ...this.drafts };
    if (text) next[chatId] = text; else delete next[chatId];
    this.drafts = next; saveDrafts(next);
  }
  draftFor(chatId: string): string { return this.drafts[chatId] ?? ""; }

  reset() {
    this.openChatId = null;
    this.openDialog = null;
    this.messages = [];
    this.loading = false;
    this.loadingOlder = false;
    this.hasOlder = false;
    this.error = null;
    this.replyTo = null;
    this.editing = null;
    this.drafts = {};
    this.failed = null;
    this.scrollRequest = { type: "bottom", nonce: this.scrollRequest.nonce + 1 };
  }

  async openChat(dialog: DialogSummary) {
    const c = appStore.client; if (!c) return;
    this.openChatId = dialog.chatId; this.openDialog = dialog;
    this.messages = []; this.error = null; this.replyTo = null; this.editing = null; this.failed = null;
    this.loading = true; this.hasOlder = false;
    dialogsStore.markRead(dialog.chatId);
    // keep a fresh copy of the dialog summary
    const fresh = dialogsStore.items.find((x) => x.chatId === dialog.chatId);
    if (fresh) this.openDialog = fresh;
    try {
      const limit = dialog.chatId === "c-spike-10k" ? 80 : 60;
      const page = await c.chatHistoryLoad({ chatId: dialog.chatId, beforeId: null, limit });
      this.messages = page;
      this.hasOlder = page.length >= limit;
      appStore.online = true;
      this.scrollRequest = { type: "bottom", nonce: this.scrollRequest.nonce + 1 };
    } catch (e) {
      this.error = errorMessage(e); appStore.online = false; appStore.error = errorMessage(e);
    } finally { this.loading = false; }
  }

  async loadOlder(limit = 80): Promise<number> {
    const c = appStore.client;
    if (!c || !this.openChatId || this.loadingOlder || !this.hasOlder || this.messages.length === 0) return 0;
    const beforeId = this.messages[0].id;
    this.loadingOlder = true;
    try {
      const page = await c.chatHistoryLoad({ chatId: this.openChatId, beforeId, limit });
      if (page.length === 0) { this.hasOlder = false; return 0; }
      // de-dupe by id, prepend
      const existing = new Set(this.messages.map((m) => m.id));
      const fresh = page.filter((m) => !existing.has(m.id));
      if (fresh.length === 0) { this.hasOlder = false; return 0; }
      this.messages = [...fresh, ...this.messages];
      this.hasOlder = page.length >= limit;
      return fresh.length;
    } catch (e) {
      this.error = errorMessage(e); return 0;
    } finally { this.loadingOlder = false; }
  }

  async jumpToOldest() {
    // Load every older page (bounded), then ask the timeline to scroll to index 0.
    let added = 0; let guard = 0;
    while (this.hasOlder && guard < 300) {
      guard++;
      const n = await this.loadOlder(500);
      added += n;
      if (n === 0) break;
    }
    void added;
    this.scrollRequest = { type: "oldest", nonce: this.scrollRequest.nonce + 1 };
  }
  requestBottom() { this.scrollRequest = { type: "bottom", nonce: this.scrollRequest.nonce + 1 }; }

  upsert(m: Message) {
    if (m.chatId !== this.openChatId) return;
    const idx = this.messages.findIndex((x) => x.id === m.id);
    if (idx >= 0) this.messages[idx] = m;
    else this.messages = [...this.messages, m];
  }
  remove(messageId: string) {
    this.messages = this.messages.filter((x) => x.id !== messageId);
    if (this.replyTo?.id === messageId) this.replyTo = null;
    if (this.editing?.id === messageId) this.editing = null;
  }
  findById(id: string | null): Message | null {
    if (!id) return null;
    return this.messages.find((x) => x.id === id) ?? null;
  }

  async send(text: string, media?: MessageMedia) {
    const c = appStore.client;
    if (!c || !this.openChatId) return;
    const chatId = this.openChatId;
    const trimmed = text.trim();
    if (!trimmed && !media) return;
    const replyToId = this.replyTo?.id ?? null;
    if (this.editing) {
      try {
        const updated = await c.messageEdit({ messageId: this.editing.id, text: trimmed });
        this.upsert(updated); this.editing = null; this.failed = null;
        this.setDraft(chatId, "");
      } catch (e) {
        this.failed = { chatId, text: trimmed, replyToId: null };
        appStore.error = errorMessage(e);
      }
      return;
    }
    try {
      const msg = await c.messageSend({ chatId, text: trimmed || (media?.label ?? "Media"), replyToId, media });
      this.replyTo = null; this.failed = null;
      this.setDraft(chatId, "");
      // onEvent upsert usually lands too; upsert is idempotent by id
      this.upsert(msg);
      dialogsStore.applyMessage(msg);
      this.requestBottom();
    } catch (e) {
      this.failed = { chatId, text: trimmed || (media?.label ?? "Media"), replyToId, media };
      appStore.error = errorMessage(e);
      appStore.online = false;
    }
  }
  async retryFailed() {
    const f = this.failed; if (!f) return;
    this.failed = null;
    this.replyTo = f.replyToId ? this.findById(f.replyToId) : null;
    await this.send(f.text, f.media);
  }
  async sendMedia(media: MessageMedia, fallbackText: string) {
    await this.send(fallbackText, media);
  }
  async editMessage(m: Message, text: string) {
    const c = appStore.client; if (!c) return null;
    try { const u = await c.messageEdit({ messageId: m.id, text }); this.upsert(u); return u; }
    catch (e) { appStore.error = errorMessage(e); return null; }
  }
  async deleteMessage(m: Message) {
    const c = appStore.client; if (!c) return;
    try { await c.messageDelete({ messageId: m.id, forEveryone: true }); this.remove(m.id); }
    catch (e) { appStore.error = errorMessage(e); }
  }
  async forwardMessage(m: Message) {
    const c = appStore.client; if (!c) return;
    const target = dialogsStore.items.find((x) => x.chatId !== this.openChatId && !x.archived) ?? this.openDialog;
    if (!target) return;
    try { const fwd = await c.messageForward({ messageId: m.id, toChatId: target.chatId }); dialogsStore.applyMessage(fwd); }
    catch (e) { appStore.error = errorMessage(e); }
  }
  async toggleReaction(m: Message, emoji: string) {
    const c = appStore.client; if (!c) return;
    try { const u = await c.messageToggleReaction({ messageId: m.id, emoji }); this.upsert(u); }
    catch (e) { appStore.error = errorMessage(e); }
  }
}
export const chatStore = new ChatStore();