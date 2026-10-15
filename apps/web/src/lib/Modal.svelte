<script lang="ts">
  // A form shown over the page where the user is, instead of at the top of
  // it. Escape closes it; a click outside does not, so typing is never lost.
  import { onMount, type Snippet } from "svelte";

  let { onclose, children }: { onclose: () => void; children: Snippet } = $props();

  let dialog: HTMLDialogElement;
  onMount(() => dialog.showModal());

  /**
   * Closes on Escape.
   * Escape key -> onclose()
   */
  function cancel(event: Event) {
    event.preventDefault();
    onclose();
  }
</script>

<dialog bind:this={dialog} oncancel={cancel}>
  {@render children()}
</dialog>

<style>
  dialog {
    width: min(720px, calc(100vw - 32px));
    max-height: calc(100vh - 32px);
    padding: 0;
    border: none;
    background: transparent;
    color: inherit;
  }
  dialog::backdrop { background: rgb(0 0 0 / 0.6); }
</style>
