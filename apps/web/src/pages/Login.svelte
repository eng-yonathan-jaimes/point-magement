<script lang="ts">
  import { errorText } from "../lib/format";
  import PasswordInput from "../lib/PasswordInput.svelte";
  import { login } from "../lib/session.svelte";
  import { routes } from "../lib/router.svelte";

  let username = $state("");
  let password = $state("");
  let error = $state("");
  let busy = $state(false);

  /**
   * Submits login form.
   * ("ana", "secret") -> logged in, or error shown
   */
  async function submit(event: SubmitEvent) {
    event.preventDefault();
    error = "";
    busy = true;
    try {
      await login(username.trim(), password);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<main class="login">
  <form class="panel" onsubmit={submit}>
    <h1>Gestión de Puntos</h1>
    <label>
      Usuario
      <input bind:value={username} autocomplete="username" required />
    </label>
    <label>
      Contraseña
      <PasswordInput bind:value={password} autocomplete="current-password" required />
    </label>
    {#if error}<p class="error">{error}</p>{/if}
    <button type="submit" class="primary" disabled={busy}>
      {busy ? "Entrando…" : "Entrar"}
    </button>
    <a class="muted small" href={`#${routes.leaderboard}`}>Ver la tabla de posiciones</a>
  </form>
</main>
