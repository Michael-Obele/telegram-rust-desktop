<script lang="ts">
  import ChevronLeft from "@lucide/svelte/icons/chevron-left";
  import ChevronRight from "@lucide/svelte/icons/chevron-right";
  import Download from "@lucide/svelte/icons/download";
  import Play from "@lucide/svelte/icons/play";
  import X from "@lucide/svelte/icons/x";
  import ImageIcon from "@lucide/svelte/icons/image";
  import FileText from "@lucide/svelte/icons/file-text";
  import Mic from "@lucide/svelte/icons/mic";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import type { Message } from "$lib/ipc/types";
  import { transfersStore } from "$lib/stores/transfers.svelte";

  interface Props {
    open?: boolean;
    message: Message | null;
    originRect?: { left: number; top: number; width: number; height: number } | null;
    onNavigate?: (m: Message) => void;
    mediaMessages?: Message[];
  }
  let { open = $bindable(false), message, originRect = null, onNavigate, mediaMessages = [] }: Props = $props();

  const transfer = $derived(message ? transfersStore.forMessage(message.id) : null);
  const idx = $derived(message ? mediaMessages.findIndex((m) => m.id === message.id) : -1);
  const hasPrev = $derived(idx > 0);
  const hasNext = $derived(idx >= 0 && idx < mediaMessages.length - 1);
  function fmtDur(sec: number | null | undefined): string {
    if (sec == null) return "";
    return Math.floor(sec / 60) + ":" + String(sec % 60).padStart(2, "0");
  }
  const originStyle = $derived.by(() => {
    if (!originRect) return "";
    const cx = originRect.left + originRect.width / 2;
    const cy = originRect.top + originRect.height / 2;
    const vw = typeof window !== "undefined" ? window.innerWidth : 1000;
    const vh = typeof window !== "undefined" ? window.innerHeight : 800;
    const xPct = Math.max(0, Math.min(100, (cx / vw) * 100));
    const yPct = Math.max(0, Math.min(100, (cy / vh) * 100));
    return "transform-origin: " + xPct.toFixed(1) + "% " + yPct.toFixed(1) + "%;";
  });
</script>

<Dialog.Root bind:open>
  <Dialog.Content showCloseButton={false} class="border border-border bg-popover text-popover-foreground shadow-xl max-w-2xl" style={originStyle}>
    {#if message}
      <div class="flex items-center gap-2">
        <div class="min-w-0 flex-1">
          <Dialog.Title class="truncate">{message.media.label ?? "Media"}</Dialog.Title>
          <Dialog.Description>
            {message.media.kind}{message.media.durationSec != null ? " · " + fmtDur(message.media.durationSec) : ""} · {new Date(message.at).toLocaleString()} · spike placeholder, no media bytes
          </Dialog.Description>
        </div>
        <Button variant="ghost" size="icon-sm" aria-label="Previous media" disabled={!hasPrev} onclick={() => hasPrev && onNavigate?.(mediaMessages[idx - 1])}><ChevronLeft /></Button>
        <Button variant="ghost" size="icon-sm" aria-label="Next media" disabled={!hasNext} onclick={() => hasNext && onNavigate?.(mediaMessages[idx + 1])}><ChevronRight /></Button>
        <Button variant="ghost" size="icon-sm" aria-label="Close media viewer" onclick={() => (open = false)}><X /></Button>
      </div>

      <div class="flex min-h-56 items-center justify-center rounded-xl text-white" style="background: linear-gradient(135deg, hsl(210 70% 45%), hsl(280 60% 45%));" data-origin={originRect ? Math.round(originRect.left) + "," + Math.round(originRect.top) : ""}>
        {#if message.media.kind === "photo"}
          <span class="flex flex-col items-center gap-2 px-4 text-center"><ImageIcon class="size-12" aria-hidden="true" /><span class="text-sm">{message.media.label ?? "Photo"}</span><span class="text-xs opacity-80">Gradient placeholder shown in spike data</span></span>
        {:else if message.media.kind === "video"}
          <span class="flex flex-col items-center gap-2"><span class="flex size-16 items-center justify-center rounded-full bg-white/20"><Play class="size-8" aria-hidden="true" /></span><span class="text-sm">{message.media.label ?? "Video"}</span><span class="text-xs">{fmtDur(message.media.durationSec)}</span></span>
        {:else if message.media.kind === "voice"}
          <span class="flex flex-col items-center gap-2"><Mic class="size-12" aria-hidden="true" /><span class="text-sm">Voice message · {fmtDur(message.media.durationSec)}</span></span>
        {:else}
          <span class="flex flex-col items-center gap-2"><FileText class="size-12" aria-hidden="true" /><span class="break-all px-4 text-center text-sm">{message.media.label ?? "File"}</span></span>
        {/if}
      </div>

      {#if message.text}<p class="whitespace-pre-wrap text-sm">{message.text}</p>{/if}

      <div class="flex items-center gap-2">
        {#if transfer && !transfer.done && !transfer.cancelled}
          <div class="h-2 flex-1 overflow-hidden rounded-full bg-muted" role="progressbar" aria-valuenow={transfer.percent} aria-valuemin={0} aria-valuemax={100} aria-label="Download progress"><div class="h-full" style={"width:" + transfer.percent + "%; background: var(--tg-accent);"}></div></div>
          <span class="text-xs">{transfer.percent}%</span>
          <Button variant="outline" size="sm" onclick={() => void transfersStore.cancel(transfer.transferId)}>Cancel download</Button>
        {:else}
          <Button size="sm" onclick={() => void transfersStore.start(message.id)}><Download /> {transfer?.done ? "Download again" : "Download"}</Button>
        {/if}
        <Button variant="ghost" size="sm" onclick={() => (open = false)}>Close</Button>
      </div>
    {/if}
  </Dialog.Content>
</Dialog.Root>