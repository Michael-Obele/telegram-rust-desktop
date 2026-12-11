<script lang="ts">
  import { onMount } from "svelte";
  import Gauge from "@lucide/svelte/icons/gauge";
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import { Button } from "$lib/components/ui/button/index.js";
  import { appStore } from "$lib/stores/app.svelte";
  import { chatStore } from "$lib/stores/chat.svelte";
  import { dialogsStore } from "$lib/stores/dialogs.svelte";

  let expanded = $state(false);
  let mounted = $state(0);
  let fps = $state(0);

  onMount(() => {
    let raf = 0; let frames = 0; let last = performance.now(); let alive = true;
    const loop = (t: number) => {
      if (!alive) return;
      frames++;
      if (t - last >= 1000) { fps = frames; frames = 0; last = t; }
      raf = requestAnimationFrame(loop);
    };
    raf = requestAnimationFrame(loop);
    const iv = setInterval(() => { mounted = document.querySelectorAll("[data-message-row]").length; }, 250);
    return () => { alive = false; cancelAnimationFrame(raf); clearInterval(iv); };
  });

  async function jumpOldest() {
    await chatStore.jumpToOldest();
    mounted = document.querySelectorAll("[data-message-row]").length;
  }
  async function open10k() {
    const all = dialogsStore.items.find((d) => d.chatId === "c-spike-10k");
    if (all) { await chatStore.openChat(all); return; }
    // Load the all folder then retry once.
    await dialogsStore.load(null, "all");
    const found = dialogsStore.items.find((d) => d.chatId === "c-spike-10k");
    if (found) await chatStore.openChat(found);
  }
</script>

<div data-testid="spike-panel" class="fixed left-3 bottom-24 z-40 flex w-60 flex-col rounded-xl border border-border bg-popover text-popover-foreground shadow-xl">
  <button type="button" class="flex items-center gap-2 px-3 py-2 text-xs font-semibold focus-visible:outline-2 focus-visible:outline-ring" aria-expanded={expanded} onclick={() => (expanded = !expanded)}>
    <Gauge class="size-4" aria-hidden="true" /> Spike panel
    <ChevronDown class="ml-auto size-4 transition-transform {expanded ? 'rotate-180' : ''}" aria-hidden="true" />
  </button>
  {#if expanded}
    <div class="flex flex-col gap-2 border-t border-border px-3 py-2 text-xs">
      <p>Engine: <strong>{appStore.engineInfo?.kind ?? "—"}</strong> ({appStore.client?.transport ?? "—"})</p>
      <p>Mounted rows: <strong>{mounted}</strong> <span class="text-muted-foreground">(live [data-message-row])</span></p>
      <p>FPS: <strong>{fps}</strong></p>
      <p class="text-muted-foreground">Loaded window: {chatStore.messages.length} · chat: {chatStore.openChatId ?? "none"}</p>
      <Button size="sm" variant="outline" disabled={!chatStore.openChatId || chatStore.loadingOlder} onclick={() => void jumpOldest()}>Jump to oldest</Button>
      <Button size="sm" variant="outline" onclick={() => void open10k()}>10k chat</Button>
    </div>
  {/if}
</div>