<script lang="ts">
  // Where a user is logged in, and closing a session from afar: a lost or
  // handed-back phone is cut off at once and returns to its login screen
  // within seconds. Admin only, like the server.
  import { onMount } from "svelte";
  import { getList, post } from "./api";
  import { deviceName, when } from "./format";
  import { onChange } from "./live";
  import type { Saved, SessionInfo, User } from "./types";

  let { user, onclose }: { user: User; onclose: () => void } = $props();

  let sessions = $state<SessionInfo[] | null>(null);
  let error = $state("");
  let message = $state("");
  let busy = $state(false);

  /**
   * Loads the user's open sessions.
   * user 3 -> sessions = [{ device: "motorola edge 40 neo", .. }]
   */
  async function load() {
    try {
      sessions = await getList<SessionInfo>("SessionInfo", `/v1/users/${user.id}/sessions`);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }
  onMount(() => {
    void load();
    return onChange(["users"], load);
  });

  /**
   * Closes one session after asking.
   * session 42 -> "Se cerró la sesión en motorola edge 40 neo"
   */
  async function revoke(s: SessionInfo) {
    const where = deviceName(s.device);
    const question = s.current
      ? `Esta es su propia sesión en ${where}. Si la cierra tendrá que entrar de nuevo. ¿Cerrarla?`
      : `¿Cerrar la sesión de ${user.first_name} en ${where}? Ese dispositivo volverá a pedir usuario y contraseña.`;
    if (!confirm(question)) return;
    busy = true;
    error = "";
    try {
      await post<Saved>(`/v1/sessions/${s.id}/revoke`, null, null, "Saved");
      message = `Se cerró la sesión en ${where}`;
      await load();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="panel stack">
  <div class="row spread">
    <div>
      <h2>Sesiones de {user.first_name} {user.last_name}</h2>
      <p class="muted small">Dispositivos donde «{user.username}» tiene la sesión abierta.</p>
    </div>
    <button class="ghost" onclick={onclose}>Cerrar</button>
  </div>

  {#if error}<p class="error">{error}</p>{/if}
  {#if message && !error}<p class="ok">{message}</p>{/if}

  {#if sessions && sessions.length === 0}
    <p class="muted">No tiene ninguna sesión abierta.</p>
  {/if}
  <ul class="list">
    {#each sessions ?? [] as s (s.id)}
      <li class="row spread">
        <span>
          <strong>{deviceName(s.device)}</strong>
          {#if s.current}<span class="badge badge-ok">Esta sesión</span>{/if}
          <div class="muted small">Último uso: {when(s.last_seen_ms)} · desde {when(s.created_ms)}</div>
        </span>
        <button class="danger" disabled={busy} onclick={() => revoke(s)}>Cerrar sesión</button>
      </li>
    {/each}
  </ul>
</div>
