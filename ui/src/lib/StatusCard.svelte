<script lang="ts">
  // The database card: its figures, or why there are none, and the data folder.
  import { openDataFolder, reasonOf, type Status } from "./api";
  import CopyDetails from "./CopyDetails.svelte";

  let {
    status,
  }: {
    /** `null` until the first answer from `get_status`. */
    status: Status | null;
  } = $props();

  const numbers = new Intl.NumberFormat();

  const stats = $derived(status?.stats ?? null);
  const openError = $derived(status && !stats ? reasonOf(status.error ?? "the reason wasn't recorded") : null);
  const isEmpty = $derived(stats?.viewers === 0);

  const figures = $derived([
    { label: "Viewers", value: stats?.viewers },
    { label: "Total points", value: stats?.totalPoints },
    { label: "Timers", value: stats?.timers },
    { label: "Schema version", value: stats?.schemaVersion },
  ]);

  const errorDetails = $derived(
    status && openError
      ? [
          `Sermocino could not open its database (${status.profile} profile).`,
          `Reason: ${openError}`,
          `Database: ${status.dbPath}`,
          `Log folder: ${status.logsDir}`,
        ].join("\n")
      : "",
  );

  let folderError = $state<string | null>(null);

  async function openFolder() {
    folderError = null;
    try {
      await openDataFolder();
    } catch (err) {
      folderError = `${reasonOf(err)} You can paste the path above into Explorer instead.`;
    }
  }
</script>

<section class="card" aria-labelledby="database-title" aria-busy={!status}>
  <h2 id="database-title" class="card-title">Database</h2>

  <p class="visually-hidden" role="status">
    {#if !status}Loading{/if}
  </p>

  <!-- Exists before any error, so its arrival is announced. -->
  <div class="alert-slot" role="alert">{#if openError}
    <div class="notice failure message">
      <p class="notice-title">The database didn't open</p>
      <p class="prose">{openError}</p>
      <p class="prose secondary">The log in <code>{status?.logsDir}</code> has the details.</p>
      <CopyDetails details={errorDetails} />
    </div>
  {/if}</div>

  {#if !openError}
    {#if isEmpty}
      <p class="empty prose message">
        No viewers yet. They'll show up here once the bot has run on stream.
      </p>
    {/if}
    <dl class="figures">
      {#each figures as figure (figure.label)}
        <div class="figure">
          <dt>{figure.label}</dt>
          <dd>
            {#if figure.value === undefined}
              <span class="skeleton" aria-hidden="true"></span>
            {:else}
              {numbers.format(figure.value)}
            {/if}
          </dd>
        </div>
      {/each}
    </dl>
  {/if}

  <div class="folder">
    <div class="folder-text">
      <span class="folder-label">Data folder</span>
      <span class="path">
        {#if status}{status.dataDir}{:else}<span class="skeleton line" aria-hidden="true"></span>{/if}
      </span>
      <p class="folder-error" role="status">{#if folderError}{folderError}{/if}</p>
    </div>
    <button type="button" class="button" onclick={openFolder}>Open folder</button>
  </div>
</section>

<style>
  .card {
    position: relative;
  }

  /* Margins rather than a grid gap, so the empty alert slot takes no room. */
  .card > * + * {
    margin-block-start: var(--space-4);
  }

  .card > .alert-slot:empty {
    margin-block-start: 0;
  }

  .prose {
    max-width: var(--prose-max);
  }

  .secondary {
    font-size: var(--text-secondary);
    color: var(--mute);
  }

  .empty {
    color: var(--ink);
  }

  .figures {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    margin-inline: 0;
    margin-block-end: 0;
    border-block: 1px solid var(--line);
  }

  .figure {
    padding: var(--space-4) var(--space-6);
    border-inline-start: 1px solid var(--line);
  }

  .figure:first-child {
    padding-inline-start: 0;
    border-inline-start: 0;
  }

  dt {
    color: var(--mute);
    font-size: var(--text-secondary);
  }

  dd {
    margin: var(--space-1) 0 0;
    min-height: calc(var(--text-figure) * var(--leading-tight));
    font-size: var(--text-figure);
    font-weight: var(--weight-semibold);
    line-height: var(--leading-tight);
    font-variant-numeric: tabular-nums;
  }

  /* Shown only if the answer takes longer than 100 ms. */
  .skeleton {
    display: inline-block;
    width: 4ch;
    height: 1em;
    border-radius: 4px;
    background: var(--surface-2);
    vertical-align: middle;
    opacity: 0;
    animation:
      appear 0s linear 100ms forwards,
      pulse 1.6s ease-in-out 100ms infinite;
  }

  .skeleton.line {
    width: 24ch;
  }

  @keyframes appear {
    to {
      opacity: 1;
    }
  }

  @keyframes pulse {
    50% {
      opacity: 0.5;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .skeleton {
      animation: appear 0s linear 100ms forwards;
    }
  }

  .folder {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-4);
  }

  .folder-text {
    min-width: 0;
  }

  .folder-label {
    display: block;
    color: var(--mute);
    font-size: var(--text-secondary);
  }

  .path {
    display: block;
    margin-block-start: var(--space-1);
    overflow-wrap: anywhere;
  }

  .folder-error {
    color: var(--error-ink);
    font-size: var(--text-secondary);
  }

  .folder-error:not(:empty) {
    margin-block-start: var(--space-1);
  }

  @media (max-width: 767.98px) {
    .figures {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }

    .figure:nth-child(odd) {
      padding-inline-start: 0;
      border-inline-start: 0;
    }

    .figure:nth-child(n + 3) {
      border-block-start: 1px solid var(--line);
    }

    .folder {
      flex-direction: column;
      align-items: flex-start;
    }
  }
</style>
