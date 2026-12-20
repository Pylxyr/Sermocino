<script lang="ts">
  // A modal question before an action with consequences: the native <dialog>
  // with showModal(), so the page behind is inert and Tab stays inside.
  // Focus starts on the safe button, Esc cancels, and focus goes back to
  // whatever opened it. The parent owns `open`: the dialog only asks it to
  // close through `oncancel` or `onconfirm`.
  import type { Snippet } from "svelte";

  let {
    open,
    title,
    confirmLabel,
    cancelLabel,
    busy = false,
    onconfirm,
    oncancel,
    children,
  }: {
    open: boolean;
    title: string;
    confirmLabel: string;
    cancelLabel: string;
    /**
     * While the action runs: both buttons do nothing and Esc is ignored. If the
     * browser closes the dialog anyway, `oncancel` still runs.
     */
    busy?: boolean;
    onconfirm: () => void;
    oncancel: () => void;
    /** The consequence, and anything the action reports while still open. */
    children: Snippet;
  } = $props();

  const id = $props.id();

  let dialog: HTMLDialogElement;
  let cancelButton: HTMLButtonElement;
  let trigger: HTMLElement | null = null;

  $effect(() => {
    if (open && !dialog.open) {
      trigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dialog.showModal();
      cancelButton.focus();
    } else if (!open && dialog.open) {
      dialog.close();
    }
  });

  // Esc fires `cancel`; the parent decides whether the dialog closes.
  function onCancelEvent(event: Event) {
    event.preventDefault();
    if (!busy) oncancel();
  }

  // The browser can still close it on a repeated Esc, even while busy. Tell
  // the parent every time, so its `open` matches and the dialog can reopen.
  function onClose() {
    if (open) oncancel();
    if (trigger?.isConnected) trigger.focus();
    trigger = null;
  }
</script>

<dialog
  bind:this={dialog}
  class="dialog card message"
  role="alertdialog"
  aria-labelledby="{id}-title"
  aria-describedby="{id}-body"
  aria-busy={busy}
  oncancel={onCancelEvent}
  onclose={onClose}
>
  <h2 id="{id}-title" class="card-title">{title}</h2>
  <div id="{id}-body" class="body">
    {@render children()}
  </div>
  <div class="buttons">
    <button
      bind:this={cancelButton}
      type="button"
      class="button"
      aria-disabled={busy}
      onclick={() => {
        if (!busy) oncancel();
      }}>{cancelLabel}</button
    >
    <button
      type="button"
      class="button confirm"
      aria-disabled={busy}
      onclick={() => {
        if (!busy) onconfirm();
      }}>{confirmLabel}</button
    >
  </div>
</dialog>

<style>
  .dialog {
    width: min(100% - 2 * var(--space-4), 36rem);
    max-height: calc(100% - 2 * var(--space-4));
    overflow-y: auto;
    color: var(--ink);
  }

  .dialog::backdrop {
    background: rgb(0 0 0 / 0.6);
  }

  .dialog > * + * {
    margin-block-start: var(--space-4);
  }

  .body {
    display: grid;
    gap: var(--space-3);
  }

  .body :global(code) {
    overflow-wrap: anywhere;
  }

  /* The safe action first, both in reading order and on the left. */
  .buttons {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-3);
    margin-block-start: var(--space-6);
  }

  .confirm {
    border-color: var(--accent);
  }

  .button[aria-disabled="true"] {
    cursor: default;
    opacity: 0.6;
  }

  .button[aria-disabled="true"]:hover {
    background: var(--surface-2);
  }

  @media (max-width: 767.98px) {
    .buttons {
      flex-direction: column;
      align-items: stretch;
    }

    .buttons .button {
      justify-content: center;
    }
  }
</style>
