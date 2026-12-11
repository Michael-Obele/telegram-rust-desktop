<script lang="ts">
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import Input from "$lib/components/ui/input/input.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import { appStore } from "$lib/stores/app.svelte";
  import type { ThemeName } from "$lib/ipc/types";

  let downloadsDraft = $state("");
  let confirmLogout = $state(false);
  $effect(() => { if (appStore.settingsOpen) downloadsDraft = appStore.settings.downloadsDir; });

  const themes: { value: ThemeName; label: string }[] = [
    { value: "system", label: "System" }, { value: "light", label: "Light" }, { value: "dark", label: "Dark" },
  ];
</script>

<Dialog.Root bind:open={appStore.settingsOpen}>
  <Dialog.Content class="border border-border bg-popover text-popover-foreground shadow-xl sm:max-w-md">
    <Dialog.Header>
      <Dialog.Title>Settings</Dialog.Title>
      <Dialog.Description>Appearance and demo engine information.</Dialog.Description>
    </Dialog.Header>

    <div class="flex flex-col gap-5 text-sm">
      <fieldset>
        <legend class="mb-2 font-medium">Theme</legend>
        <div class="flex flex-col gap-1.5" role="radiogroup" aria-label="Theme">
          {#each themes as t (t.value)}
            <label class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 hover:bg-muted/60">
              <input type="radio" name="theme" value={t.value} checked={appStore.settings.theme === t.value} onchange={() => void appStore.updateSettings({ theme: t.value })} />
              {t.label}
            </label>
          {/each}
        </div>
      </fieldset>

      <div>
        <label class="mb-1 block font-medium" for="text-size">Text size · {appStore.settings.textSize}px</label>
        <input id="text-size" data-testid="settings-text-size" type="range" min="12" max="20" step="1" value={appStore.settings.textSize}
          class="w-full accent-[#3390ec]"
          oninput={(e) => void appStore.updateSettings({ textSize: Number((e.currentTarget as HTMLInputElement).value) }, false)}
          onchange={(e) => void appStore.updateSettings({ textSize: Number((e.currentTarget as HTMLInputElement).value) })} />
        <div class="flex justify-between text-xs text-muted-foreground"><span>12</span><span>20</span></div>
      </div>

      <label class="flex cursor-pointer items-center gap-3">
        <input type="checkbox" checked={appStore.settings.enterToSend} onchange={(e) => void appStore.updateSettings({ enterToSend: (e.currentTarget as HTMLInputElement).checked })} class="size-4 accent-[#3390ec]" />
        <span><span class="font-medium">Enter sends message</span><span class="block text-xs text-muted-foreground">Shift+Enter always adds a new line. IME composition Enter never sends.</span></span>
      </label>

      <div>
        <label class="mb-1 block font-medium" for="downloads-dir">Downloads folder</label>
        <div class="flex gap-2">
          <Input id="downloads-dir" data-testid="settings-downloads-dir" bind:value={downloadsDraft} />
          <Button variant="outline" onclick={() => void appStore.updateSettings({ downloadsDir: downloadsDraft })}>Save</Button>
        </div>
      </div>

      <Separator />

      <div>
        <p class="mb-1 font-medium">Engine</p>
        {#if appStore.engineInfo}
          <p class="text-xs text-muted-foreground">Kind: {appStore.engineInfo.kind} · Transport: {appStore.client?.transport ?? "—"} · {appStore.engineInfo.label}</p>
          {#if appStore.engineInfo.spike}
            <Badge variant="destructive" class="mt-2">SPIKE DEMO DATA</Badge>
            <p class="mt-2 text-xs leading-relaxed text-muted-foreground">This spike build runs a deterministic mock engine behind the same IPC contract a real engine will use. Dialogs, messages and media are generated demo data — media items are labelled placeholders with no downloaded bytes. Nothing here is a real Telegram account or conversation.</p>
          {/if}
        {:else}
          <p class="text-xs text-muted-foreground">Engine information unavailable.</p>
        {/if}
      </div>
    </div>

    <Dialog.Footer>
      {#if confirmLogout}
        <Button variant="outline" onclick={() => (confirmLogout = false)}>Keep account</Button>
        <Button variant="destructive" onclick={() => { confirmLogout = false; void appStore.logout(); }}>Confirm log out</Button>
      {:else}
        <Button variant="destructive" onclick={() => (confirmLogout = true)}>Log out</Button>
      {/if}
      <Button onclick={() => (appStore.settingsOpen = false)}>Done</Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>