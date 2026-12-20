<script lang="ts">
  // The Real / Test switch in the masthead: a two-option radio group. Choosing
  // an option switches at once (switching back is just as easy), and arrow
  // keys move between the options as in any radio group.
  import type { Profile } from "./api";

  let {
    profile,
    busy,
    onswitch,
  }: {
    /** The checked option; `null` until the profile is known. */
    profile: Profile | null;
    /** While a switch runs: the group is `aria-busy` and ignores input. */
    busy: boolean;
    onswitch: (profile: Profile) => void;
  } = $props();

  const options: { value: Profile; label: string }[] = [
    { value: "real", label: "Real" },
    { value: "test", label: "Test" },
  ];

  const radios: Record<string, HTMLButtonElement> = {};

  /** Puts focus on the checked option, for when the control focused last is gone. */
  export function focus() {
    if (profile) radios[profile]?.focus();
  }

  function choose(value: Profile) {
    if (busy || value === profile) return;
    onswitch(value);
  }

  function onkeydown(event: KeyboardEvent, index: number) {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
    if (step === undefined) return;
    event.preventDefault();
    if (busy) return;
    const next = options[(index + step + options.length) % options.length];
    radios[next.value].focus();
    choose(next.value);
  }
</script>

<div class={["switch", { pending: !profile }]}>
  <span id="profile-label" class="label">Profile</span>
  <div class="options" role="radiogroup" aria-labelledby="profile-label" aria-busy={busy}>
    {#each options as option, index (option.value)}
      <button
        type="button"
        role="radio"
        class={["option", option.value, { checked: option.value === profile }]}
        aria-checked={option.value === profile}
        tabindex={option.value === profile ? 0 : -1}
        bind:this={radios[option.value]}
        onclick={() => choose(option.value)}
        onkeydown={(event) => onkeydown(event, index)}
      >
        {option.label}
      </button>
    {/each}
  </div>
</div>

<style>
  .switch {
    display: flex;
    flex: none;
    align-items: center;
    gap: var(--space-3);
  }

  /* Holds the switch's place until the profile is known. */
  .switch.pending {
    visibility: hidden;
  }

  .label {
    color: var(--mute);
    font-size: var(--text-secondary);
  }

  .options {
    display: inline-flex;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    background: var(--surface-1);
  }

  .options[aria-busy="true"] .option {
    cursor: progress;
  }

  .option {
    min-width: 64px;
    min-height: 44px;
    padding: var(--space-2) var(--space-4);
    border: 1px solid transparent;
    border-radius: calc(var(--radius-control) - 1px);
    background: transparent;
    color: var(--mute);
    font: inherit;
    font-size: var(--text-secondary);
    font-weight: var(--weight-medium);
    line-height: var(--leading-tight);
    cursor: pointer;
  }

  .option:hover {
    background: var(--surface-2-hover);
    color: var(--ink);
  }

  .option.checked {
    border-color: var(--line-strong);
    background: var(--surface-2);
    color: var(--ink);
    cursor: default;
  }

  /* The Test colour, as on the edge across the top of the window. */
  .option.test.checked {
    border-color: var(--test-profile);
    background: color-mix(in srgb, var(--test-profile) 14%, transparent);
    color: var(--test-profile);
  }
</style>
