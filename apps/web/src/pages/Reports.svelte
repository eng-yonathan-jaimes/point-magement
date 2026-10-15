<script lang="ts">
  // Exports and reports (Phase 3): the event in numbers, the churches
  // ranked, and the whole event as one Excel workbook to keep. Live, like
  // every screen; printable for announcing the churches' standings.
  import { onMount } from "svelte";
  import { download, get } from "../lib/api";
  import { onChange } from "../lib/live";
  import type { EventSummary } from "../lib/types";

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
      error = e instanceof Error ? e.message : String(e);
    }
  }
  onMount(() => {
    void load();
    return onChange(["scores", "participants", "churches", "schedule", "activity", "teams"], load);
  });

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
      error = e instanceof Error ? e.message : String(e);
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
        {busy ? "Preparando…" : "Descargar Excel del evento"}
      </button>
    </div>
  </div>
  {#if error}<p class="error">{error}</p>{/if}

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
      <p class="muted small">
        Suma de los puntos de sus participantes activos. El promedio sirve para comparar iglesias de distinto tamaño.
      </p>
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
      {#if summary.churches.length === 0}<p class="muted">Todavía no hay participantes.</p>{/if}
    </div>

    <div class="panel no-print">
      <h2>Qué trae el Excel</h2>
      <ul class="sheets">
        <li><strong>Clasificación</strong>: puesto, número, nombre completo, iglesia, edad y puntos de cada participante.</li>
        <li><strong>Iglesias</strong>: esta misma tabla.</li>
        <li><strong>Actividades</strong>: cada actividad con su etapa, tipo, estado, horas de inicio y fin, y puntos entregados.</li>
        <li><strong>Resultados</strong>: los puntos y el puesto de cada participante en cada actividad.</li>
        <li><strong>Movimientos</strong>: cada cambio de puntos, con quién lo hizo y por qué.</li>
      </ul>
      <p class="muted small">Las horas están en la hora de Colombia. Cada hoja tiene filtros en los títulos.</p>
    </div>
  {/if}
</section>

<style>
  .tiles { display: grid; grid-template-columns: repeat(auto-fit, minmax(160px, 1fr)); gap: 12px; }
  .tile { display: flex; flex-direction: column; gap: 2px; }
  .n { font-size: 26px; font-weight: 700; color: var(--accent); font-variant-numeric: tabular-nums; }
  tr.leader td { background: rgb(245 197 66 / 0.08); }
  .sheets { margin: 8px 0; padding-left: 20px; display: flex; flex-direction: column; gap: 4px; }
  @media print {
    .n { color: black; }
    tr.leader td { background: none; }
  }
</style>
