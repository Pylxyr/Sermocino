<script lang="ts">
  // A value to paste somewhere else, in a code box with a Copy button. If the
  // clipboard isn't available, the box stays selectable and says so.
  let {
    value,
    name,
  }: {
    value: string;
    /** What the value is, for the button's accessible name: "the redirect URL". */
    name: string;
  } = $props();

  let outcome = $state<"copied" | "failed" | null>(null);

  async function copy() {
    try {
      await navigator.clipboard.writeText(value);
      outcome = "copied";
    } catch {
      outcome = "failed";
    }
  }
</script>

<div class="copy-text">
  <code class="copy-value">{value}</code>
  <button type="button" class="button" aria-label="Copy {name}" onclick={copy}>Copy</button>
  <span class="copy-note" role="status">
    {#if outcome === "copied"}
      Copied
    {:else if outcome === "failed"}
      The clipboard isn't available. Select the text to copy it.
    {/if}
  </span>
</div>

<style>
  .copy-text {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
  }

  .copy-value {
    padding: var(--space-2) var(--space-3);
    overflow-wrap: anywhere;
    user-select: all;
  }

  .copy-note {
    color: var(--mute);
    font-size: var(--text-secondary);
  }
</style>
