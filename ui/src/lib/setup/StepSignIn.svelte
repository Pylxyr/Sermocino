<script lang="ts">
  // Steps 3 and 4: signing in the bot account or the channel account. Three
  // states: not signed in, waiting for the browser, signed in. Cancel ends the
  // wait at once; leaving the step ends it too, so a wait never outlives the
  // screen that shows it.
  import { onDestroy, tick } from "svelte";
  import { cancelSignIn, reasonOf, signIn, signOut, type Account, type SignedIn } from "../api";
  import ConfirmDialog from "../ConfirmDialog.svelte";

  let {
    account,
    signedIn,
    botRunning,
    onchanged,
    onsignedin,
  }: {
    account: Account;
    /** Who is signed in as `account` now, if anyone. */
    signedIn: SignedIn | null;
    botRunning: boolean;
    /** Reloads the setup after a sign-in or sign-out. */
    onchanged: () => Promise<void>;
    /** After a successful sign-in, once the setup is reloaded. */
    onsignedin: () => void;
  } = $props();

  const intro: Record<Account, string> = {
    bot: "Use the Twitch account that will talk in chat. Twitch opens in your browser.",
    broadcaster: "Now use your own channel account, so the bot can read and speak in your chat.",
  };

  let waiting = $state(false);
  let signingOut = $state(false);
  let confirmingSignOut = $state(false);
  let error = $state<string | null>(null);

  /** Counts sign-ins, so the answer to one that was cancelled is ignored. */
  let attempt = 0;
  let destroyed = false;

  let mainButton = $state<HTMLButtonElement>();
  let cancelButton = $state<HTMLButtonElement>();

  async function start() {
    if (waiting || signingOut) return;
    const mine = ++attempt;
    error = null;
    waiting = true;
    await tick();
    cancelButton?.focus();
    try {
      await signIn(account);
      if (destroyed) return;
      await onchanged();
      if (destroyed || mine !== attempt) return;
      waiting = false;
      onsignedin();
    } catch (err) {
      if (destroyed || mine !== attempt) return;
      waiting = false;
      error = reasonOf(err);
      await tick();
      mainButton?.focus();
    }
  }

  async function cancel() {
    // Back to the step at once; the stopped sign-in's answer is ignored.
    attempt++;
    waiting = false;
    void cancelSignIn();
    await tick();
    mainButton?.focus();
  }

  function askToSignOut() {
    error = null;
    if (botRunning) confirmingSignOut = true;
    else void runSignOut();
  }

  async function runSignOut() {
    confirmingSignOut = false;
    signingOut = true;
    try {
      await signOut(account);
      if (destroyed) return;
      await onchanged();
    } catch (err) {
      if (destroyed) return;
      error = reasonOf(err);
    }
    signingOut = false;
    await tick();
    mainButton?.focus();
  }

  onDestroy(() => {
    destroyed = true;
    if (waiting) void cancelSignIn();
  });
</script>

<p class="step-text">{intro[account]}</p>

<p class="step-status" role="status">
  {#if waiting}
    Waiting for Twitch… Finish signing in in your browser.
  {:else if signedIn}
    Signed in as <strong>{signedIn.login}</strong>.
  {/if}
</p>

<div class="alert-slot" role="alert">
  {#if error}
    <p class="notice failure">{error}</p>
  {/if}
</div>

<div class="step-actions">
  {#if waiting}
    <button bind:this={cancelButton} type="button" class="button" onclick={cancel}>Cancel</button>
  {:else if signedIn}
    <button bind:this={mainButton} type="button" class="button" aria-disabled={signingOut} onclick={start}>
      Use another account
    </button>
    <button type="button" class="button" aria-disabled={signingOut} onclick={askToSignOut}>
      {signingOut ? "Signing out…" : "Sign out"}
    </button>
  {:else}
    <button bind:this={mainButton} type="button" class="button" onclick={start}>Sign in with Twitch</button>
  {/if}
</div>

<ConfirmDialog
  open={confirmingSignOut}
  title="Stop the bot and sign out {signedIn?.login ?? ''}?"
  confirmLabel="Stop and sign out"
  cancelLabel="Keep running"
  onconfirm={runSignOut}
  oncancel={() => (confirmingSignOut = false)}
>
  <p>The bot needs both sign-ins, so it leaves the chat now. Sign in again to start it.</p>
</ConfirmDialog>
