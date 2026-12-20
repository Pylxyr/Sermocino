<script lang="ts">
  // "Copy error details": puts the full message and paths on the clipboard
  // for support, so the screen itself only shows the plain reason.
  let { details }: { details: string } = $props();

  // Which details the last copy was for, so a new error starts unmarked.
  let last = $state<{ details: string; copied: boolean } | null>(null);
  const outcome = $derived(last?.details === details ? last : null);

  async function copy() {
    const text = details;
    try {
      await navigator.clipboard.writeText(text);
      last = { details: text, copied: true };
    } catch {
      last = { details: text, copied: false };
    }
  }
</script>

<span class="copy">
  <button type="button" class="button" onclick={copy}>Copy error details</button>
  <span class="note" role="status">
    {#if outcome?.copied}
      Copied
    {:else if outcome}
      The clipboard isn't available. Select the details below to copy them.
    {/if}
  </span>
</span>
{#if outcome && !outcome.copied}
  <pre class="details">{details}</pre>
{/if}

<style>
  .copy {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
  }

  .details {
    flex-basis: 100%;
    max-width: 100%;
    margin: 0;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    background: var(--surface-0);
    font-family: var(--font-code);
    font-size: var(--text-meta);
    line-height: 1.4;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }

  .note {
    color: var(--mute);
    font-size: var(--text-secondary);
  }
</style>
