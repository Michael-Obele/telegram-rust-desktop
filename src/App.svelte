<script lang="ts">
  import { onMount } from "svelte";
  import WifiOff from "@lucide/svelte/icons/wifi-off";
  import X from "@lucide/svelte/icons/x";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Skeleton } from "$lib/components/ui/skeleton/index.js";
  import { createEngineClient } from "$lib/ipc/client";
  import type { DownloadProgressData, Message } from "$lib/ipc/types";
  import { appStore, errorMessage } from "$lib/stores/app.svelte";
  import { dialogsStore } from "$lib/stores/dialogs.svelte";
  import { chatStore } from "$lib/stores/chat.svelte";
  import { transfersStore } from "$lib/stores/transfers.svelte";
  import AuthFlow from "$lib/components/AuthFlow.svelte";
  import AccountRail from "$lib/components/AccountRail.svelte";
  import DialogList from "$lib/components/DialogList.svelte";
  import ChatView from "$lib/components/ChatView.svelte";
  import SettingsDialog from "$lib/components/SettingsDialog.svelte";
  import SpikePanel from "$lib/components/SpikePanel.svelte";

  let unsubEvents: (() => void) | null = null;

  async function loadMain() {
    await dialogsStore.load();
    if (appStore.auth.kind === "ready") {
      try { appStore.accounts = await (appStore.client?.accountsList() ?? Promise.resolve([])); } catch { /* best-effort */ }
    }
  }

  onMount(() => {
    let disposed = false;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onScheme = () => { if (appStore.settings.theme === "system") appStore.applyTheme(); };
    mq.addEventListener("change", onScheme);

    (async () => {
      const client = createEngineClient();
      appStore.setClient(client);
      try {
        unsubEvents = await client.onEvent((ev) => {
          if (disposed) return;
          if (ev.kind === "auth_state") {
            appStore.auth = ev.data as typeof appStore.auth;
            if (appStore.auth.kind === "ready") void loadMain();
          } else if (ev.kind === "dialog_upsert") {
            dialogsStore.upsert(ev.data as Parameters<typeof dialogsStore.upsert>[0]);
          } else if (ev.kind === "message_upsert") {
            const m = ev.data as Message;
            chatStore.upsert(m);
            dialogsStore.applyMessage(m);
            if (chatStore.openChatId === m.chatId) dialogsStore.markRead(m.chatId);
          } else if (ev.kind === "message_remove") {
            const d = ev.data as { chatId: string; messageId: string };
            chatStore.remove(d.messageId);
          } else if (ev.kind === "download_progress") {
            transfersStore.applyProgress(ev.data as DownloadProgressData);
          } else if (ev.kind === "unread_totals") {
            appStore.totalUnread = (ev.data as { total: number }).total;
          } else if (ev.kind === "connection") {
            appStore.online = (ev.data as { online: boolean }).online;
          }
          appStore.online = appStore.online; // no-op keep reactive path clear
        });
      } catch (e) {
        appStore.online = false; appStore.error = errorMessage(e);
      }
      await appStore.init();
      if (!disposed && appStore.auth.kind === "ready") await loadMain();
    })();

    return () => {
      disposed = true;
      mq.removeEventListener("change", onScheme);
      if (unsubEvents) unsubEvents();
    };
  });

  $effect(() => {
    // Re-apply theme whenever settings change.
    void appStore.settings.theme;
    void appStore.settings.textSize;
    appStore.applyTheme();
  });
</script>

{#if appStore.loading}
  <div class="flex min-h-screen items-center justify-center bg-background px-4">
    <div class="w-full max-w-sm" role="status" aria-label="Loading">
      <Skeleton class="mb-3 h-6 w-32" />
      <Skeleton class="mb-2 h-10 w-full" />
      <Skeleton class="h-10 w-full" />
      <p class="mt-3 text-sm text-muted-foreground">Loading…</p>
    </div>
  </div>
{:else if appStore.auth.kind !== "ready"}
  <AuthFlow />
  <SettingsDialog />
  <SpikePanel />
{:else}
  <div class="flex h-screen flex-col bg-background text-foreground">
    <header class="flex h-11 shrink-0 items-center gap-3 border-b border-border px-3">
      <span class="text-sm font-semibold">Telegram</span>
      {#if appStore.engineInfo?.spike}<Badge variant="destructive">SPIKE DEMO DATA</Badge>{/if}
      {#if appStore.totalUnread > 0}<Badge style="background-color: var(--tg-accent); color: white;">{appStore.totalUnread} unread</Badge>{/if}
      <span class="ml-auto text-xs text-muted-foreground">{appStore.accounts[0]?.displayName ?? ""}</span>
    </header>

    {#if !appStore.online}
      <div class="flex items-center gap-2 bg-destructive/10 px-3 py-1.5 text-xs text-destructive" role="alert">
        <WifiOff class="size-4 shrink-0" aria-hidden="true" />
        <span class="flex-1">You appear to be offline. Changes may not sync until the connection returns.</span>
        <Button size="sm" variant="outline" onclick={() => void loadMain()}>Retry</Button>
      </div>
    {/if}
    {#if appStore.error}
      <div class="flex items-center gap-2 bg-destructive/10 px-3 py-1.5 text-xs text-destructive" role="alert">
        <span class="min-w-0 flex-1 truncate">{appStore.error}</span>
        <Button size="sm" variant="outline" onclick={() => { appStore.error = null; void loadMain(); }}>Retry</Button>
        <Button size="icon-xs" variant="ghost" aria-label="Dismiss error" onclick={() => (appStore.error = null)}><X /></Button>
      </div>
    {/if}

    <div class="flex min-h-0 flex-1">
      <AccountRail />
      <DialogList />
      <ChatView />
    </div>
  </div>
  <SettingsDialog />
  <SpikePanel />
{/if}