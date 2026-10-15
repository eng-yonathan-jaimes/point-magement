<script lang="ts">
  // Public page: no login. Shows number, first name and last initial only
  // (decision 12). Refreshes the moment points change (lib/live.ts), and the
  // server answers "not modified" with no body when nothing changed, so
  // leaving it open on a phone costs almost no data.
  import { onDestroy, onMount } from "svelte";
  import { getIfChanged } from "../lib/api";
  import { onChange } from "../lib/live";
  import { router } from "../lib/router.svelte";
  import { session } from "../lib/session.svelte";
  import type { Leaderboard } from "../lib/types";

  /** A safety net only; changes arrive live. */
  const SAFETY_REFRESH_MS = 30_000;

  let board = $state<Leaderboard | null>(null);
  let etag: string | null = null;
  let search = $state("");
  let appliedSearch = "";
  let offline = $state(false);

  /**
   * Refreshes the leaderboard.
   * search "ana" -> board = rows matching "ana"
   */
  async function refresh() {
    const q = search.trim();
    if (q !== appliedSearch) etag = null;
    try {
      const path = `/v1/leaderboard?limit=200${q ? `&search=${encodeURIComponent(q)}` : ""}`;
      const res = await getIfChanged<Leaderboard>("Leaderboard", path, etag);
      if (res.value) board = res.value;
      etag = res.etag;
      appliedSearch = q;
      offline = false;
    } catch {
      offline = true;
    }
  }

  let timer: ReturnType<typeof setInterval> | undefined;
  onMount(() => {
    void refresh();
    timer = setInterval(() => void refresh(), SAFETY_REFRESH_MS);
    return onChange(["scores"], refresh);
  });
  onDestroy(() => clearInterval(timer));
</script>

<main class="board">
  <!-- This page hides the panel's menu, and the desktop app has no browser
       back button: staff who came from the panel need a way back. -->
  {#if session.me}
    <a class="button back" href={`#${router.lastPanel}`}>← Volver al panel</a>
  {/if}
  <h1>Tabla de posiciones</h1>
  <input
    class="search"
    placeholder="Buscar por número o nombre"
    bind:value={search}
    oninput={() => void refresh()}
  />
  {#if offline}<p class="muted small">Sin conexión; mostrando los últimos datos.</p>{/if}

  <table>
    <thead>
      <tr><th>Puesto</th><th>#</th><th>Nombre</th><th class="num">Total</th><th class="num">Ganados</th><th class="num">Perdidos</th></tr>
    </thead>
    <tbody>
      {#each board?.rows ?? [] as r (r.number)}
        <tr>
          <td>{r.rank}</td>
          <td>{r.number}</td>
          <td>{r.name}</td>
          <td class="num strong">{r.total}</td>
          <td class="num">{r.won}</td>
          <td class="num">{r.lost}</td>
        </tr>
      {/each}
    </tbody>
  </table>
  {#if board}<p class="muted small">{board.participants} participantes</p>{/if}
</main>
