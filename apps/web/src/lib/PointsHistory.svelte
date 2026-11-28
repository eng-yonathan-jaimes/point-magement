<script lang="ts">
  // One participant's points: the total, every row of the ledger with who
  // did it and why, adding or removing points by hand with a reason
  // (decision 4), and cancelling a scan recorded by mistake (decision 20).
  // Reloads live while open, so a scan on a phone shows up at once.
  import { get, newRequestId, post } from "./api";
  import { entrySourceLabel, when, errorText } from "./format";
  import { liveLoad, type Changed } from "./live";
  import { can } from "./session.svelte";
  import {
    CancelStatus,
    Permission,
    type CancelScanResponse,
    type Participant,
    type PointEntry,
    type PointHistory,
    type PointsAdjusted,
  } from "./types";

  let { person, onclose }: { person: Participant; onclose: () => void } = $props();

  let history = $state<PointHistory | null>(null);
  let error = $state("");
  let message = $state("");
  let busy = $state(false);

  const canChange = $derived(can(Permission.ManualPoints));

  /**
   * What loads the history in full: anything after a reconnection, and the
   * activity and staff names its rows show.
   */
  const RELOAD_ALL = ["all", "schedule", "users"];
  /** Each load builds on the one before, so they run one at a time. */
  let loading: Promise<void> = Promise.resolve();

  /**
   * Loads the ledger: in full the first time and after renames, otherwise
   * only the rows written since the newest one shown. Every change of
   * points anywhere lands here, so that is usually none. When rows already
   * shown have changed, such as a cancelled scan, the server sends them all.
   * (full) -> history = { total: 35, entries: [..] }; () -> new rows on top
   */
  function load(full: boolean): Promise<void> {
    loading = loading.then(async () => {
      const held = full ? null : history;
      const since = held ? `?after=${held.entries[0]?.id ?? 0}&revision=${held.revision}` : "";
      try {
        const page = await get<PointHistory>("PointHistory", `/v1/participants/${person.id}/history${since}`);
        history =
          held && page.revision === held.revision ? { ...page, entries: [...page.entries, ...held.entries] } : page;
      } catch (e) {
        error = errorText(e);
      }
    });
    return loading;
  }
  liveLoad(["scores", "participants", "schedule", "users"], (changed?: Changed) =>
    load(!changed || RELOAD_ALL.some((t) => changed.has(t))),
  );

  // ------------------------------------------------------------ by hand

  let mode = $state<"add" | "remove">("add");
  let amount = $state("");
  let reason = $state("");
  // Kept until a change succeeds, so retrying after a lost answer is
  // recognised by the server and never counts twice.
  let requestId = newRequestId();

  /**
   * Sends the change by hand.
   * (remove, 8, "Se salió") with 5 points -> "Solo tenía 5 · total 0"
   */
  async function adjust(event: SubmitEvent) {
    event.preventDefault();
    const n = Number(amount);
    if (!Number.isInteger(n) || n <= 0) {
      error = "Puntos: entero mayor que 0";
      return;
    }
    busy = true;
    error = "";
    message = "";
    try {
      const r = await post<PointsAdjusted>(
        `/v1/participants/${person.id}/points`,
        "PointsAdjustment",
        { client_request_id: requestId, delta: mode === "add" ? n : -n, reason },
        "PointsAdjusted",
      );
      requestId = newRequestId();
      amount = "";
      reason = "";
      if (mode === "add") {
        message = `+${r.applied} · total ${r.new_total}`;
      } else if (r.applied === 0) {
        message = "Ya tenía 0";
      } else if (r.applied < r.requested) {
        message = `Solo tenía ${r.applied} · total ${r.new_total}`;
      } else {
        message = `−${r.applied} · total ${r.new_total}`;
      }
      await load(false);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  // ------------------------------------------------------------ cancel

  /** The scan row being cancelled, waiting for its reason. */
  let cancelling = $state<PointEntry | null>(null);
  let cancelReason = $state("");

  /**
   * Cancels the chosen scan.
   * (scan of 10 points, "Camiseta equivocada") -> "Anulado: −10 · total 25"
   */
  async function cancelScan(event: SubmitEvent) {
    event.preventDefault();
    if (!cancelling?.cancel_scan) return;
    busy = true;
    error = "";
    message = "";
    try {
      const r = await post<CancelScanResponse>(
        "/v1/scans/cancel",
        "CancelScanRequest",
        { client_scan_id: cancelling.cancel_scan, reason: cancelReason },
        "CancelScanResponse",
      );
      message =
        r.status === CancelStatus.AlreadyCancelled
          ? "Ya estaba anulado"
          : `Anulado: −${r.removed} · total ${r.new_total}`;
      cancelling = null;
      cancelReason = "";
      await load(false);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="panel stack history">
  <div class="row spread">
    <h2>#{person.number} {person.first_name} {person.last_name}</h2>
    <div class="row">
      <p class="total">{history?.total ?? person.total} <span class="muted small">puntos</span></p>
      <button class="ghost" onclick={onclose}>Cerrar</button>
    </div>
  </div>

  {#if error}<p class="error">{error}</p>{/if}
  {#if message && !error}<p class="ok">{message}</p>{/if}

  {#if canChange}
    <form class="adjust" onsubmit={adjust}>
      <div class="mode" role="group" aria-label="Sumar o restar">
        <button type="button" class:primary={mode === "add"} onclick={() => (mode = "add")}>Sumar</button>
        <button type="button" class:danger={mode === "remove"} onclick={() => (mode = "remove")}>Restar</button>
      </div>
      <input class="narrow" type="number" min="1" placeholder="Puntos" aria-label="Puntos" bind:value={amount} required />
      <input class="reason" placeholder="Motivo" aria-label="Motivo" maxlength="200" bind:value={reason} required />
      <button class="primary" type="submit" disabled={busy}>Guardar</button>
    </form>
  {/if}

  {#if cancelling}
    <form class="cancel" onsubmit={cancelScan}>
      <p>
        Anular <strong>{cancelling.activity ?? "el registro"}</strong> (−{cancelling.delta} pts). No podrá registrarse
        de nuevo en esa actividad.
      </p>
      <div class="row">
        <input class="reason" placeholder="Motivo" maxlength="200" bind:value={cancelReason} required />
        <button class="danger" type="submit" disabled={busy}>Anular</button>
        <button class="ghost" type="button" onclick={() => (cancelling = null)}>Volver</button>
      </div>
    </form>
  {/if}

  <div class="scroll">
    <table>
      <thead>
        <tr><th>Cuándo</th><th>Qué</th><th class="num">Puntos</th><th class="num">Total</th><th>Quién y por qué</th><th></th></tr>
      </thead>
      <tbody>
        {#each history?.entries ?? [] as e (e.id)}
          <tr class:cancelled={e.cancelled}>
            <td class="small">{when(e.at_ms)}</td>
            <td>
              {e.activity ?? "Ajuste"}
              <div class="muted small">
                {entrySourceLabel[e.source]}{#if e.position} · {e.position}.º puesto{/if}{#if e.cancelled} · anulado{/if}
              </div>
            </td>
            <td class="num" class:plus={e.delta > 0} class:minus={e.delta < 0}>
              {e.delta > 0 ? "+" : ""}{e.delta}
              {#if e.requested}<div class="muted small">se pidieron {e.requested}</div>{/if}
            </td>
            <td class="num">{e.total_after}</td>
            <td>
              {e.by}
              {#if e.reason}<div class="muted small">{e.reason}</div>{/if}
            </td>
            <td>
              {#if canChange && e.cancel_scan && !cancelling}
                <button class="ghost" onclick={() => (cancelling = e)}>Anular</button>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
    {#if history && history.entries.length === 0}<p class="muted">Sin puntos.</p>{/if}
  </div>
</div>

<style>
  .history { max-height: calc(100vh - 48px); overflow: auto; }
  .total { font-size: 28px; font-weight: 700; color: var(--accent); margin: 0; }
  .adjust { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
  .mode { display: flex; gap: 0; }
  .mode button:first-child { border-radius: 6px 0 0 6px; }
  .mode button:last-child { border-radius: 0 6px 6px 0; }
  .reason { flex: 1; min-width: 200px; }
  .cancel { border: 1px solid var(--error); border-radius: 8px; padding: 12px; display: flex; flex-direction: column; gap: 8px; }
  .plus { color: var(--ok); font-weight: 600; }
  .minus { color: var(--error); font-weight: 600; }
  tr.cancelled td { color: var(--muted); text-decoration: line-through; }
  tr.cancelled td:last-child { text-decoration: none; }
</style>
