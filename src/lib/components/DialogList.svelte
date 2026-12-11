<script lang="ts">
  import Search from "@lucide/svelte/icons/search";
  import Pin from "@lucide/svelte/icons/pin";
  import VolumeX from "@lucide/svelte/icons/volume-x";
  import Archive from "@lucide/svelte/icons/archive";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Skeleton } from "$lib/components/ui/skeleton/index.js";
  import type { Folder } from "$lib/ipc/types";
  import { dialogsStore } from "$lib/stores/dialogs.svelte";
  import { chatStore } from "$lib/stores/chat.svelte";
  import InitialAvatar from "./InitialAvatar.svelte";

  let query = $state("");
  const folders: { value: Folder; label: string }[] = [
    { value: "all", label: "All" }, { value: "unread", label: "Unread" },
    { value: "pinned", label: "Pinned" }, { value: "archive", label: "Archive" },
  ];
  const filtered = $derived(dialogsStore.items.filter((d) => {
    const q = query.trim().toLowerCase();
    return !q || d.title.toLowerCase().includes(q) || d.lastText.toLowerCase().includes(q);
  }));

  function fmtTime(at: number): string {
    const dt = new Date(at); const now = new Date();
    const sameDay = dt.toDateString() === now.toDateString();
    if (sameDay) return dt.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    const yesterday = new Date(now); yesterday.setDate(now.getDate() - 1);
    if (dt.toDateString() === yesterday.toDateString()) return "Yesterday";
    return dt.toLocaleDateString([], { month: "short", day: "numeric" });
  }
  function onListKeydown(ev: KeyboardEvent) {
    if (ev.key !== "ArrowDown" && ev.key !== "ArrowUp") return;
    const rows = Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid="dialog-row"]'));
    if (!rows.length) return;
    ev.preventDefault();
    const idx = rows.indexOf(document.activeElement as HTMLButtonElement);
    const next = ev.key === "ArrowDown" ? Math.min(rows.length - 1, idx + 1) : Math.max(0, idx - 1);
    rows[idx < 0 ? 0 : next]?.focus();
  }
  function clearSearch() {
    query = "";
    if (dialogsStore.folder !== "all") dialogsStore.setFolder("all");
  }
</script>

<section aria-label="Chats" class="flex min-h-0 w-[320px] shrink-0 flex-col border-r border-border bg-background" style="width: var(--tg-sidebar);">
  <div class="flex items-center gap-2 px-3 pt-3">
    <Search class="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
    <input
      type="search" aria-label="Search chats" placeholder="Search" bind:value={query} data-testid="dialog-search"
      class="h-9 w-full rounded-full border border-input bg-muted/40 px-3 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring"
    />
  </div>
  <div class="flex gap-1 overflow-x-auto px-3 py-2" role="tablist" aria-label="Chat folders">
    {#each folders as f (f.value)}
      <Button size="sm" variant={dialogsStore.folder === f.value ? "default" : "ghost"} role="tab" aria-selected={dialogsStore.folder === f.value}
        onclick={() => dialogsStore.setFolder(f.value)}>{f.label}</Button>
    {/each}
  </div>

  <div class="min-h-0 flex-1 overflow-y-auto pb-2" role="listbox" tabindex="-1" aria-label="Dialogs" onkeydown={onListKeydown}>
    {#if dialogsStore.loading && dialogsStore.items.length === 0}
      <div class="flex flex-col gap-2 px-3 py-2" aria-label="Loading chats">
        {#each [1, 2, 3, 4, 5] as n (n)}<Skeleton class="h-[72px] w-full rounded-xl" />{/each}
      </div>
    {:else if dialogsStore.error && dialogsStore.items.length === 0}
      <div class="px-4 py-8 text-center">
        <p class="text-sm text-destructive" role="alert">Chats could not be loaded.</p>
        <p class="mt-1 text-xs text-muted-foreground">{dialogsStore.error}</p>
        <Button class="mt-3" variant="outline" size="sm" onclick={() => dialogsStore.load()}>Retry</Button>
      </div>
    {:else if filtered.length === 0}
      <div class="flex flex-col items-center gap-2 px-4 py-10 text-center">
        {#if dialogsStore.folder === "archive"}<Archive class="size-8 text-muted-foreground" aria-hidden="true" />{/if}
        <p class="text-sm font-medium">No chats match</p>
        <p class="text-xs text-muted-foreground">{query ? "Nothing matches your search in this folder." : "There are no chats in this folder yet."}</p>
        <Button variant="outline" size="sm" onclick={clearSearch}>Clear search</Button>
      </div>
    {:else}
      {#each filtered as d (d.chatId)}
        <button
          type="button" data-testid="dialog-row" role="option" aria-selected={chatStore.openChatId === d.chatId}
          class="relative flex w-full items-center gap-3 px-3 text-left hover:bg-muted/60 focus-visible:outline-2 focus-visible:outline-ring"
          class:bg-muted={chatStore.openChatId === d.chatId}
          style="min-height: var(--tg-dialog-row);"
          onclick={() => void chatStore.openChat(d)}
        >
          <span class="relative shrink-0">
            <InitialAvatar title={d.title} hue={d.hue} />
            {#if d.online}<span aria-label="Online" class="absolute right-0 bottom-0 size-3 rounded-full border-2 border-background bg-green-500"></span>{/if}
          </span>
          <span class="min-w-0 flex-1">
            <span class="flex items-center gap-1.5">
              <span class="truncate text-sm font-medium">{d.title}</span>
              {#if d.muted}<VolumeX class="size-3.5 shrink-0 text-muted-foreground" aria-label="Muted" />{/if}
              {#if d.pinned}<Pin class="size-3.5 shrink-0 text-muted-foreground" aria-label="Pinned" />{/if}
              <span class="ml-auto shrink-0 text-xs text-muted-foreground">{fmtTime(d.lastAt)}</span>
            </span>
            <span class="mt-0.5 flex items-center gap-2">
              <span class="truncate text-xs text-muted-foreground">{d.lastFromMe ? "You: " : ""}{d.lastText}</span>
              {#if d.unread > 0}
                <Badge class="ml-auto shrink-0" style={d.muted ? "background-color: var(--muted-foreground);" : "background-color: var(--tg-accent); color: white;"}>{d.unread > 99 ? "99+" : d.unread}</Badge>
              {/if}
            </span>
          </span>
        </button>
      {/each}
    {/if}
  </div>
</section>