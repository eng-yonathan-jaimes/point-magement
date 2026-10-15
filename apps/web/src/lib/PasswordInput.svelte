<script lang="ts">
  // A password field with a button to show what was typed, so staff can
  // check a password before saving it or retrying a failed login.
  import type { HTMLInputAttributes } from "svelte/elements";

  let {
    value = $bindable(""),
    ...rest
  }: Omit<HTMLInputAttributes, "type" | "value"> & { value?: string } = $props();

  let shown = $state(false);
</script>

<span class="password">
  <input type={shown ? "text" : "password"} bind:value {...rest} />
  <button
    type="button"
    class="ghost"
    aria-pressed={shown}
    aria-label={shown ? "Ocultar contraseña" : "Mostrar contraseña"}
    onclick={() => (shown = !shown)}>{shown ? "Ocultar" : "Mostrar"}</button
  >
</span>

<style>
  .password { display: flex; gap: 6px; }
  .password input { flex: 1; min-width: 0; }
  .password button { flex: none; font-size: 13px; }
</style>
