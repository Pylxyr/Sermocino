<script lang="ts">
  // The status window: the profile and the database at a glance.
  import { onMount } from "svelte";
  import { getStatus, reasonOf, type Status } from "#lib/api.ts";
  import CopyDetails from "#lib/CopyDetails.svelte";
  import StatusCard from "#lib/StatusCard.svelte";

  let status = $state<Status | null>(null);
  let loadError = $state<string | null>(null);

  let destroyed = false;

  async function load() {
    try {
      const next = await getStatus();
      if (destroyed) return;
      status = next;
      loadError = null;
    } catch (err) {
      if (destroyed) return;
      loadError = reasonOf(err);
    }
  }

  onMount(() => {
    void load();
    return () => {
      destroyed = true;
    };
  });
</script>

{#if status?.profile === "test"}
  <div class="test-edge" aria-hidden="true"></div>
{/if}

<main class="page">
  <header class="masthead">
    <div>
      <h1>Sermocino</h1>
      <p class="lede">Closing this window keeps Sermocino running in the tray. Quit it from the tray icon.</p>
    </div>
    <span class={["badge", { test: status?.profile === "test", pending: !status }]}>
      <span class="visually-hidden">Profile:</span>
      {status?.profile === "test" ? "Test" : "Real"}
    </span>
  </header>

  <!-- Exists before any error, so its arrival is announced. -->
  <div class="alert-slot" role="alert">{#if loadError}
    <section class="card" aria-labelledby="load-error-title">
      <div class="notice failure message">
        <h2 id="load-error-title" class="notice-title card-title">The status didn't load</h2>
        <p>The window couldn't reach Sermocino. Reload it to ask again.</p>
        <span class="actions">
          <button type="button" class="button" onclick={() => location.reload()}>Reload</button>
          <CopyDetails details={`The status window could not load its status.\nReason: ${loadError}`} />
        </span>
      </div>
    </section>
  {/if}</div>

  {#if !loadError}
    <StatusCard {status} onreload={load} />
  {/if}
</main>

<style>
  .test-edge {
    position: fixed;
    inset: 0 0 auto;
    height: 4px;
    background: var(--test-profile);
  }

  .page {
    /* A column, not a block, so the masthead's margin adds to the gap below it. */
    display: flex;
    flex-direction: column;
    max-width: var(--page-max);
    margin-inline: auto;
    padding: var(--space-8);
  }

  /* Margins rather than a grid gap, so the empty alert slot takes no room. */
  .page > :global(*) + :global(*) {
    margin-block-start: var(--space-6);
  }

  .page > .alert-slot:empty {
    margin-block-start: 0;
  }

  .masthead {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-4);
    margin-block-end: var(--space-2);
  }

  h1 {
    font-size: var(--text-h1);
  }

  .lede {
    margin-block-start: var(--space-2);
    max-width: var(--prose-max);
    color: var(--mute);
  }

  .badge {
    flex: none;
    padding: var(--space-1) var(--space-3);
    border: 1px solid var(--line-strong);
    border-radius: 999px;
    background: var(--surface-2);
    font-size: var(--text-secondary);
    font-weight: var(--weight-medium);
    line-height: var(--leading-tight);
  }

  .badge.test {
    border-color: var(--test-profile);
    background: color-mix(in srgb, var(--test-profile) 14%, transparent);
    color: var(--test-profile);
  }

  /* Holds the badge's place until the profile is known. */
  .badge.pending {
    visibility: hidden;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
  }

  @media (max-width: 767.98px) {
    .page {
      padding: var(--space-8) var(--space-4);
    }
  }
</style>
