import type { AccountSummary, AuthState, EngineClient, EngineInfo, Settings } from "../ipc/types";
import { normalizeIpcError } from "../ipc/client";
import { chatStore } from "./chat.svelte";
import { dialogsStore } from "./dialogs.svelte";
import { transfersStore } from "./transfers.svelte";

export function errorMessage(e: unknown): string {
  if (e && typeof e === "object" && "message" in e && typeof (e as { message: unknown }).message === "string") return (e as { message: string }).message;
  return normalizeIpcError(e).message;
}
export function errorCode(e: unknown): string {
  if (e && typeof e === "object" && "code" in e && typeof (e as { code: unknown }).code === "string") return (e as { code: string }).code;
  return "error";
}

export class AppStore {
  client: EngineClient | null = $state(null);
  auth: AuthState = $state({ kind: "wait_credentials" });
  accounts: AccountSummary[] = $state([]);
  settings: Settings = $state({ theme: "system", textSize: 16, enterToSend: true, downloadsDir: "Downloads" });
  engineInfo: EngineInfo | null = $state(null);
  online: boolean = $state(true);
  loading: boolean = $state(true);
  error: string | null = $state(null);
  totalUnread: number = $state(0);
  settingsOpen: boolean = $state(false);

  setClient(c: EngineClient) { this.client = c; }

  resolvedTheme(): "light" | "dark" {
    if (this.settings.theme === "light" || this.settings.theme === "dark") return this.settings.theme;
    if (typeof window !== "undefined" && window.matchMedia("(prefers-color-scheme: dark)").matches) return "dark";
    return "light";
  }
  applyTheme() {
    if (typeof document === "undefined") return;
    const resolved = this.resolvedTheme();
    document.documentElement.dataset.theme = resolved;
    document.documentElement.classList.toggle("dark", resolved === "dark");
    document.documentElement.style.setProperty("--app-text-size", String(this.settings.textSize) + "px");
  }
  async init() {
    if (!this.client) return;
    this.loading = true; this.error = null;
    try {
      this.engineInfo = await this.client.engineInfo();
      this.settings = await this.client.settingsGet();
      this.applyTheme();
      this.auth = await this.client.authStateGet();
      this.online = true;
      if (this.auth.kind === "ready") {
        this.accounts = await this.client.accountsList();
        this.totalUnread = this.accounts.reduce((s, a) => s + a.unread, 0);
      }
    } catch (e) {
      this.online = false;
      this.error = errorMessage(e);
    } finally { this.loading = false; }
  }
  async refreshAuth() {
    if (!this.client) return;
    try { this.auth = await this.client.authStateGet(); } catch (e) { this.error = errorMessage(e); this.online = false; }
  }
  async submitAuthField(field: "phone" | "code" | "password", value: string): Promise<AuthState> {
    if (!this.client) throw { code: "error", message: "Engine is not ready." };
    try {
      const next = await this.client.authSubmit({ field, value });
      this.auth = next; this.online = true;
      if (next.kind === "ready") {
        try { this.accounts = await this.client.accountsList(); } catch { /* accounts refresh is best-effort */ }
      }
      return next;
    } catch (e) {
      // The engine may have transitioned despite the error (5th wrong code
      // locks back to wait_phone); resync so the UI shows the right step
      // with the error still visible (handled by AuthFlow's caller).
      await this.refreshAuth();
      throw e;
    }
  }
  async setCredentials(apiId: string, apiHash: string) {
    if (!this.client) throw { code: "error", message: "Engine is not ready." };
    await this.client.credentialsSet({ apiId, apiHash });
    await this.refreshAuth();
  }
  async updateSettings(patch: Partial<Settings>, persist = true) {
    this.settings = { ...this.settings, ...patch, textSize: Math.max(12, Math.min(20, Math.round(patch.textSize ?? this.settings.textSize))) };
    this.applyTheme();
    if (!persist || !this.client) return;
    try { this.settings = await this.client.settingsSet({ patch }); this.applyTheme(); this.online = true; }
    catch (e) { this.error = errorMessage(e); this.online = false; }
  }
  async logout() {
    if (!this.client) return;
    try {
      await this.client.accountsLogout();
      try { localStorage.removeItem("tg-drafts-v1"); } catch { /* storage unavailable */ }
      chatStore.reset();
      dialogsStore.reset();
      transfersStore.reset();
      this.accounts = [];
      this.totalUnread = 0;
      this.settingsOpen = false;
      await this.refreshAuth();
    } catch (e) { this.error = errorMessage(e); }
  }
}
export const appStore = new AppStore();