<script lang="ts">
  import { tick } from "svelte";
  import { createVirtualizer } from "@tanstack/svelte-virtual";
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import { Button } from "$lib/components/ui/button/index.js";
  import type { Message } from "$lib/ipc/types";
  import { chatStore } from "$lib/stores/chat.svelte";
  import MessageBubble from "./MessageBubble.svelte";

  let { onOpenMedia }: { onOpenMedia?: (m: Message, el: HTMLElement | null) => void } = $props();

  let scrollEl: HTMLDivElement | null = null;
  let atBottom = $state(true);
  let lastNonce = 0;
  let lastChatId = "";
  let lastCountForOptions = -1;

  function estimateFor(m: Message | undefined): number {
    if (!m) return 56;
    const base = m.media.kind === "photo" ? 210 : m.media.kind === "video" ? 190 : m.media.kind === "voice" ? 96 : m.media.kind === "file" ? 96 : 56;
    const lines = Math.max(1, Math.ceil((m.text?.length ?? 0) / 55));
    return base + Math.max(0, lines - 1) * 20;
  }

  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scrollEl,
    estimateSize: (i: number) => estimateFor(chatStore.messages[i]),
    overscan: 6,
  });

  $effect(() => {
    const count = chatStore.messages.length;
    const chatId = chatStore.openChatId ?? "";
    if (chatId !== lastChatId) { lastChatId = chatId; atBottom = true; }
    if (count !== lastCountForOptions) {
      lastCountForOptions = count;
      $virtualizer.setOptions({
        count,
        getScrollElement: () => scrollEl,
        estimateSize: (i: number) => estimateFor(chatStore.messages[i]),
        overscan: 6,
      });
    }
  });

  $effect(() => {
    const count = chatStore.messages.length;
    const nonce = chatStore.scrollRequest.nonce;
    const type = chatStore.scrollRequest.type;
    if (count === 0) return;
    if (nonce !== lastNonce) {
      lastNonce = nonce;
      if (type === "oldest") $virtualizer.scrollToIndex(0, { align: "start" });
      else $virtualizer.scrollToIndex(count - 1, { align: "end" });
    }
  });

  function measureNode(node: HTMLDivElement) { $virtualizer.measureElement(node); }

  async function maybeLoadOlder() {
    if (!scrollEl) return;
    if (scrollEl.scrollTop < 260 && chatStore.hasOlder && !chatStore.loadingOlder) {
      const h0 = scrollEl.scrollHeight; const t0 = scrollEl.scrollTop;
      const added = await chatStore.loadOlder(80);
      if (added > 0) {
        await tick();
        requestAnimationFrame(() => {
          if (scrollEl) scrollEl.scrollTop = t0 + (scrollEl.scrollHeight - h0);
        });
      }
    }
  }
  function onScroll() {
    if (!scrollEl) return;
    atBottom = scrollEl.scrollHeight - scrollEl.scrollTop - scrollEl.clientHeight < 140;
    void maybeLoadOlder();
  }
  function jumpBottom() {
    if (chatStore.messages.length) $virtualizer.scrollToIndex(chatStore.messages.length - 1, { align: "end" });
    chatStore.requestBottom();
  }
  function dayLabel(at: number): string {
    const d = new Date(at); const now = new Date();
    if (d.toDateString() === now.toDateString()) return "Today";
    const y = new Date(now); y.setDate(now.getDate() - 1);
    if (d.toDateString() === y.toDateString()) return "Yesterday";
    return d.toLocaleDateString([], { month: "long", day: "numeric", year: "numeric" });
  }
</script>

<div class="relative min-h-0 flex-1">
  <div bind:this={scrollEl} data-testid="chat-timeline" class="h-full overflow-y-auto" onscroll={onScroll} aria-label="Messages">
    {#if chatStore.loadingOlder}
      <p class="sticky top-0 z-10 py-1 text-center text-xs text-muted-foreground" role="status">Loading older messages…</p>
    {/if}
    <div class="relative mx-auto w-full max-w-[768px]" style={"height:" + $virtualizer.getTotalSize() + "px;"}>
      {#each $virtualizer.getVirtualItems() as vitem (vitem.key)}
        {@const msg = chatStore.messages[vitem.index]}
        {#if msg}
          {@const prev = chatStore.messages[vitem.index - 1] ?? null}
          {@const grouped = !!prev && prev.fromMe === msg.fromMe && prev.author === msg.author && msg.at - prev.at < 180000}
          {@const showDate = !prev || new Date(prev.at).toDateString() !== new Date(msg.at).toDateString()}
          <div
            class="absolute top-0 left-0 w-full"
            data-index={vitem.index} data-key={String(vitem.key)}
            style={"transform: translateY(" + vitem.start + "px);"}
            use:measureNode
          >
            {#if showDate}
              <div class="flex justify-center pt-2 pb-1"><span class="rounded-full px-2.5 py-0.5 text-[11px] font-medium" style="background: color-mix(in srgb, var(--foreground) 12%, transparent);">{dayLabel(msg.at)}</span></div>
            {/if}
            <MessageBubble message={msg} grouped={grouped} firstInGroup={!grouped} replyMessage={chatStore.findById(msg.replyToId)} {onOpenMedia} />
          </div>
        {/if}
      {/each}
    </div>
  </div>

  {#if !atBottom && chatStore.messages.length > 0}
    <Button size="sm" class="absolute right-4 bottom-3 z-10 shadow-lg" style="background: var(--tg-accent); color: white;" onclick={jumpBottom} aria-label="Jump to bottom">
      <ChevronDown /> {chatStore.openDialog && chatStore.openDialog.unread > 0 ? "Unread below" : "Jump to bottom"}
    </Button>
  {/if}
</div>