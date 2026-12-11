<script lang="ts">
  import { onMount } from "svelte";
  import Eye from "@lucide/svelte/icons/eye";
  import EyeOff from "@lucide/svelte/icons/eye-off";
  import Lock from "@lucide/svelte/icons/lock";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { appStore, errorCode, errorMessage } from "$lib/stores/app.svelte";

  let apiId = $state("");
  let apiHash = $state("");
  let phone = $state("");
  let code = $state("");
  let password = $state("");
  let showPassword = $state(false);
  let localError = $state<string | null>(null);
  let fieldError = $state<string | null>(null);
  let busy = $state(false);
  let resendLeft = $state(0);

  const auth = $derived(appStore.auth);
  const step = $derived(auth.kind);

  $effect(() => {
    if (auth.kind === "wait_code") {
      resendLeft = auth.resendInSec;
    }
  });
  onMount(() => {
    const t = setInterval(() => { if (resendLeft > 0) resendLeft -= 1; }, 1000);
    return () => clearInterval(t);
  });

  function friendlyError(e: unknown): string {
    if (errorCode(e) === "invalid_code") return "That code did not match. Check the code and try again. (Demo hint: 12345)";
    if (errorCode(e) === "keychain_unavailable") return "No OS keychain is available, so credentials cannot be stored securely. Login stopped — nothing was saved in plaintext.";
    return errorMessage(e);
  }
  async function run(fn: () => Promise<void>) {
    busy = true; localError = null; fieldError = null;
    try { await fn(); }
    catch (e) { localError = friendlyError(e); }
    finally { busy = false; }
  }
  function submitCredentials(ev: Event) {
    ev.preventDefault();
    fieldError = null;
    if (!/^\d+$/.test(apiId.trim()) || Number(apiId) <= 0) { fieldError = "API ID must contain digits only and be greater than zero."; return; }
    if (!/^[a-fA-F0-9]{32}$/.test(apiHash.trim())) { fieldError = "API hash must be exactly 32 hexadecimal characters."; return; }
    void run(async () => { await appStore.setCredentials(apiId.trim(), apiHash.trim()); });
  }
  function submitPhone(ev: Event) {
    ev.preventDefault();
    void run(async () => { await appStore.submitAuthField("phone", phone.trim()); });
  }
  function submitCode(ev: Event) {
    ev.preventDefault();
    void run(async () => { await appStore.submitAuthField("code", code.trim()); });
  }
  function resendCode() {
    void run(async () => {
      const masked = auth.kind === "wait_code" ? auth.phoneMasked : "";
      const next = await appStore.submitAuthField("phone", masked || phone.trim() || "+10000000000");
      if (next.kind === "wait_code") resendLeft = next.resendInSec;
    });
  }
  function submitPassword(ev: Event) {
    ev.preventDefault();
    void run(async () => { await appStore.submitAuthField("password", password); });
  }
</script>

