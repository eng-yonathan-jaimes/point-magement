<script lang="ts">
  import { errorText } from "../lib/format";
  // Exports and reports (Phase 3): the event in numbers, the churches
  // ranked, and the whole event as one Excel workbook to keep. Live, like
  // every screen; printable for announcing the churches' standings.
  import { download, get } from "../lib/api";
  import { liveLoad } from "../lib/live";
  import ParticipantList from "../lib/ParticipantList.svelte";
  import type { EventSummary } from "../lib/types";

  /** The printable participant list, when open. */
  let list = $state<{ withDocuments: boolean } | null>(null);
  let withDocuments = $state(false);

  let summary = $state<EventSummary | null>(null);
  let error = $state("");
  let busy = $state(false);

  /** One decimal, Colombian style: 12,5. */
  const oneDecimal = new Intl.NumberFormat("es-CO", { maximumFractionDigits: 1 });
  const whole = new Intl.NumberFormat("es-CO");

  /**
   * Loads the numbers.
   * () -> summary = { participants: 160, churches: [..], .. }
   */
  async function load() {
    try {
      summary = await get<EventSummary>("EventSummary", "/v1/reports/summary");
      error = "";
    } catch (e) {
      error = errorText(e);
    }
  }
  liveLoad(["scores", "participants", "churches", "schedule", "activity", "teams"], load);

  /**
   * Downloads the workbook, named with today's date.
   * click -> evento-2026-10-15.xlsx
   */
  async function downloadExcel() {
    busy = true;
    error = "";
    try {
      const today = new Date().toLocaleDateString("en-CA", { timeZone: "America/Bogota" });
      await download("/v1/reports/event.xlsx", `evento-${today}.xlsx`);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<section class="stack report">
  <div class="row spread">
    <h1>Reportes</h1>
    <div class="row no-print">
      <button class="ghost" onclick={() => window.print()}>Imprimir</button>
      <button class="primary" disabled={busy} onclick={downloadExcel}>
        {busy ? "Preparando…" : "Descargar Excel"}
      </button>
    </div>
  </div>
  {#if error}<p class="error">{error}</p>{/if}

  <div class="panel stack tight no-print">
    <h2>Listas para imprimir</h2>
    <p class="muted small">
      Participantes por iglesia y sexo, con los datos de este momento. Se abre como una hoja carta: imprímala o guárdela
      como PDF.
    </p>
    <div class="row">
      <label class="check"><input type="checkbox" bind:checked={withDocuments} /> Incluir tipo y número de documento</label>
      <button class="primary" onclick={() => (list = { withDocuments })}>Ver lista</button>
    </div>
  </div>

  {#if list}
    <ParticipantList withDocuments={list.withDocuments} onclose={() => (list = null)} />
  {/if}

  {#if summary}
    <div class="tiles">
      <div class="panel tile"><span class="n">{whole.format(summary.participants)}</span><span class="muted">participantes</span></div>
      <div class="panel tile"><span class="n">{whole.format(summary.points)}</span><span class="muted">puntos en total</span></div>
      <div class="panel tile">
        <span class="n">{summary.activities_done} de {summary.activities_total}</span>
        <span class="muted">actividades terminadas</span>
      </div>
      <div class="panel tile"><span class="n">{whole.format(summary.scans)}</span><span class="muted">registros</span></div>
      <div class="panel tile"><span class="n">{summary.team_results}</span><span class="muted">resultados por equipo</span></div>
    </div>

    <div class="panel">
      <h2>Iglesias</h2>
      <div class="scroll">
        <table>
          <thead>
            <tr>
              <th class="num">Puesto</th><th>Iglesia</th><th class="num">Participantes</th>
              <th class="num">Puntos</th><th class="num">Promedio</th><th>Mejor participante</th>
            </tr>
          </thead>
          <tbody>
            {#each summary.churches as c, i (c.name)}
              <tr class:leader={i === 0 && c.total > 0}>
                <td class="num">{i + 1}</td>
                <td><strong>{c.name}</strong></td>
                <td class="num">{c.participants}</td>
                <td class="num strong">{whole.format(c.total)}</td>
                <td class="num">{oneDecimal.format(c.total / Math.max(c.participants, 1))}</td>
                <td>{#if c.best}{c.best} <span class="muted small">· {c.best_total} pts</span>{/if}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if summary.churches.length === 0}<p class="muted">Sin participantes.</p>{/if}
    </div>
  {/if}
</section>

<style>
  .tight { gap: 8px; }
  .tiles { display: grid; grid-template-columns: repeat(auto-fit, minmax(160px, 1fr)); gap: 12px; }
  .tile { display: flex; flex-direction: column; gap: 2px; }
  .n { font-size: 26px; font-weight: 700; color: var(--accent); font-variant-numeric: tabular-nums; }
  tr.leader td { background: rgb(245 197 66 / 0.08); }
  @media print {
    .n { color: black; }
    tr.leader td { background: none; }
  }
</style>
