import { appStore, errorMessage } from "./app.svelte";

export interface TransferState { transferId: string; messageId: string; percent: number; done: boolean; cancelled: boolean }

export class TransfersStore {
  byId: Record<string, TransferState> = $state({});
  byMessage: Record<string, string> = $state({});

  reset() {
    this.byId = {};
    this.byMessage = {};
  }
  forMessage(messageId: string): TransferState | null {
    const id = this.byMessage[messageId];
    return id ? (this.byId[id] ?? null) : null;
  }
  applyProgress(p: { transferId: string; messageId: string; percent: number }) {
    this.byId[p.transferId] = { transferId: p.transferId, messageId: p.messageId, percent: p.percent, done: p.percent >= 100, cancelled: false };
    this.byMessage[p.messageId] = p.transferId;
  }
  async start(messageId: string) {
    const c = appStore.client; if (!c) return;
    try {
      const { transferId } = await c.mediaDownload({ messageId });
      this.byId[transferId] = { transferId, messageId, percent: 0, done: false, cancelled: false };
      this.byMessage[messageId] = transferId;
    } catch (e) { appStore.error = errorMessage(e); }
  }
  async cancel(transferId: string) {
    const c = appStore.client;
    const cur = this.byId[transferId];
    if (cur) this.byId[transferId] = { ...cur, cancelled: true };
    if (!c) return;
    try { await c.mediaCancel({ transferId }); } catch { /* local cancel already applied */ }
  }
}
export const transfersStore = new TransfersStore();