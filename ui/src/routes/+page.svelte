<script lang="ts">
  // The status window: the profile and the database at a glance.
  import { onMount, tick } from "svelte";
  import { getStatus, reasonOf, switchProfile, type Profile, type Status } from "#lib/api.ts";
  import CopyDetails from "#lib/CopyDetails.svelte";
  import ProfileSwitch from "#lib/ProfileSwitch.svelte";
  import StatusCard from "#lib/StatusCard.svelte";

  let status = $state<Status | null>(null);
  let loadError = $state<string | null>(null);

  const profileNames: Record<Profile, string> = { real: "Real", test: "Test" };

  /** The profile being switched to, while the switch runs. */
  let switching = $state<Profile | null>(null);
  /** A switch that failed: where to, and why. */
  let switchError = $state<{ to: Profile; reason: string } | null>(null);
  /** Announced politely once a switch is done. */
  let switched = $state("");
  let profileSwitch: ProfileSwitch;

  const switchDetails = $derived(
    switchError && status
      ? [
          `Sermocino could not switch to the ${switchError.to} profile.`,
          `Reason: ${switchError.reason}`,
          `Still using: the ${status.profile} profile`,
          `Data folder: ${status.dataDir}`,
          `Log folder: ${status.logsDir}`,
        ].join("\n")
      : "",
  );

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

  async function switchTo(to: Profile) {
    if (switching || !status || to === status.profile) return;
    // The notice's Try again button goes away on success; focus then moves to the switch.
    let refocus = Boolean(document.activeElement?.closest(".switch-error"));
    switching = to;
    switched = "";
    try {
      const next = await switchProfile(to);
      if (destroyed) return;
      status = next;
      switchError = null;
      switched = `Switched to the ${profileNames[to]} profile.`;
    } catch (err) {
      if (destroyed) return;
      switchError = { to, reason: reasonOf(err) };
      // Shows what is actually in use now.
      await load();
      // The option chosen is unchecked again, so focus goes back to the checked one.
      refocus = Boolean(document.activeElement?.closest("[role=radiogroup]"));
    }
    switching = null;
    if (refocus) {
      await tick();
      profileSwitch.focus();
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
    <ProfileSwitch
      bind:this={profileSwitch}
      profile={switching ?? status?.profile ?? null}
      busy={switching !== null}
      onswitch={switchTo}
    />
  </header>

  <p class="visually-hidden" role="status">{switched}</p>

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
  {:else if switchError}
    <section class="card switch-error" aria-labelledby="switch-error-title">
      <div class="notice failure message">
        <h2 id="switch-error-title" class="notice-title card-title">The profile didn't change</h2>
        <p class="prose">{switchError.reason}</p>
        {#if status}
          <p class="prose secondary">
            Sermocino is still using the {profileNames[status.profile]} profile. If this keeps happening, the log in
            <code>{status.logsDir}</code> has the details.
          </p>
        {/if}
        <span class="actions">
          <button type="button" class="button" onclick={() => switchError && switchTo(switchError.to)}>
            {switching ? "Switching…" : "Try again"}
          </button>
          <CopyDetails details={switchDetails} />
        </span>
      </div>
    </section>
  {/if}</div>

  {#if !loadError}
    <!-- A fresh card per profile, so nothing from the other profile's database lingers. -->
    {#key status?.profile}
      <StatusCard status={switching ? null : status} onreload={load} />
    {/key}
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

  .prose {
    max-width: var(--prose-max);
  }

  .secondary {
    font-size: var(--text-secondary);
    color: var(--mute);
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

    /* The switch goes under the title rather than squeezing the lede. */
    .masthead {
      flex-direction: column;
    }
  }
</style>
