<script lang="ts">
  import { onMount } from "svelte";
  import Check from "@lucide/svelte/icons/check";
  import CheckCheck from "@lucide/svelte/icons/check-check";
  import Download from "@lucide/svelte/icons/download";
  import FileText from "@lucide/svelte/icons/file-text";
  import ImageIcon from "@lucide/svelte/icons/image";
  import Mic from "@lucide/svelte/icons/mic";
  import MoreVertical from "@lucide/svelte/icons/more-vertical";
  import Pause from "@lucide/svelte/icons/pause";
  import Pencil from "@lucide/svelte/icons/pencil";
  import Play from "@lucide/svelte/icons/play";
  import Plus from "@lucide/svelte/icons/plus";
  import Reply from "@lucide/svelte/icons/reply";
  import Copy from "@lucide/svelte/icons/copy";
  import Forward from "@lucide/svelte/icons/forward";
  import Sticker from "@lucide/svelte/icons/sticker";
  import Trash2 from "@lucide/svelte/icons/trash-2";
  import X from "@lucide/svelte/icons/x";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as DropdownMenu from "$lib/components/ui/dropdown-menu/index.js";
  import type { Message } from "$lib/ipc/types";
  import { chatStore } from "$lib/stores/chat.svelte";
  import { transfersStore } from "$lib/stores/transfers.svelte";

  interface Props {
    message: Message;
    grouped: boolean;
    firstInGroup: boolean;
    replyMessage?: Message | null;
    onOpenMedia?: (m: Message, el: HTMLElement | null) => void;
  }
  let { message, grouped, firstInGroup, replyMessage = null, onOpenMedia }: Props = $props();

  let pickerOpen = $state(false);
  let playing = $state(false);
  let playPercent = $state(0);
  let playTimer: ReturnType<typeof setInterval> | null = null;
  const transfer = $derived(transfersStore.forMessage(message.id));
  const time = $derived(new Date(message.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }));
  const preset = ["😀", "❤️", "👍", "🎉", "😮", "😢", "🔥", "👏"];
  const bars = $derived(Array.from({ length: 24 }, (_, i) => {
    let h = 0; const s = message.id + i;
    for (let k = 0; k < s.length; k++) h = (h * 31 + s.charCodeAt(k)) % 97;
    return 6 + (h % 22);
  }));
  function fmtDur(sec: number | null): string {
    if (sec == null) return "";
    const m = Math.floor(sec / 60); const s = sec % 60;
    return m + ":" + String(s).padStart(2, "0");
  }
  function mediaClick(ev: MouseEvent) {
    onOpenMedia?.(message, ev.currentTarget as HTMLElement);
  }
  function togglePlay() {
    if (playing) { playing = false; if (playTimer) clearInterval(playTimer); return; }
    playing = true;
    playTimer = setInterval(() => {
      playPercent += 5;
      if (playPercent >= 100) { playPercent = 0; playing = false; if (playTimer) clearInterval(playTimer); }
    }, 120);
  }
  onMount(() => () => { if (playTimer) clearInterval(playTimer); });
  async function copyText() {
    try { await navigator.clipboard.writeText(message.text || (message.media.label ?? "")); } catch { /* clipboard unavailable */ }
  }
</script>

<div
  data-message-row data-message-id={message.id}
  class="flex w-full px-4"
  class:justify-end={message.fromMe}
  class:justify-start={!message.fromMe}
  style={"padding-top:" + (firstInGroup ? "10px" : grouped ? "1px" : "10px") + "; padding-bottom:1px;"}
