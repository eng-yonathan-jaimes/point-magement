<script lang="ts">
  // Public page: no login. Shows number, first name and last initial only
  // (decision 12). Refreshes the moment points change (lib/live.ts), and the
  // server answers "not modified" with no body when nothing changed, so
  // leaving it open on a phone costs almost no data.
  import { getIfChanged } from "../lib/api";
  import { liveLoad } from "../lib/live";
  import { router } from "../lib/router.svelte";
  import { session } from "../lib/session.svelte";
  import type { Leaderboard } from "../lib/types";

  let board = $state<Leaderboard | null>(null);
  let etag: string | null = null;
  let search = $state("");
  let offline = $state(false);
  /** Numbers each request; only the newest one's answer is shown. */
  let latest = 0;

  /**
   * Refreshes the leaderboard.
   * search "ana" -> board = rows matching "ana"
   */
  async function refresh() {
    const q = search.trim();
    const mine = ++latest;
    try {
      const path = `/v1/leaderboard?limit=200${q ? `&search=${encodeURIComponent(q)}` : ""}`;
      const res = await getIfChanged<Leaderboard>("Leaderboard", path, etag);
      // An older search answering late must not replace a newer one.
      if (mine !== latest) return;
      if (res.value) board = res.value;
      etag = res.etag;
      offline = false;
    } catch {
      if (mine === latest) offline = true;
    }
  }

  liveLoad(["scores"], refresh);

  /** Waits for a pause in typing, so each key is not its own request. */
  let typing: ReturnType<typeof setTimeout> | undefined;
  function searchSoon() {
    clearTimeout(typing);
    typing = setTimeout(() => void refresh(), 250);
  }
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
    oninput={searchSoon}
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
