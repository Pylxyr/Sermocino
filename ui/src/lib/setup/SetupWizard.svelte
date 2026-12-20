<script lang="ts" module>
  import type { Setup } from "../api";

  /** The step setup should open at: the first one left to do. */
  export function firstStep(setup: Setup): number {
    if (setup.complete) return 5;
    if (!setup.clientId && !setup.bot && !setup.broadcaster) return 1;
    if (!setup.clientId) return 2;
    if (!setup.bot) return 3;
    return 4;
  }
</script>

<script lang="ts">
  // Twitch setup in five steps: welcome, the Twitch app, the bot sign-in, the
  // channel sign-in, and done. Every step can be skipped with Next or reached
  // from the step list; focus moves to the step's heading on every change.
  import { tick } from "svelte";
  import type { Profile } from "../api";
  import StepApp from "./StepApp.svelte";
  import StepDone from "./StepDone.svelte";
  import StepSignIn from "./StepSignIn.svelte";
  import StepWelcome from "./StepWelcome.svelte";

  let {
    setup,
    profile,
    botRunning,
    step = $bindable(),
    onchanged,
    onstartbot,
    onclose,
  }: {
    setup: Setup;
    profile: Profile;
    botRunning: boolean;
    /** The step shown, 1 to 5. */
    step: number;
    /** Reloads the setup. */
    onchanged: () => Promise<void>;
    /** Start bot on the last step: starts it and closes setup. */
    onstartbot: () => void;
    /** Set up later or Go to status. */
    onclose: (via: "later" | "status") => void;
  } = $props();

  const id = $props.id();

  const steps = $derived([
    { name: "Welcome", title: "Welcome to Sermocino", done: false },
    { name: "Twitch app", title: "Your Twitch app", done: setup.clientId !== null },
    { name: "Bot", title: "Sign in the bot", done: setup.bot !== null },
    { name: "Channel", title: "Sign in your channel", done: setup.broadcaster !== null },
    { name: "All set", title: setup.complete ? "All set" : "A few steps left", done: setup.complete },
  ]);

  const missing = $derived(
    [
      { step: 2, label: "Save the Twitch app", done: setup.clientId !== null },
      { step: 3, label: "Sign in the bot", done: setup.bot !== null },
      { step: 4, label: "Sign in your channel", done: setup.broadcaster !== null },
    ].filter((item) => !item.done),
  );

  let heading = $state<HTMLHeadingElement>();
  let nextButton = $state<HTMLButtonElement>();

  /** Puts focus on the step's heading, as when the step changes. */
  export async function focusHeading() {
    await tick();
    heading?.focus();
  }

  async function goTo(next: number) {
    step = Math.min(5, Math.max(1, next));
    await focusHeading();
  }

  async function signedIn() {
    await tick();
    nextButton?.focus();
  }
</script>

<section class="card setup-wizard" aria-labelledby="{id}-title">
  <header class="wizard-header">
    <div>
      <h2 id="{id}-title" class="card-title">Setup</h2>
      {#if profile === "test"}
        <p class="wizard-profile">Setting up the Test profile</p>
      {/if}
    </div>
    <button type="button" class="button" onclick={() => onclose("later")}>Set up later</button>
  </header>

  <nav class="wizard-progress" aria-label="Setup steps">
    <ol>
      {#each steps as item, index (item.name)}
        <li>
          <button
            type="button"
            class={["progress-step", { current: step === index + 1, done: item.done }]}
            aria-current={step === index + 1 ? "step" : undefined}
            onclick={() => goTo(index + 1)}
          >
            {index + 1}. {item.name}{item.done ? " (done)" : ""}
          </button>
        </li>
      {/each}
    </ol>
  </nav>

  <div class="wizard-step">
    <p class="wizard-count">Step {step} of 5</p>
    <h3 bind:this={heading} class="wizard-step-title" tabindex="-1">{steps[step - 1].title}</h3>

    {#if step === 1}
      <StepWelcome onstart={() => goTo(2)} />
    {:else if step === 2}
      <StepApp clientId={setup.clientId} redirectUrl={setup.redirectUrl} onsaved={async () => {
        await onchanged();
        await goTo(3);
      }} />
    {:else if step === 3}
      <StepSignIn account="bot" signedIn={setup.bot} {botRunning} {onchanged} onsignedin={signedIn} />
    {:else if step === 4}
      <StepSignIn account="broadcaster" signedIn={setup.broadcaster} {botRunning} {onchanged} onsignedin={signedIn} />
    {:else}
      <StepDone {missing} onstart={onstartbot} onstatus={() => onclose("status")} ongoto={goTo} />
    {/if}
  </div>

  <div class="wizard-nav">
    {#if step > 1}
      <button type="button" class="button" onclick={() => goTo(step - 1)}>Back</button>
    {/if}
    {#if step < 5}
      <button bind:this={nextButton} type="button" class="button wizard-next" onclick={() => goTo(step + 1)}>Next</button>
    {/if}
  </div>
</section>

<style>
  .setup-wizard {
    display: grid;
    gap: var(--space-6);
  }

  .wizard-header {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-3);
  }

  .wizard-profile,
  .wizard-count {
    color: var(--mute);
    font-size: var(--text-secondary);
  }

  .wizard-progress ol {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .progress-step {
    min-height: 44px;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--mute);
    font: inherit;
    font-size: var(--text-secondary);
    cursor: pointer;
  }

  .progress-step.done {
    color: var(--ink);
  }

  .progress-step.current {
    border-color: var(--line-strong);
    background: var(--surface-2);
    color: var(--ink);
    font-weight: var(--weight-medium);
  }

  .wizard-step {
    display: grid;
    gap: var(--space-4);
  }

  .wizard-step-title {
    margin: 0;
    font-size: var(--text-title);
  }

  .wizard-step :global(.step-text) {
    max-width: var(--prose-max);
  }

  .wizard-step :global(.step-actions) {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-3);
  }

  .wizard-nav {
    display: flex;
    justify-content: space-between;
    gap: var(--space-3);
  }

  /* Next stays on the right when there is no Back. */
  .wizard-next {
    margin-inline-start: auto;
  }
</style>
