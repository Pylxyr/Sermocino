<script lang="ts">
  // The bot card: where the bot is, and Start bot / Stop bot. The state comes
  // from the page, which follows the `bot-state` event, so a start or stop
  // from the tray shows here too. Every change of state is announced politely.
  import { tick } from "svelte";
  import { isRunning, reasonOf, startBot, stopBot, type Account, type BotState } from "./api";

  let {
    botState,
    loadError,
    setupComplete,
    onretry,
    onsetup,
    onsigninagain,
  }: {
    /** `null` until the first answer from `get_bot_state`. */
    botState: BotState | null;
    /** Why the bot's state didn't load, while it hasn't. */
    loadError: string | null;
    /** Asks for the bot's state again. */
    onretry: () => Promise<void>;
    /** `null` while the setup isn't known; Start bot is then left to Sermocino to refuse. */
    setupComplete: boolean | null;
    /** Opens setup at the first step left to do. */
    onsetup: () => void;
    /** Opens setup at the sign-in step of `account`. */
    onsigninagain: (account: Account) => void;
  } = $props();

  const id = $props.id();

  const running = $derived(isRunning(botState));
  const blocked = $derived(!running && setupComplete === false);
  /** The account to sign in again, when that is the way out of a failure. */
  const signInAgain = $derived(botState?.kind === "failed" ? botState.signInAgain : null);

  let pending = $state<"start" | "stop" | null>(null);
  /** A start or stop that Sermocino didn't take, and why. */
  let actionError = $state<{ action: "start" | "stop"; reason: string } | null>(null);
  let retrying = $state(false);
  let mainButton = $state<HTMLButtonElement>();

  /** Puts focus on Start bot / Stop bot. */
  export async function focus() {
    await tick();
    mainButton?.focus();
  }

  // The countdown to the next try while reconnecting.
  let now = $state(Date.now());
  let retryAt = $state(0);
  $effect(() => {
    if (botState?.kind !== "reconnecting") return;
    retryAt = Date.now() + botState.retryInSecs * 1000;
    now = Date.now();
    const timer = setInterval(() => (now = Date.now()), 250);
    return () => clearInterval(timer);
  });
  const retryIn = $derived(Math.max(0, Math.ceil((retryAt - now) / 1000)));

  /** What the card says, without the countdown ticking: also what is announced. */
  function lineOf(current: BotState | null): string {
    switch (current?.kind) {
      case undefined:
        return "";
      case "stopped":
        return "Off. Start it when you go live.";
      case "starting":
        return "Connecting to Twitch…";
      case "connected":
        return `Connected to ${current.channel}'s chat as ${current.bot}.`;
      case "reconnecting":
        return `Connection lost. Trying again in ${current.retryInSecs} s (attempt ${current.attempt}).`;
      case "failed":
        return reasonOf(current.reason);
    }
  }

  const announcement = $derived(lineOf(botState));
  const line = $derived(
    botState?.kind === "reconnecting"
      ? retryIn > 0
        ? `Connection lost. Trying again in ${retryIn} s (attempt ${botState.attempt}).`
        : `Connection lost. Trying again now (attempt ${botState.attempt}).`
      : announcement,
  );

  /** Starts the bot, as Start bot does; a failure shows on the card. */
  export async function start() {
    if (running || blocked) return;
    await run("start");
  }

  async function run(action: "start" | "stop") {
    if (pending) return;
    actionError = null;
    pending = action;
    try {
      await (action === "stop" ? stopBot() : startBot());
    } catch (err) {
      actionError = { action, reason: reasonOf(err) };
    }
    pending = null;
  }

  async function toggle() {
    if (botState === null || blocked) return;
    await run(running ? "stop" : "start");
  }

  async function retryLoad() {
    if (retrying) return;
    retrying = true;
    await onretry();
    retrying = false;
    // The Try again button is gone once the state is in; focus goes to the bot's button.
    if (botState !== null) await focus();
  }
</script>

<section class="card bot-card" aria-labelledby="{id}-title" aria-busy={botState === null && !loadError}>
  <h2 id="{id}-title" class="card-title">Bot</h2>

  <!-- Read out through the status below, which doesn't tick with the countdown. -->
  <p class={["bot-line", { failure: botState?.kind === "failed" }]} aria-hidden="true">{line}</p>
  <p class="visually-hidden" role="status">{announcement}</p>

  <div class="alert-slot" role="alert">
    {#if actionError}
      <p class="notice failure">
        {actionError.action === "start" ? "The bot didn't start." : "The bot didn't stop."}
        {actionError.reason}
        Press {actionError.action === "start" ? "Start bot" : "Stop bot"} to try again.
      </p>
    {:else if botState === null && loadError}
      <div class="notice failure">
        <p>Sermocino couldn't tell where the bot is. {loadError} Try again, and if it keeps happening, quit Sermocino from the tray icon and open it again.</p>
        <button type="button" class="button" aria-disabled={retrying} onclick={retryLoad}>Try again</button>
      </div>
    {/if}
  </div>

  {#if botState !== null}
    <div class="bot-actions">
      <button
        bind:this={mainButton}
        type="button"
        class="button"
        aria-disabled={blocked || pending !== null}
        aria-describedby={blocked ? `${id}-blocked` : undefined}
        onclick={toggle}
      >
        {#if pending === "stop"}
          Stopping…
        {:else if running}
          Stop bot
        {:else}
          Start bot
        {/if}
      </button>
      {#if signInAgain}
        <button type="button" class="button" onclick={() => signInAgain && onsigninagain(signInAgain)}>
          Sign in again
        </button>
      {/if}
    </div>
    {#if blocked}
      <p class="bot-blocked">
        <span id="{id}-blocked">Finish setup to start the bot.</span>
        <button type="button" class="button" onclick={onsetup}>Finish setup</button>
      </p>
    {/if}
  {/if}
</section>

<style>
  .bot-card {
    display: grid;
    gap: var(--space-4);
  }

  .bot-line {
    max-width: var(--prose-max);
    min-height: calc(var(--leading-body) * 1em);
  }

  .bot-line.failure {
    color: var(--error-ink);
  }

  .bot-actions,
  .bot-blocked {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
  }

  .bot-blocked {
    color: var(--mute);
    font-size: var(--text-secondary);
  }
</style>
