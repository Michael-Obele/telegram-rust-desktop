import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { EngineClient, EngineEvent, Folder, MessageMedia } from "./types";
import { parseAccounts, parseAuthState, parseCredentialsResponse, parseDeleteResponse, parseDialogs, parseDownloadStart, parseEngineInfo, parseEngineEvent, parseLogoutResponse, parseMessage, parseMessages, parseOkResponse, parseSearchHits, parseSettings } from "./schemas";
import { BrowserMockClient } from "./mock-client";

export { BrowserMockClient };

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}
export function normalizeIpcError(e: unknown): { code: string; message: string } {
  if (e && typeof e === "object") {
    const o = e as Record<string, unknown>;
    if (typeof o.message === "string") return { code: typeof o.code === "string" ? o.code : "error", message: o.message };
    if (typeof o.error === "string") return { code: "error", message: o.error };
  }
  if (typeof e === "string" && e) return { code: "error", message: e };
  return { code: "error", message: "Request failed. Check your connection and try again." };
}

export class TauriClient implements EngineClient {
  readonly transport = "tauri" as const;
  private async call<T>(cmd: string, args: Record<string, unknown> | undefined, parse: (x: unknown) => T): Promise<T> {
    try {
      const raw = args ? await invoke(cmd, args) : await invoke(cmd);
      return parse(raw);
    } catch (e) { throw normalizeIpcError(e); }
  }
  async engineInfo() { return this.call("engine_info", undefined, parseEngineInfo); }
  async credentialsSet(args: { apiId: string; apiHash: string }) {
    return this.call("credentials_set", { apiId: args.apiId, apiHash: args.apiHash }, parseCredentialsResponse);
  }
  async authStateGet() { return this.call("auth_state_get", undefined, parseAuthState); }
  async authSubmit(args: { field: "phone" | "code" | "password"; value: string }) {
    return this.call("auth_submit", { field: args.field, value: args.value }, parseAuthState);
  }
  async accountsList() { return this.call("accounts_list", undefined, parseAccounts); }
  async accountsLogout() { return this.call("accounts_logout", undefined, parseLogoutResponse); }
  async dialogsLoad(args: { folder: Folder }) { return this.call("dialogs_load", { folder: args.folder }, parseDialogs); }
  async chatHistoryLoad(args: { chatId: string; beforeId: string | null; limit: number }) {
    return this.call("chat_history_load", { chatId: args.chatId, beforeId: args.beforeId, limit: args.limit }, parseMessages);
  }
  async messageSend(args: { chatId: string; text: string; replyToId: string | null; media?: MessageMedia }) {
    const payload: Record<string, unknown> = { chatId: args.chatId, text: args.text, replyToId: args.replyToId };
    if (args.media) payload.media = args.media;
    return this.call("message_send", payload, parseMessage);
  }
  async messageEdit(args: { messageId: string; text: string }) { return this.call("message_edit", { messageId: args.messageId, text: args.text }, parseMessage); }
  async messageDelete(args: { messageId: string; forEveryone: boolean }) {
    return this.call("message_delete", { messageId: args.messageId, forEveryone: args.forEveryone }, parseDeleteResponse);
  }
  async messageForward(args: { messageId: string; toChatId: string }) {
    return this.call("message_forward", { messageId: args.messageId, toChatId: args.toChatId }, parseMessage);
  }
  async messageToggleReaction(args: { messageId: string; emoji: string }) {
    return this.call("message_toggle_reaction", { messageId: args.messageId, emoji: args.emoji }, parseMessage);
  }
  async mediaDownload(args: { messageId: string }) { return this.call("media_download", { messageId: args.messageId }, parseDownloadStart); }
  async mediaCancel(args: { transferId: string }) { return this.call("media_cancel", { transferId: args.transferId }, parseOkResponse); }
  async searchMessages(args: { query: string; chatId: string | null }) {
    return this.call("search_messages", { query: args.query, chatId: args.chatId }, (x) => parseSearchHits(x) as unknown as { messageId: string; chatId: string; snippet: string }[]);
  }
  async settingsGet() { return this.call("settings_get", undefined, parseSettings); }
  async settingsSet(args: { patch: Partial<import("./types").Settings> }) {
    return this.call("settings_set", { patch: args.patch }, parseSettings);
  }
  async onEvent(handler: (e: EngineEvent) => void) {
    const unlisten = await listen<unknown>("engine-event", (ev) => {
      try { handler(parseEngineEvent(ev.payload)); } catch { /* skip malformed events */ }
    });
    return () => { unlisten(); };
  }
  engine_info() { return this.engineInfo(); }
  credentials_set(a: { apiId: string; apiHash: string }) { return this.credentialsSet(a); }
  auth_state_get() { return this.authStateGet(); }
  auth_submit(a: { field: "phone" | "code" | "password"; value: string }) { return this.authSubmit(a); }
  accounts_list() { return this.accountsList(); }
  accounts_logout() { return this.accountsLogout(); }
  dialogs_load(a: { folder: Folder }) { return this.dialogsLoad(a); }
  chat_history_load(a: { chatId: string; beforeId: string | null; limit: number }) { return this.chatHistoryLoad(a); }
  message_send(a: { chatId: string; text: string; replyToId: string | null; media?: MessageMedia }) { return this.messageSend(a); }
  message_edit(a: { messageId: string; text: string }) { return this.messageEdit(a); }
  message_delete(a: { messageId: string; forEveryone: boolean }) { return this.messageDelete(a); }
  message_forward(a: { messageId: string; toChatId: string }) { return this.messageForward(a); }
  message_toggle_reaction(a: { messageId: string; emoji: string }) { return this.messageToggleReaction(a); }
  media_download(a: { messageId: string }) { return this.mediaDownload(a); }
  media_cancel(a: { transferId: string }) { return this.mediaCancel(a); }
  search_messages(a: { query: string; chatId: string | null }) { return this.searchMessages(a); }
  settings_get() { return this.settingsGet(); }
  settings_set(a: { patch: Partial<import("./types").Settings> }) { return this.settingsSet(a); }
}

export function createEngineClient(): EngineClient {
  return isTauri() ? new TauriClient() : new BrowserMockClient();
}