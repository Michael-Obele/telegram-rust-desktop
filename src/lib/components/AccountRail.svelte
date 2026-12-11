<script lang="ts">
  import SettingsIcon from "@lucide/svelte/icons/settings";
  import LogOutIcon from "@lucide/svelte/icons/log-out";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { appStore } from "$lib/stores/app.svelte";
  import InitialAvatar from "./InitialAvatar.svelte";

  let confirmOpen = $state(false);
  const account = $derived(appStore.accounts[0] ?? null);
  const displayName = $derived(account?.displayName ?? "Demo User");
</script>

<nav aria-label="Account" class="flex w-16 shrink-0 flex-col items-center gap-3 border-r border-border bg-muted/40 py-3" style="width: var(--tg-rail);">
  <InitialAvatar title={displayName} hue={210} />
  <div class="mt-auto flex flex-col items-center gap-2">
    <Button variant="ghost" size="icon" aria-label="Settings" title="Settings" onclick={() => (appStore.settingsOpen = true)}>
      <SettingsIcon />
    </Button>
    <Button variant="ghost" size="icon" aria-label="Log out" title="Log out" onclick={() => (confirmOpen = true)}>
      <LogOutIcon />
    </Button>
  </div>
</nav>

<Dialog.Root bind:open={confirmOpen}>
  <Dialog.Content class="border border-border bg-popover text-popover-foreground shadow-xl">
    <Dialog.Header>
      <Dialog.Title>Log out?</Dialog.Title>
      <Dialog.Description>This wipes the demo account credentials and returns to sign-in. Demo data in the browser stays labelled as spike data.</Dialog.Description>
    </Dialog.Header>
    <Dialog.Footer>
      <Button variant="outline" onclick={() => (confirmOpen = false)}>Cancel</Button>
      <Button variant="destructive" onclick={() => { confirmOpen = false; void appStore.logout(); }}>Log out</Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>