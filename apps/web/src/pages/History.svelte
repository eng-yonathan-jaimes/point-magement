<script lang="ts">
  import { setSub, subOr } from "../lib/router.svelte";
  // What happened, for the admin (plan 4.17): every change put in words,
  // and every change of points across everyone. Newest first, page by page,
  // and live: something done on any phone or screen appears here at once.
  import { getList } from "../lib/api";
  import { entrySourceLabel, when, errorText } from "../lib/format";
  import { TOPICS, liveLoad } from "../lib/live";
  import type { AuditEntry, PointFeedEntry } from "../lib/types";

  /** Rows per page; matches the server. */
  const PAGE = 100;

  // Kept in the address, so a reload stays on the same tab.
  let tab = $state<"changes" | "points">(subOr(["changes", "points"] as const, "changes"));
  let manualOnly = $state(false);
  let changes = $state<AuditEntry[]>([]);
  let points = $state<PointFeedEntry[]>([]);
  /** A full page came back last time, so older rows may follow. */
  let more = $state(false);
  let error = $state("");
  let busy = $state(false);

  /**
   * Prepends the newest page, keeping older rows already loaded, so a live
   * update does not throw away what the admin scrolled to.
   * ([5, 4], [3, 2, 1]) -> [5, 4, 3, 2, 1]
   */
  function merge<T>(page: T[], loaded: T[], id: (row: T) => number): T[] {
    const last = page.at(-1);
    return last == null ? page : [...page, ...loaded.filter((r) => id(r) < id(last))];
  }

  function pointsPath(before?: number): string {
    const q = new URLSearchParams();
    if (manualOnly) q.set("manual", "true");
    if (before != null) q.set("before", String(before));
    const s = q.toString();
    return `/v1/audit/points${s ? `?${s}` : ""}`;
  }

  /**
   * Loads the newest page of the open tab.
   * tab "changes" -> changes = [newest 100, ..older already loaded]
   */
  async function load() {
    try {
      if (tab === "changes") {
        const page = await getList<AuditEntry>("AuditEntry", "/v1/audit");
        changes = merge(page, changes, (e) => e.id);
        if (changes.length <= PAGE) more = page.length === PAGE;
      } else {
        const page = await getList<PointFeedEntry>("PointFeedEntry", pointsPath());
        points = merge(page, points, (p) => p.entry.id);
        if (points.length <= PAGE) more = page.length === PAGE;
      }
      error = "";
    } catch (e) {
      error = errorText(e);
    }
  }

  /**
   * Loads the next older page.
   * changes [100..1 loaded] -> changes + 100 older
   */
  async function loadMore() {
    busy = true;
    try {
      if (tab === "changes") {
        const page = await getList<AuditEntry>("AuditEntry", `/v1/audit?before=${changes.at(-1)?.id ?? ""}`);
        changes = [...changes, ...page];
        more = page.length === PAGE;
      } else {
        const page = await getList<PointFeedEntry>("PointFeedEntry", pointsPath(points.at(-1)?.entry.id));
        points = [...points, ...page];
        more = page.length === PAGE;
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  /**
   * Switches tab or filter and starts from the newest again.
   * ("points") -> points = newest 100
   */
  function show(next: "changes" | "points") {
    tab = next;
    setSub(next);
    changes = [];
    points = [];
    more = false;
    void load();
  }

  // Anything can add a line here.
  liveLoad(TOPICS, load);
</script>

<section class="stack">
  <div class="row spread">
    <h1>Historial</h1>
    <div class="tabs" role="tablist">
      <button role="tab" aria-selected={tab === "changes"} class:primary={tab === "changes"} onclick={() => show("changes")}>
        Cambios
      </button>
      <button role="tab" aria-selected={tab === "points"} class:primary={tab === "points"} onclick={() => show("points")}>
        Puntos
      </button>
    </div>
  </div>
  {#if error}<p class="error">{error}</p>{/if}

  <div class="panel">
    {#if tab === "changes"}
      <div class="scroll">
        <table>
          <thead><tr><th>Cuándo</th><th>Quién</th><th>Qué</th></tr></thead>
          <tbody>
            {#each changes as e (e.id)}
              <tr>
                <td class="small nowrap">{when(e.at_ms)}</td>
                <td>{e.by ?? "Sistema"}</td>
                <td>{e.what}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if changes.length === 0}<p class="muted">Sin cambios.</p>{/if}
    {:else}
      <label class="check">
        <input type="checkbox" bind:checked={manualOnly} onchange={() => show("points")} />
        Solo manuales y automáticos
      </label>
      <div class="scroll">
        <table>
          <thead>
            <tr><th>Cuándo</th><th>Participante</th><th>Qué</th><th class="num">Puntos</th><th class="num">Total</th><th>Quién y por qué</th></tr>
          </thead>
          <tbody>
            {#each points as p (p.entry.id)}
              <tr class:cancelled={p.entry.cancelled}>
                <td class="small nowrap">{when(p.entry.at_ms)}</td>
                <td>{p.participant}</td>
                <td>
                  {p.entry.activity ?? "Ajuste"}
                  <div class="muted small">
                    {entrySourceLabel[p.entry.source]}{#if p.entry.position} · {p.entry.position}.º puesto{/if}{#if p.entry.cancelled} · anulado{/if}
                  </div>
                </td>
                <td class="num" class:plus={p.entry.delta > 0} class:minus={p.entry.delta < 0}>
                  {p.entry.delta > 0 ? "+" : ""}{p.entry.delta}
                </td>
                <td class="num">{p.entry.total_after}</td>
                <td>
                  {p.entry.by}
                  {#if p.entry.reason}<div class="muted small">{p.entry.reason}</div>{/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if points.length === 0}<p class="muted">Sin cambios.</p>{/if}
    {/if}

    {#if more}
      <div class="row more"><button disabled={busy} onclick={loadMore}>Ver más</button></div>
    {/if}
  </div>
</section>

<style>
  .tabs { display: flex; }
  .tabs button:first-child { border-radius: 6px 0 0 6px; }
  .tabs button:last-child { border-radius: 0 6px 6px 0; }
  .nowrap { white-space: nowrap; }
  .plus { color: var(--ok); font-weight: 600; }
  .minus { color: var(--error); font-weight: 600; }
  tr.cancelled td { color: var(--muted); }
  .more { justify-content: center; margin-top: 12px; }
</style>
