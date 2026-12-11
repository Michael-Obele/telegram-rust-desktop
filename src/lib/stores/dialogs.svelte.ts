import type { DialogSummary, EngineClient, Folder, Message } from "../ipc/types";
import { appStore, errorMessage } from "./app.svelte";

export class DialogsStore {
  items: DialogSummary[] = $state([]);
  folder: Folder = $state("all");
  loading: boolean = $state(false);
  error: string | null = $state(null);

  async load(client?: EngineClient | null, folder?: Folder) {
    const c = client ?? appStore.client;
    if (!c) return;
    const f = folder ?? this.folder;
    this.folder = f; this.loading = true; this.error = null;
    try {
      this.items = await c.dialogsLoad({ folder: f });
      appStore.online = true;
      appStore.totalUnread = this.items.filter((x) => !x.archived).reduce((s, x) => s + x.unread, 0);
    } catch (e) {
      this.error = errorMessage(e); appStore.online = false; appStore.error = errorMessage(e);
    } finally { this.loading = false; }
  }
  setFolder(f: Folder) { void this.load(null, f); }
  reset() {
    this.items = [];
    this.folder = "all";
    this.loading = false;
    this.error = null;
  }
  upsert(d: DialogSummary) {
    const idx = this.items.findIndex((x) => x.chatId === d.chatId);
    if (idx >= 0) this.items[idx] = d; else this.items = [d, ...this.items];
    appStore.totalUnread = this.items.filter((x) => !x.archived).reduce((s, x) => s + x.unread, 0);
  }
  applyMessage(m: Message) {
    const d = this.items.find((x) => x.chatId === m.chatId);
    if (!d) return;
    const updated: DialogSummary = {
      ...d, lastText: m.media.kind !== "none" ? (m.media.label ?? m.text) : m.text,
      lastAt: m.at, lastFromMe: m.fromMe, lastRead: m.fromMe ? true : d.lastRead,
      unread: m.fromMe ? d.unread : d.unread, // open-chat unread marking handled on open
    };
    void updated;
    // Keep order/text fresh without resetting unread for the open chat.
    const idx = this.items.findIndex((x) => x.chatId === m.chatId);
    if (idx >= 0) this.items[idx] = updated;
  }
  markRead(chatId: string) {
    const idx = this.items.findIndex((x) => x.chatId === chatId);
    if (idx >= 0 && this.items[idx].unread !== 0) {
      this.items[idx] = { ...this.items[idx], unread: 0, lastRead: true };
      appStore.totalUnread = this.items.filter((x) => !x.archived).reduce((s, x) => s + x.unread, 0);
    }
  }
}
export const dialogsStore = new DialogsStore();