>
  <div class="group relative max-w-[min(70%,560px)]">
    <div
      class="relative border border-border/40 shadow-sm"
      style={"border-radius:" + (message.fromMe ? "18px 18px 6px 18px" : "18px 18px 18px 6px") + "; padding:6px 10px; background:" + (message.fromMe ? "var(--tg-sent)" : "var(--tg-received)") + "; color: var(--tg-received-fg, var(--foreground)); font-size: var(--app-text-size);"}
    >
      {#if !message.fromMe && firstInGroup}
        <p class="mb-0.5 text-xs font-semibold" style="color: var(--tg-accent);">{message.author}</p>
      {/if}

      {#if replyMessage}
        <div class="mb-1.5 border-l-2 pl-2 text-xs opacity-80" style="border-color: var(--tg-accent);">
          <span class="font-semibold">{replyMessage.author}</span>
          <span class="block truncate">{replyMessage.text || (replyMessage.media.label ?? "")}</span>
        </div>
      {/if}

      {#if message.media.kind === "photo"}
        <button type="button" class="mb-1 block w-full cursor-pointer overflow-hidden rounded-xl text-left focus-visible:outline-2 focus-visible:outline-ring" onclick={mediaClick} aria-label={"Open photo " + (message.media.label ?? "")}>
          <span class="flex h-44 w-full flex-col items-center justify-center gap-2 text-white" style="background: linear-gradient(135deg, hsl(210 70% 55%), hsl(280 60% 55%));">
            <ImageIcon class="size-8" aria-hidden="true" />
            <span class="max-w-full truncate px-3 text-xs">{message.media.label ?? "Photo"}</span>
            <span class="text-[11px] opacity-80">Spike placeholder — no image bytes</span>
          </span>
        </button>
      {:else if message.media.kind === "video"}
        <button type="button" class="relative mb-1 block h-40 w-full cursor-pointer overflow-hidden rounded-xl bg-black text-white focus-visible:outline-2 focus-visible:outline-ring" onclick={mediaClick} aria-label={"Open video " + (message.media.label ?? "")}>
          <span class="absolute inset-0 flex items-center justify-center"><span class="flex size-12 items-center justify-center rounded-full bg-white/20"><Play class="size-6" aria-hidden="true" /></span></span>
          <span class="absolute right-2 bottom-2 rounded bg-black/60 px-1.5 py-0.5 text-[11px]">{fmtDur(message.media.durationSec)}</span>
          <span class="absolute bottom-2 left-2 max-w-[70%] truncate text-[11px]">{message.media.label ?? "Video"}</span>
        </button>
      {:else if message.media.kind === "voice"}
        <div class="mb-1 flex items-center gap-2 py-1" aria-label={"Voice message " + fmtDur(message.media.durationSec)}>
          <Button size="icon-sm" variant="secondary" aria-label={playing ? "Pause voice message" : "Play voice message"} onclick={togglePlay}>
            {#if playing}<Pause />{:else}<Play />{/if}
          </Button>
          <Mic class="size-4 shrink-0 opacity-70" aria-hidden="true" />
          <span class="flex h-8 items-center gap-[2px]" aria-hidden="true">
            {#each bars as h, i (i)}
              <span class="w-[3px] rounded-full" style={"height:" + h + "px; background:" + (playing && i / bars.length * 100 <= playPercent ? "var(--tg-accent)" : "currentColor") + "; opacity:.65;"}></span>
            {/each}
          </span>
          <span class="text-xs opacity-80">{fmtDur(message.media.durationSec)}</span>
        </div>
      {:else if message.media.kind === "file"}
        <div class="mb-1 flex items-center gap-2 py-1">
          <FileText class="size-8 shrink-0" aria-hidden="true" />
          <span class="min-w-0 flex-1">
            <span class="block truncate text-sm font-medium">{message.media.label ?? "File"}</span>
            <span class="block text-[11px] opacity-70">Spike placeholder file</span>
          </span>
          {#if transfer && !transfer.done && !transfer.cancelled}
            <Button size="sm" variant="outline" aria-label="Cancel download" onclick={() => void transfersStore.cancel(transfer.transferId)}><X /> Cancel</Button>
          {:else if transfer?.done}
            <span class="flex items-center gap-1 text-xs"><Check class="size-3.5" aria-hidden="true" /> Downloaded</span>
          {:else}
            <Button size="sm" variant="outline" aria-label={"Download " + (message.media.label ?? "file")} onclick={() => void transfersStore.start(message.id)}><Download /> Download</Button>
          {/if}
        </div>
        {#if transfer && !transfer.done && !transfer.cancelled}
          <div class="mb-1 h-1.5 w-full overflow-hidden rounded-full bg-black/10" role="progressbar" aria-valuenow={transfer.percent} aria-valuemin={0} aria-valuemax={100} aria-label="Download progress">
            <div class="h-full" style={"width:" + transfer.percent + "%; background: var(--tg-accent);"}></div>
          </div>
          <p class="mb-1 text-[11px] opacity-80">Downloading… {transfer.percent}%</p>
        {/if}
      {:else if message.media.kind !== "none"}
        <p class="flex items-center gap-1 text-xs"><Sticker class="size-3.5" aria-hidden="true" />{message.media.label ?? ""}</p>
      {/if}

      {#if message.text && message.media.kind !== "photo"}
        <p class="whitespace-pre-wrap break-words">{message.text}</p>
      {:else if message.text && message.media.kind === "photo"}
        <p class="whitespace-pre-wrap break-words">{message.text}</p>
      {/if}

      {#if message.reactions.length > 0}
        <div class="mt-1 flex flex-wrap items-center gap-1">
          {#each message.reactions as r (r.emoji)}
            <button
              type="button" aria-label={"Toggle reaction " + r.emoji} aria-pressed={r.mine}
              class="flex items-center gap-1 rounded-full px-2 py-0.5 text-xs focus-visible:outline-2 focus-visible:outline-ring"
              style={"background:" + (r.mine ? "var(--tg-accent); color:white;" : "color-mix(in srgb, var(--foreground) 10%, transparent);")}
              onclick={() => void chatStore.toggleReaction(message, r.emoji)}
            >{r.emoji} {r.count}</button>
          {/each}
          <button type="button" class="flex size-6 items-center justify-center rounded-full hover:bg-black/10 focus-visible:outline-2 focus-visible:outline-ring" aria-label="Add reaction" aria-expanded={pickerOpen} onclick={() => (pickerOpen = !pickerOpen)}>
            <Plus class="size-3.5" aria-hidden="true" />
          </button>
          {#if pickerOpen}
            <span class="flex flex-wrap gap-1 rounded-full px-1 py-0.5" style="background: color-mix(in srgb, var(--foreground) 8%, transparent);" role="group" aria-label="Choose a reaction">
              {#each preset as em (em)}
                <button type="button" class="rounded-full px-1 text-sm hover:scale-110 focus-visible:outline-2 focus-visible:outline-ring" aria-label={"React with " + em}
                  onclick={() => { pickerOpen = false; void chatStore.toggleReaction(message, em); }}>{em}</button>
              {/each}
            </span>
          {/if}
        </div>
      {:else}
        <button type="button" class="absolute right-1 bottom-1 z-10 flex size-6 items-center justify-center rounded-full opacity-0 group-hover:opacity-100 focus-within:opacity-100 hover:bg-black/10 focus-visible:opacity-100 focus-visible:outline-2 focus-visible:outline-ring" aria-label="Add reaction" aria-expanded={pickerOpen} onclick={() => (pickerOpen = !pickerOpen)}>
          <Plus class="size-3.5" aria-hidden="true" />
        </button>
        {#if pickerOpen}
          <span class="absolute right-1 bottom-8 z-20 flex flex-wrap justify-end gap-1 rounded-full px-1 py-0.5" style="background: color-mix(in srgb, var(--foreground) 8%, transparent);" role="group" aria-label="Choose a reaction">
            {#each preset as em (em)}
              <button type="button" class="rounded-full px-1 text-sm hover:scale-110 focus-visible:outline-2 focus-visible:outline-ring" aria-label={"React with " + em}
                onclick={() => { pickerOpen = false; void chatStore.toggleReaction(message, em); }}>{em}</button>
            {/each}
          </span>
        {/if}
      {/if}

      <p class="mt-0.5 flex items-center justify-end gap-1 text-[11px] opacity-70">
        {#if message.edited}<span>edited</span>{/if}
        <span>{time}</span>
        {#if message.fromMe}<CheckCheck class="size-3.5" aria-label="Read" />{/if}
      </p>
    </div>

    <div class="absolute top-1 {message.fromMe ? '-right-7' : '-left-7'} opacity-0 group-hover:opacity-100 focus-within:opacity-100">
      <DropdownMenu.Root>
        <DropdownMenu.Trigger>
          {#snippet child({ props })}
            <button {...props} type="button" class="flex size-6 items-center justify-center rounded-full bg-background shadow focus-visible:outline-2 focus-visible:outline-ring" aria-label="Message actions">
              <MoreVertical class="size-4" aria-hidden="true" />
            </button>
          {/snippet}
        </DropdownMenu.Trigger>
        <DropdownMenu.Content>
          <DropdownMenu.Item onclick={() => (chatStore.replyTo = message)}><Reply /> Reply</DropdownMenu.Item>
          {#if message.fromMe}
            <DropdownMenu.Item onclick={() => (chatStore.editing = message)}><Pencil /> Edit</DropdownMenu.Item>
          {/if}
          <DropdownMenu.Item onclick={() => void chatStore.forwardMessage(message)}><Forward /> Forward</DropdownMenu.Item>
          <DropdownMenu.Item onclick={copyText}><Copy /> Copy</DropdownMenu.Item>
          <DropdownMenu.Separator />
          <DropdownMenu.Item variant="destructive" onclick={() => void chatStore.deleteMessage(message)}><Trash2 /> Delete</DropdownMenu.Item>
        </DropdownMenu.Content>
      </DropdownMenu.Root>
    </div>
  </div>
</div>