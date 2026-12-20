<script lang="ts">
  // A value to paste somewhere else, with a Copy button. The value shows in a
  // code box, or, for a long one like a link, only if the clipboard isn't
  // available, so it can still be selected.
  let {
    value,
    name,
    label,
    showValue = true,
  }: {
    value: string;
    /** What the value is, for the button's accessible name: "the redirect URL". */
    name: string;
    /** The button's text when it names the value itself; then it is also its name. */
    label?: string;
    showValue?: boolean;
  } = $props();

  let outcome = $state<"copied" | "failed" | null>(null);
  let button = $state<HTMLButtonElement>();

  /** Puts focus on the Copy button. */
  export function focus() {
    button?.focus();
  }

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
  {#if showValue || outcome === "failed"}
    <code class="copy-value">{value}</code>
  {/if}
  <button
    bind:this={button}
    type="button"
    class="button"
    aria-label={label ? undefined : `Copy ${name}`}
    onclick={copy}>{label ?? "Copy"}</button
  >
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
