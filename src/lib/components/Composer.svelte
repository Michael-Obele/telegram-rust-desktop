<script lang="ts">
  import { tick } from "svelte";
  import Paperclip from "@lucide/svelte/icons/paperclip";
  import Send from "@lucide/svelte/icons/send";
  import Smile from "@lucide/svelte/icons/smile";
  import X from "@lucide/svelte/icons/x";
  import RefreshCw from "@lucide/svelte/icons/refresh-cw";
  import { Button } from "$lib/components/ui/button/index.js";
  import { appStore } from "$lib/stores/app.svelte";
  import { chatStore } from "$lib/stores/chat.svelte";
  import type { MessageMedia } from "$lib/ipc/types";

  const EMOJIS = ["😀","😁","😂","🤣","😊","😍","😘","😎","🤔","😐","😢","😭","😡","👍","👎","👏","🙏","🔥","❤️","💔","🎉","🎂","🌟","⭐","✅","❌","💯","👀","🚀","🐱","🐶","🌸","☀️","🌙","⚡","🎵","🏆","💡","📌","✨"];

  let textareaEl = $state<HTMLTextAreaElement | null>(null);
  let fileEl = $state<HTMLInputElement | null>(null);
  let composing = $state(false);
  let emojiOpen = $state(false);
  let localText = $state("");

  const chatId = $derived(chatStore.openChatId ?? "");
  const editing = $derived(chatStore.editing);

  // Sync draft when chat changes or editing starts.
  let lastInitKey = "";
  $effect(() => {
    const key = chatId + "|" + (editing?.id ?? "");
    if (key !== lastInitKey) {
      lastInitKey = key;
      localText = editing ? editing.text : chatStore.draftFor(chatId);
      void tick().then(autoGrow);
    }
  });

  function autoGrow() {
    if (!textareaEl) return;
    textareaEl.style.height = "auto";
    textareaEl.style.height = Math.min(160, Math.max(40, textareaEl.scrollHeight)) + "px";
  }
  function onInput() {
    if (!editing) chatStore.setDraft(chatId, localText);
    autoGrow();
  }
  async function doSend() {
    const text = localText;
    if (!text.trim() && !editing) return;
    await chatStore.send(text);
    if (!chatStore.failed) { localText = editing ? localText : ""; }
    if (!chatStore.failed && !chatStore.editing) localText = "";
    void tick().then(autoGrow);
  }
  function onKeydown(ev: KeyboardEvent) {
    if (ev.key !== "Enter") return;
    if (composing || ev.isComposing) return;
    if (!appStore.settings.enterToSend) return;
    if (ev.shiftKey) return;
    ev.preventDefault();
    void doSend();
  }
  function insertEmoji(em: string) {
    emojiOpen = false;
    const ta = textareaEl;
    if (!ta) { localText += em; return; }
    const start = ta.selectionStart ?? localText.length;
    const end = ta.selectionEnd ?? localText.length;
    localText = localText.slice(0, start) + em + localText.slice(end);
    chatStore.setDraft(chatId, localText);
    void tick().then(() => { ta.focus(); ta.selectionStart = ta.selectionEnd = start + em.length; autoGrow(); });
  }
  async function sendFiles(files: FileList | File[]) {
    const list = Array.from(files);
    for (const f of list) {
      const isImage = f.type.startsWith("image/");
      const media: MessageMedia = isImage
        ? { kind: "photo", label: f.name || "Pasted image", durationSec: null }
        : { kind: "file", label: f.name || "Attached file", durationSec: null };
      await chatStore.sendMedia(media, media.label ?? "Media");
    }
  }
  function onFileChange(ev: Event) {
    const input = ev.currentTarget as HTMLInputElement;
    if (input.files && input.files.length) void sendFiles(input.files);
    input.value = "";
  }
  function onPaste(ev: ClipboardEvent) {
    const items = ev.clipboardData?.items;
    if (!items) return;
    const files: File[] = [];
    for (const item of Array.from(items)) {
      if (item.type.startsWith("image/")) {
        const f = item.getAsFile(); if (f) files.push(f);
      }
    }
    if (files.length) { ev.preventDefault(); void sendFiles(files); }
  }
  function cancelReplyOrEdit() {
    chatStore.replyTo = null;
    if (chatStore.editing) { chatStore.editing = null; localText = ""; chatStore.setDraft(chatId, ""); }
  }
</script>

<div class="relative border-t border-border bg-background px-3 py-2">
  {#if chatStore.replyTo || editing}
    <div class="mb-2 flex items-center gap-2 rounded-lg bg-muted/60 px-3 py-1.5 text-xs">
      <span class="min-w-0 flex-1 truncate">
        {#if editing}<strong>Editing:</strong> {editing.text}{:else}<strong>Reply to:</strong> {chatStore.replyTo?.text || chatStore.replyTo?.media.label}{/if}
      </span>
      <Button variant="ghost" size="icon-xs" aria-label="Cancel reply or edit" onclick={cancelReplyOrEdit}><X /></Button>
    </div>
  {/if}
  {#if chatStore.failed}
    <div class="mb-2 flex items-center gap-2 rounded-lg bg-destructive/10 px-3 py-1.5 text-xs text-destructive" role="alert">
      <span class="min-w-0 flex-1 truncate">Message failed to send. It is saved as a draft.</span>
      <Button variant="outline" size="sm" onclick={() => void chatStore.retryFailed()}><RefreshCw /> Retry</Button>
      <Button variant="ghost" size="icon-xs" aria-label="Dismiss failed send" onclick={() => (chatStore.failed = null)}><X /></Button>
    </div>
  {/if}

  {#if emojiOpen}
    <div class="absolute bottom-full left-3 z-20 mb-2 w-[320px] rounded-xl border border-border bg-popover p-2 shadow-lg" role="group" aria-label="Emoji picker">
      <div class="grid max-w-full grid-cols-8 gap-1">
        {#each EMOJIS as em (em)}
          <button type="button" class="rounded-md p-1 text-lg hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring" aria-label={"Insert emoji " + em} onclick={() => insertEmoji(em)}>{em}</button>
        {/each}
      </div>
    </div>
  {/if}

  <div class="flex items-end gap-1.5">
    <Button variant="ghost" size="icon" aria-label="Attach file" title="Attach file" onclick={() => fileEl?.click()}><Paperclip /></Button>
    <input bind:this={fileEl} type="file" multiple class="sr-only" aria-label="Choose files to attach" onchange={onFileChange} />
    <textarea
      bind:this={textareaEl}
      bind:value={localText}
      data-testid="composer-input"
      aria-label="Message"
      placeholder="Message"
      rows={1}
      class="max-h-40 min-h-10 flex-1 resize-none rounded-[20px] border border-input bg-muted/40 px-3.5 py-2.5 text-[length:var(--app-text-size)] outline-none focus-visible:ring-2 focus-visible:ring-ring"
      style="border-radius: 20px;"
      oninput={onInput}
      onkeydown={onKeydown}
      onpaste={onPaste}
      oncompositionstart={() => (composing = true)}
      oncompositionend={() => (composing = false)}
    ></textarea>
    <Button variant="ghost" size="icon" aria-label="Emoji" aria-expanded={emojiOpen} title="Emoji" onclick={() => (emojiOpen = !emojiOpen)}><Smile /></Button>
    <Button size="icon" data-testid="send-btn" aria-label="Send message" disabled={!localText.trim()} onclick={doSend}><Send /></Button>
  </div>
</div>