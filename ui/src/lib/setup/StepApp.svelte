<script lang="ts">
  // Step 2: the Twitch app's client ID and secret. Saved credentials show as
  // their client ID with Replace…; the secret never comes back from Sermocino.
  // Fields are checked on leaving them and on saving, with the same rules as
  // Sermocino's own check, and an error goes away as soon as the field changes.
  import { tick } from "svelte";
  import { reasonOf, saveAppCredentials } from "../api";
  import CopyText from "../CopyText.svelte";

  let {
    clientId,
    redirectUrl,
    onsaved,
  }: {
    /** The saved client ID, or `null` before the app is set up. */
    clientId: string | null;
    redirectUrl: string;
    /** Runs after a successful save; reloads the setup and moves on. */
    onsaved: () => Promise<void>;
  } = $props();

  const id = $props.id();

  let replacing = $state(false);
  const editing = $derived(clientId === null || replacing);

  let idValue = $state("");
  let secretValue = $state("");
  let showSecret = $state(false);

  // A field is checked on blur only once something was typed in it.
  const touched = { id: false, secret: false };
  let idError = $state<string | null>(null);
  let secretError = $state<string | null>(null);

  let saving = $state(false);
  /** Shown only if saving takes longer than 100 ms. */
  let savingShown = $state(false);
  let saveError = $state<string | null>(null);

  let idInput = $state<HTMLInputElement>();
  let secretInput = $state<HTMLInputElement>();
  let replaceButton = $state<HTMLButtonElement>();

  const MAX_LEN = 100;

  /** The same rules as `AppCredentials::new` in sermocino-core. */
  function check(value: string, field: "client ID" | "client secret"): string | null {
    const trimmed = value.trim();
    if (!trimmed) {
      return field === "client ID"
        ? "Paste the client ID from your app in the Twitch developer console."
        : "Paste the client secret from the same app.";
    }
    if (/\s/.test(trimmed)) return `The ${field} can't contain spaces.`;
    if ([...trimmed].length > MAX_LEN) return `The ${field} is longer than Twitch's (100 characters).`;
    return null;
  }

  async function replace() {
    replacing = true;
    // The saved ID is the likely one to keep; the secret is always typed again.
    idValue = clientId ?? "";
    secretValue = "";
    idError = secretError = saveError = null;
    touched.id = touched.secret = false;
    await tick();
    idInput?.focus();
  }

  async function keepSaved() {
    replacing = false;
    secretValue = "";
    idError = secretError = saveError = null;
    await tick();
    replaceButton?.focus();
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (saving) return;
    idError = check(idValue, "client ID");
    secretError = check(secretValue, "client secret");
    if (idError || secretError) {
      (idError ? idInput : secretInput)?.focus();
      return;
    }
    saving = true;
    saveError = null;
    const shown = setTimeout(() => (savingShown = true), 100);
    try {
      await saveAppCredentials(idValue, secretValue);
      secretValue = "";
      showSecret = false;
      replacing = false;
      await onsaved();
    } catch (err) {
      // What was typed stays, so saving again is one click.
      saveError = reasonOf(err);
    } finally {
      clearTimeout(shown);
      saving = false;
      savingShown = false;
    }
  }
</script>

<p class="step-text">In the Twitch developer console, open your app and add this OAuth Redirect URL:</p>
<CopyText value={redirectUrl} name="the redirect URL" />

{#if editing}
  <form class="app-form" novalidate onsubmit={save}>
    <div class="field">
      <label class="field-label" for="{id}-client-id">Client ID</label>
      <input
        bind:this={idInput}
        id="{id}-client-id"
        class="field-input"
        type="text"
        autocomplete="off"
        spellcheck="false"
        bind:value={idValue}
        aria-invalid={idError !== null}
        aria-describedby={idError ? `${id}-client-id-error` : undefined}
        oninput={() => {
          touched.id = true;
          idError = null;
        }}
        onblur={() => {
          if (touched.id) idError = check(idValue, "client ID");
        }}
      />
      {#if idError}
        <p id="{id}-client-id-error" class="field-error">{idError}</p>
      {/if}
    </div>

    <div class="field">
      <label class="field-label" for="{id}-client-secret">Client secret</label>
      <div class="secret-row">
        <input
          bind:this={secretInput}
          id="{id}-client-secret"
          class="field-input"
          type={showSecret ? "text" : "password"}
          autocomplete="off"
          spellcheck="false"
          bind:value={secretValue}
          aria-invalid={secretError !== null}
          aria-describedby="{secretError ? `${id}-client-secret-error ` : ''}{id}-client-secret-hint"
          oninput={() => {
            touched.secret = true;
            secretError = null;
          }}
          onblur={() => {
            if (touched.secret) secretError = check(secretValue, "client secret");
          }}
        />
        <button
          type="button"
          class="button"
          aria-controls="{id}-client-secret"
          aria-label={showSecret ? "Hide the client secret" : "Show the client secret"}
          onclick={() => (showSecret = !showSecret)}>{showSecret ? "Hide" : "Show"}</button
        >
      </div>
      {#if secretError}
        <p id="{id}-client-secret-error" class="field-error">{secretError}</p>
      {/if}
      <p id="{id}-client-secret-hint" class="field-hint">Kept in Windows Credential Manager, never in a file.</p>
    </div>

    <div class="alert-slot" role="alert">
      {#if saveError}
        <p class="notice failure">{saveError} What you typed is still here, so press Save and continue to save it again.</p>
      {/if}
    </div>

    <div class="step-actions">
      <button type="submit" class="button" aria-disabled={saving}>
        {savingShown ? "Saving…" : "Save and continue"}
      </button>
      {#if replacing}
        <button type="button" class="button" onclick={keepSaved}>Cancel</button>
      {/if}
    </div>
  </form>
{:else}
  <div class="saved">
    <p class="step-text">Saved for client ID <code>{clientId}</code>.</p>
    <button bind:this={replaceButton} type="button" class="button" onclick={replace}>Replace…</button>
  </div>
{/if}

<style>
  .app-form {
    display: grid;
    gap: var(--space-4);
  }

  .secret-row {
    display: flex;
    gap: var(--space-2);
  }

  .saved {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
  }
</style>
