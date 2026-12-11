<script lang="ts">
  import VolumeX from "@lucide/svelte/icons/volume-x";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Skeleton } from "$lib/components/ui/skeleton/index.js";
  import type { Message, MessageMedia } from "$lib/ipc/types";
  import { appStore } from "$lib/stores/app.svelte";
  import { chatStore } from "$lib/stores/chat.svelte";
  import Timeline from "./Timeline.svelte";
  import Composer from "./Composer.svelte";
  import MediaViewer from "./MediaViewer.svelte";
  import InitialAvatar from "./InitialAvatar.svelte";

  let dragging = $state(false);
  let viewerOpen = $state(false);
  let viewerMessage = $state<Message | null>(null);
  let originRect = $state<{ left: number; top: number; width: number; height: number } | null>(null);

  const dialog = $derived(chatStore.openDialog);
  const mediaMessages = $derived(chatStore.messages.filter((m) => m.media.kind !== "none"));

  function openMedia(m: Message, el: HTMLElement | null) {
    viewerMessage = m; viewerOpen = true;
    if (el) { const r = el.getBoundingClientRect(); originRect = { left: r.left, top: r.top, width: r.width, height: r.height }; }
  }
  async function sendDropped(files: FileList) {
    for (const f of Array.from(files)) {
      const media: MessageMedia = f.type.startsWith("image/")
        ? { kind: "photo", label: f.name || "Dropped image", durationSec: null }
        : { kind: "file", label: f.name || "Dropped file", durationSec: null };
      await chatStore.sendMedia(media, media.label ?? "Media");
    }
  }
</script>

<section
  aria-label="Chat"
  class="flex min-w-0 flex-1 flex-col"
  style="background: var(--tg-chat-bg);"
  ondragover={(e) => { e.preventDefault(); dragging = true; }}
  ondragleave={() => (dragging = false)}
  ondrop={(e) => { e.preventDefault(); dragging = false; if (e.dataTransfer?.files?.length) void sendDropped(e.dataTransfer.files); }}
>
  {#if dialog}
    <header class="flex h-14 shrink-0 items-center gap-3 border-b border-border bg-background/80 px-4" style="min-height: var(--tg-header);">
      <InitialAvatar title={dialog.title} hue={dialog.hue} sizeClass="size-9" />
      <div class="min-w-0 flex-1">
        <p class="flex items-center gap-2 truncate text-sm font-semibold">
          <span class="truncate">{dialog.title}</span>
          {#if dialog.muted}<VolumeX class="size-4 shrink-0 text-muted-foreground" aria-label="Muted" />{/if}
          {#if appStore.engineInfo?.spike}<Badge variant="destructive" class="shrink-0">SPIKE DEMO DATA</Badge>{/if}
        </p>
        <p class="text-xs text-muted-foreground">{dialog.online ? "online" : dialog.kind} {dialog.unread > 0 ? "· " + dialog.unread + " unread" : ""}</p>
      </div>
    </header>
  {/if}

  {#if dragging}
    <div class="pointer-events-none absolute inset-0 z-30 flex items-center justify-center bg-primary/10 text-sm font-medium" role="status">Drop files to send them</div>
  {/if}

  {#if !dialog}
    <div class="flex flex-1 flex-col items-center justify-center gap-2 px-6 text-center">
      <p class="text-sm font-medium">Select a chat</p>
      <p class="text-xs text-muted-foreground">Choose a dialog on the left to open its timeline.</p>
    </div>
  {:else if chatStore.loading && chatStore.messages.length === 0}
    <div class="flex flex-1 flex-col gap-3 px-6 py-6" aria-label="Loading messages">
      <Skeleton class="h-10 w-48 rounded-2xl self-start" />
      <Skeleton class="h-10 w-64 rounded-2xl self-end" />
      <Skeleton class="h-10 w-40 rounded-2xl self-start" />
      <Skeleton class="h-24 w-72 rounded-2xl self-start" />
      <p class="text-xs text-muted-foreground" role="status">Loading messages…</p>
    </div>
  {:else if chatStore.error && chatStore.messages.length === 0}
    <div class="flex flex-1 flex-col items-center justify-center gap-2 px-6 text-center">
      <p class="text-sm text-destructive" role="alert">Messages could not be loaded.</p>
      <p class="text-xs text-muted-foreground">{chatStore.error}</p>
      <Button variant="outline" size="sm" onclick={() => dialog && void chatStore.openChat(dialog)}>Retry</Button>
    </div>
  {:else if chatStore.messages.length === 0}
    <div class="flex flex-1 flex-col items-center justify-center gap-2 px-6 text-center">
      <p class="text-sm font-medium">No messages yet</p>
      <p class="text-xs text-muted-foreground">Send the first message below.</p>
    </div>
  {:else}
    <Timeline onOpenMedia={openMedia} />
  {/if}

  {#if dialog}<Composer />{/if}

  <MediaViewer bind:open={viewerOpen} message={viewerMessage} {originRect} {mediaMessages} onNavigate={(m) => (viewerMessage = m)} />
</section>