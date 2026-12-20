<script lang="ts">
  // Steps 3 and 4: signing in the bot account or the channel account. Three
  // states: not signed in, waiting for the browser, signed in. No browser
  // opens: while waiting, the step hands over the sign-in link to copy into the
  // browser where the right Twitch account is signed in. Cancel ends the wait
  // at once; leaving the step ends it too, so a wait never outlives the screen
  // that shows it.
  import { onDestroy, tick } from "svelte";
  import { cancelSignIn, reasonOf, signIn, signOut, type Account, type SignedIn } from "../api";
  import ConfirmDialog from "../ConfirmDialog.svelte";
  import CopyText from "../CopyText.svelte";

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
    bot: "Use the Twitch account that will talk in chat.",
    broadcaster: "Now use your own channel account, so the bot can read and speak in your chat.",
  };

  const signedInAs: Record<Account, string> = {
    bot: "the bot account",
    broadcaster: "your channel account",
  };

  let waiting = $state(false);
  /** The link to Twitch's sign-in page, once Sermocino is ready for the browser to come back. */
  let link = $state<string | null>(null);
  let copyLink = $state<CopyText>();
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
    link = null;
    waiting = true;
    await tick();
    // Until the link arrives (a moment), focus waits on Cancel.
    cancelButton?.focus();
    try {
      await signIn(account, async (url) => {
        if (destroyed || mine !== attempt) return;
        link = url;
        await tick();
        copyLink?.focus();
      });
      if (destroyed) return;
      await onchanged();
      if (destroyed || mine !== attempt) return;
      waiting = false;
      link = null;
      onsignedin();
    } catch (err) {
      if (destroyed || mine !== attempt) return;
      waiting = false;
      link = null;
      error = reasonOf(err);
      await tick();
      mainButton?.focus();
    }
  }

  async function cancel() {
    // Back to the step at once; the stopped sign-in's answer is ignored.
    attempt++;
    waiting = false;
    link = null;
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
    Waiting for you to sign in on Twitch…
  {:else if signedIn}
    Signed in as <strong>{signedIn.login}</strong>.
  {/if}
</p>

<div class="alert-slot" role="alert">
  {#if error}
    <p class="notice failure">{error}</p>
  {/if}
</div>

{#if waiting && link}
  <p class="step-text">Copy the link and open it in a browser where you're signed in to Twitch as {signedInAs[account]}.</p>
  <CopyText bind:this={copyLink} value={link} name="the sign-in link" label="Copy sign-in link" showValue={false} />
{/if}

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
