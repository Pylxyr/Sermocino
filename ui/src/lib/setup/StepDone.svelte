<script lang="ts">
  // Step 5: start the bot or go to the status page. If a step was skipped,
  // it says what is left and links to it, and Start bot waits for it.
  let {
    missing,
    onstart,
    onstatus,
    ongoto,
  }: {
    /** The steps still to do, with the action that opens each. */
    missing: { step: number; label: string }[];
    onstart: () => void;
    onstatus: () => void;
    ongoto: (step: number) => void;
  } = $props();

  const id = $props.id();
  const blocked = $derived(missing.length > 0);
</script>

{#if blocked}
  <p id="{id}-hint" class="step-text">Finish setup to start the bot.</p>
  <ul class="missing">
    {#each missing as item (item.step)}
      <li><button type="button" class="button" onclick={() => ongoto(item.step)}>{item.label}</button></li>
    {/each}
  </ul>
{:else}
  <p class="step-text">The bot stays off until you start it, here or from the tray icon.</p>
{/if}

<div class="step-actions">
  <button
    type="button"
    class="button"
    aria-disabled={blocked}
    aria-describedby={blocked ? `${id}-hint` : undefined}
    onclick={() => {
      if (!blocked) onstart();
    }}>Start bot</button
  >
  <button type="button" class="button" onclick={onstatus}>Go to status</button>
</div>

<style>
  .missing {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }
</style>