<div class="flex min-h-screen flex-col items-center justify-center bg-background px-4 py-10">
  <div class="w-full max-w-sm">
    <div class="mb-6 flex items-center justify-between">
      <h1 class="text-lg font-semibold">Telegram</h1>
      {#if appStore.engineInfo?.spike}<Badge variant="destructive">SPIKE DEMO DATA</Badge>{/if}
    </div>

    {#if appStore.loading}
      <p class="text-sm text-muted-foreground" role="status">Loading…</p>
    {:else if step === "wait_credentials"}
      <h2 class="text-base font-semibold">Enter your API credentials</h2>
      <p class="mt-1 text-sm text-muted-foreground">Use your own Telegram API ID and hash. They are stored only in the OS keychain.</p>
      <p class="mt-2 text-sm"><a class="text-primary underline underline-offset-4" href="https://my.telegram.org" target="_blank" rel="noreferrer">Get credentials at my.telegram.org</a></p>
      <form class="mt-4 flex flex-col gap-3" onsubmit={submitCredentials} novalidate>
        <label class="text-sm font-medium" for="auth-api-id">API ID</label>
        <Input id="auth-api-id" data-testid="auth-api-id" inputmode="numeric" autocomplete="off" placeholder="e.g. 1234567" bind:value={apiId} aria-invalid={fieldError ? true : undefined} />
        <label class="text-sm font-medium" for="auth-api-hash">API hash</label>
        <Input id="auth-api-hash" data-testid="auth-api-hash" autocomplete="off" placeholder="32 hexadecimal characters" bind:value={apiHash} aria-invalid={fieldError ? true : undefined} />
        {#if fieldError}<p class="text-sm text-destructive" role="alert">{fieldError}</p>{/if}
        <Button type="submit" disabled={busy}>{busy ? "Saving…" : "Save credentials"}</Button>
      </form>
    {:else if step === "wait_phone"}
      <h2 class="text-base font-semibold">Your phone number</h2>
      <p class="mt-1 text-sm text-muted-foreground">We will send a sign-in code to this number.</p>
      <form class="mt-4 flex flex-col gap-3" onsubmit={submitPhone}>
        <label class="text-sm font-medium" for="auth-phone">Phone number</label>
        <Input id="auth-phone" data-testid="auth-phone" type="tel" autocomplete="tel" placeholder="+1 555 000 1234" bind:value={phone} />
        <Button type="submit" disabled={busy || !phone.trim()}>{busy ? "Sending…" : "Send code"}</Button>
      </form>
    {:else if auth.kind === "wait_code"}
      <h2 class="text-base font-semibold">Enter the code</h2>
      <p class="mt-1 text-sm text-muted-foreground">Sent to {auth.phoneMasked}.</p>
      <p class="mt-1 text-xs text-muted-foreground">Spike demo hint: the demo code is <strong>12345</strong>.</p>
      <form class="mt-4 flex flex-col gap-3" onsubmit={submitCode}>
        <label class="text-sm font-medium" for="auth-code">Sign-in code</label>
        <Input id="auth-code" data-testid="auth-code" inputmode="numeric" autocomplete="one-time-code" placeholder="12345" bind:value={code} />
        <Button type="submit" disabled={busy || !code.trim()}>{busy ? "Checking…" : "Confirm code"}</Button>
      </form>
      <div class="mt-3 flex items-center justify-between text-sm">
        <span class="text-muted-foreground">{resendLeft > 0 ? "Resend code in " + resendLeft + "s" : "Did not get a code?"}</span>
        <Button variant="link" size="sm" disabled={resendLeft > 0 || busy} onclick={resendCode}>Resend code</Button>
      </div>
    {:else if step === "wait_password"}
      <h2 class="flex items-center gap-2 text-base font-semibold"><Lock class="size-4" aria-hidden="true" /> Two-step verification</h2>
      <p class="mt-1 text-sm text-muted-foreground">Enter the password you set for your account.</p>
      <form class="mt-4 flex flex-col gap-3" onsubmit={submitPassword}>
        <label class="text-sm font-medium" for="auth-password">Password</label>
        <div class="flex items-center gap-2">
          <Input id="auth-password" data-testid="auth-password" type={showPassword ? "text" : "password"} autocomplete="current-password" bind:value={password} />
          <Button type="button" variant="ghost" size="icon" aria-label={showPassword ? "Hide password" : "Show password"} onclick={() => (showPassword = !showPassword)}>
            {#if showPassword}<EyeOff />{:else}<Eye />{/if}
          </Button>
        </div>
        <Button type="submit" disabled={busy || !password}>{busy ? "Checking…" : "Confirm password"}</Button>
      </form>
    {:else if step === "logging_out"}
      <p class="text-sm text-muted-foreground" role="status">Signing out…</p>
    {:else if step === "closed"}
      <p class="text-sm text-destructive" role="alert">The session is closed. Please restart the app to sign in again.</p>
    {/if}

    {#if localError}<p class="mt-4 rounded-md bg-destructive/10 px-3 py-2 text-sm text-destructive" role="alert">{localError}</p>{/if}
  </div>
</div>