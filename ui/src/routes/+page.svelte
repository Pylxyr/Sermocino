<script lang="ts">
  // The status window: the profile, the bot and the database at a glance, and
  // the Twitch setup, which opens by itself while it is incomplete.
  import { onMount, tick } from "svelte";
  import {
    getBotState,
    getSetup,
    getStatus,
    isRunning,
    onBotState,
    reasonOf,
    startBot,
    switchProfile,
    type Account,
    type BotState,
    type Profile,
    type Setup,
    type Status,
  } from "#lib/api.ts";
  import BotCard from "#lib/BotCard.svelte";
  import CopyDetails from "#lib/CopyDetails.svelte";
  import ProfileSwitch from "#lib/ProfileSwitch.svelte";
  import SetupWizard, { firstStep } from "#lib/setup/SetupWizard.svelte";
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

  /** The current profile's Twitch setup; `null` until it loads, or when it didn't. */
  let setup = $state<Setup | null>(null);
  let setupError = $state<string | null>(null);
  /** Counts profile switches, so a setup asked for before one is ignored. */
  let setupGeneration = 0;
  let botState = $state<BotState | null>(null);
  /** Why the bot's state didn't load, while it hasn't. */
  let botStateError = $state<string | null>(null);
  const botRunning = $derived(isRunning(botState));

  let wizardOpen = $state(false);
  /** Setup shows only with its data; the cards show otherwise. */
  const showWizard = $derived(wizardOpen && setup !== null && status !== null && !loadError);
  let wizardStep = $state(1);
  let wizard = $state<SetupWizard>();
  let botCard = $state<BotCard>();
  let setupButton = $state<HTMLButtonElement>();
  let setupRetryButton = $state<HTMLButtonElement>();

  let destroyed = false;
  /** Asks for the bot's state again, after it didn't load. */
  let retryBotState = $state<() => Promise<void>>(async () => {});

  /** Asks for the current profile's setup. A failure clears it: it is never kept from before. */
  async function fetchSetup(): Promise<{ setup: Setup | null; error: string | null }> {
    try {
      return { setup: await getSetup(), error: null };
    } catch (err) {
      return { setup: null, error: reasonOf(err) };
    }
  }

  async function loadSetup() {
    const generation = setupGeneration;
    const next = await fetchSetup();
    if (destroyed || generation !== setupGeneration) return;
    setup = next.setup;
    setupError = next.error;
    // Setup can't show without its data; focus goes to the notice's Try again.
    if (!setup && wizardOpen) {
      wizardOpen = false;
      await tick();
      setupRetryButton?.focus();
    }
  }

  /**
   * Opens setup by itself when the setup that just loaded is incomplete, at
   * the first step left. Says whether it opened.
   */
  function openIfIncomplete(): boolean {
    if (!setup) return false;
    if (!setup.complete) {
      wizardStep = firstStep(setup);
      const opened = !wizardOpen;
      wizardOpen = true;
      return opened;
    }
    if (wizardOpen) wizardStep = firstStep(setup);
    return false;
  }

  /**
   * At start: loads the status and the setup, then opens setup with focus on
   * its step when it is incomplete.
   */
  async function loadAtStart() {
    await Promise.all([load(), loadSetup()]);
    if (destroyed || !openIfIncomplete()) return;
    await tick();
    await wizard?.focusHeading();
  }

  /** The setup notice's Try again: focus goes to setup if it opens, else to Setup. */
  async function retrySetup() {
    await loadSetup();
    const opened = openIfIncomplete();
    await tick();
    if (opened) await wizard?.focusHeading();
    else if (setup) setupButton?.focus();
  }

  /** Opens setup at `step` (or the first one left) and puts focus on it. */
  async function openSetup(step?: number) {
    if (!setup) await loadSetup();
    // Without its data, the notice with Try again shows instead.
    if (!setup) return;
    wizardStep = step ?? firstStep(setup);
    wizardOpen = true;
    await tick();
    await wizard?.focusHeading();
  }

  async function closeSetup(via: "later" | "status" | "started") {
    wizardOpen = false;
    await tick();
    if (via === "later") setupButton?.focus();
    else await botCard?.focus();
  }

  function signInAgain(account: Account) {
    void openSetup(account === "bot" ? 3 : 4);
  }

  /** Start bot on the last step: setup closes and the bot card starts it, showing any failure. */
  async function startFromSetup() {
    await closeSetup("started");
    await botCard?.start();
  }

  async function loadBotState(heard: () => boolean) {
    try {
      const current = await getBotState();
      if (destroyed || heard()) return;
      botState = current;
      botStateError = null;
    } catch (err) {
      if (destroyed || heard()) return;
      botStateError = reasonOf(err);
    }
  }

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
      // Each profile has its own sign-ins: the new profile's setup arrives
      // together with its status, so nothing from the old one shows meanwhile.
      setupGeneration++;
      const nextSetup = await fetchSetup();
      if (destroyed) return;
      status = next;
      setup = nextSetup.setup;
      setupError = nextSetup.error;
      if (!setup) wizardOpen = false;
      switchError = null;
      const opened = openIfIncomplete();
      switched = opened
        ? `Switched to the ${profileNames[to]} profile. Its Twitch setup isn't finished, so Setup is open.`
        : `Switched to the ${profileNames[to]} profile.`;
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
    void loadAtStart();
    // Listens before asking, so no change in between is missed; a change
    // that arrives first wins over the answer.
    let heard = false;
    const unlisten = onBotState((next) => {
      heard = true;
      botState = next;
      botStateError = null;
    });
    retryBotState = () => loadBotState(() => heard);
    unlisten.then(retryBotState, (err) => {
      if (!destroyed) botStateError = reasonOf(err);
    });
    return () => {
      destroyed = true;
      unlisten.then((stop) => stop()).catch(() => {});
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
    <div class="masthead-actions">
      <ProfileSwitch
        bind:this={profileSwitch}
        profile={switching ?? status?.profile ?? null}
        busy={switching !== null}
        {botRunning}
        onswitch={switchTo}
      />
      {#if !showWizard}
        <button bind:this={setupButton} type="button" class="button" onclick={() => openSetup()}>Setup</button>
      {/if}
    </div>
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
  {:else if setupError}
    <section class="card setup-error" aria-labelledby="setup-error-title">
      <div class="notice failure message">
        <h2 id="setup-error-title" class="notice-title card-title">The Twitch setup didn't load</h2>
        <p class="prose">{setupError}</p>
        <span class="actions">
          <button bind:this={setupRetryButton} type="button" class="button" onclick={retrySetup}>Try again</button>
          <CopyDetails details={`The status window could not load the Twitch setup.\nReason: ${setupError}`} />
        </span>
      </div>
    </section>
  {/if}</div>

  {#if showWizard && setup && status}
    <!-- A fresh wizard per profile, so a sign-in waiting for the other profile ends. -->
    {#key status.profile}
      <SetupWizard
        bind:this={wizard}
        bind:step={wizardStep}
        {setup}
        profile={status.profile}
        {botRunning}
        onchanged={loadSetup}
        onstartbot={startFromSetup}
        onclose={closeSetup}
      />
    {/key}
  {:else if !loadError}
    <BotCard
      bind:this={botCard}
      {botState}
      loadError={botStateError}
      onretry={() => retryBotState()}
      setupComplete={setup?.complete ?? null}
      onsetup={() => openSetup()}
      onsigninagain={signInAgain}
    />
  {/if}

  {#if !loadError && !showWizard}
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

  .masthead-actions {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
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
