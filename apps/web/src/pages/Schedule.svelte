<script lang="ts">
  import { liveLoad } from "../lib/live";
  import { get, post } from "../lib/api";
  import { groupingLabel, intOrNull, kindLabel, orNull, ordinal, parseLadder, stateLabel, when, errorText, TAKES_POINTS } from "../lib/format";
  import Modal from "../lib/Modal.svelte";
  import { can, isAdmin } from "../lib/session.svelte";
  import {
    ContestKind,
    Grouping,
    Permission,
    RunState,
    type ContestInput,
    type ContestView,
    type Saved,
    type Schedule,
    type StageInput,
    type StageView,
  } from "../lib/types";

  let schedule = $state<Schedule | null>(null);
  let error = $state("");
  let message = $state("");
  let busy = $state(false);

  const canEdit = $derived(can(Permission.ManageSchedule));

  /**
   * Loads the schedule.
   * GET /v1/schedule -> schedule = { stages: [..] }
   */
  async function load() {
    try {
      schedule = await get<Schedule>("Schedule", "/v1/schedule");
    } catch (e) {
      error = errorText(e);
    }
  }
  liveLoad(["schedule"], load);

  /**
   * Saves stage/contest.
   * ("/v1/stages", "StageInput", {..}, "Etapa guardada") -> message shown
   */
  async function save(path: string, type: "StageInput" | "ContestInput", body: object, done: string) {
    busy = true;
    error = "";
    try {
      await post<Saved>(path, type, body, "Saved");
      message = done;
      stageForm = null;
      contestForm = null;
      await load();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  /**
   * Closes open forms.
   * stageForm open -> stageForm = null
   */
  function closeForms() {
    stageForm = null;
    contestForm = null;
    error = "";
  }


  /**
   * Words contest delete.
   * pending Relay -> "¿Eliminar «Relay»?"
   */
  function contestQuestion(c: ContestView): string {
    const ask = `¿Eliminar «${c.name}»?`;
    return c.state === RunState.Pending ? ask : `${ask} ${TAKES_POINTS}`;
  }

  /**
   * Words stage delete.
   * Day 1 -> "¿Eliminar la etapa «Day 1» con sus equipos y concursos?"
   */
  function stageQuestion(stage: StageView): string {
    const ask = `¿Eliminar la etapa «${stage.name}» con sus equipos y concursos?`;
    return stage.contests.every((c) => c.state === RunState.Pending) ? ask : `${ask} ${TAKES_POINTS}`;
  }

  /**
   * Checks removal allowed.
   * staff, [Pending, Ended] -> false
   */
  const canRemove = (states: RunState[]) => isAdmin() || states.every((s) => s === RunState.Pending);

  /**
   * Resets a contest.
   * Relay (ended) -> Relay pending, points removed
   */
  async function reset(c: ContestView) {
    await remove(`/v1/activities/${c.activity_id}/reset`, `¿Reiniciar «${c.name}»? ${TAKES_POINTS}`, "Reiniciado");
  }

  /**
   * Posts after confirm.
   * ("/v1/stages/2/delete", "¿Eliminar...?", ..) -> removed
   */
  async function remove(path: string, question: string, done: string) {
    if (!confirm(question)) return;
    busy = true;
    error = "";
    try {
      await post<Saved>(path, null, null, "Saved");
      message = done;
      stageForm = null;
      contestForm = null;
      await load();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  // ------------------------------------------------------------------ stages

  let stageForm = $state<(Omit<StageInput, "block_size"> & { id: number | null; block: string }) | null>(null);

  /**
   * Opens new stage.
   * 2 stages exist -> stageForm { sort_order: 3, block: "20" }
   */
  function newStage() {
    stageForm = {
      id: null,
      name: "",
      sort_order: (schedule?.stages.length ?? 0) + 1,
      grouping: Grouping.Blocks,
      block: "20",
    };
  }

  /**
   * Opens stage edit.
   * StageView { name: "Day 1" } -> stageForm { name: "Day 1", .. }
   */
  function editStage(s: StageView) {
    stageForm = {
      id: s.id,
      name: s.name,
      sort_order: s.sort_order,
      grouping: s.grouping,
      block: String(s.block_size ?? ""),
    };
  }

  /**
   * Submits stage form.
   * stageForm { name: "Day 1" } -> POST /v1/stages
   */
  function submitStage(event: SubmitEvent) {
    event.preventDefault();
    if (!stageForm) return;
    const f = stageForm;
    const body: StageInput = {
      name: f.name,
      sort_order: Number(f.sort_order) || 0,
      grouping: Number(f.grouping) as Grouping,
      block_size: Number(f.grouping) === Grouping.Blocks ? intOrNull(f.block) : null,
    };
    void save(f.id ? `/v1/stages/${f.id}` : "/v1/stages", "StageInput", body, "Etapa guardada");
  }

  // ---------------------------------------------------------------- contests

  let contestForm = $state<{
    id: number | null;
    stage_id: number;
    name: string;
    description: string;
    sort_order: number;
    kind: ContestKind;
    ladder: string;
    fixed: string;
    fallback: string;
    planned: string;
    locked: boolean;
  } | null>(null);

  /**
   * Opens new contest.
   * Day 1 -> contestForm { kind: Team, ladder: "50, 40, ..." }
   */
  function newContest(stage: StageView) {
    contestForm = {
      id: null,
      stage_id: stage.id,
      name: "",
      description: "",
      sort_order: stage.contests.length + 1,
      kind: ContestKind.Team,
      ladder: "50, 40, 30, 20, 10",
      fixed: "5",
      fallback: "1",
      planned: "",
      locked: false,
    };
  }

  /**
   * Opens contest edit.
   * Relay ladder [50, 40] -> contestForm { ladder: "50, 40" }
   */
  function editContest(stage: StageView, c: ContestView) {
    contestForm = {
      id: c.id,
      stage_id: stage.id,
      name: c.name,
      description: c.description ?? "",
      sort_order: c.sort_order,
      kind: c.kind,
      ladder: c.ladder.map((l) => l.points).join(", "),
      fixed: String(c.fixed_points ?? ""),
      fallback: String(c.default_points),
      planned: c.planned_start_ms ? toLocalInput(c.planned_start_ms) : "",
      locked: c.state !== RunState.Pending,
    };
  }

  /**
   * Formats input datetime.
   * 1700000000000 -> "2023-11-14T17:13"
   */
  function toLocalInput(ms: number): string {
    const d = new Date(ms);
    const pad = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  /**
   * Submits contest form.
   * contestForm { ladder: "10, 9" } -> POST /v1/contests
   */
  function submitContest(event: SubmitEvent) {
    event.preventDefault();
    if (!contestForm) return;
    const f = contestForm;
    const kind = Number(f.kind) as ContestKind;
    const ladder = kind === ContestKind.FixedScan ? [] : parseLadder(f.ladder);
    if (ladder === null) {
      error = "Puntos: números separados por comas";
      return;
    }
    const body: ContestInput = {
      stage_id: Number(f.stage_id),
      name: f.name,
      description: orNull(f.description),
      sort_order: Number(f.sort_order) || 0,
      kind,
      ladder,
      fixed_points: kind === ContestKind.FixedScan ? intOrNull(f.fixed) : null,
      default_points: intOrNull(f.fallback) ?? 0,
      planned_start_ms: f.planned ? new Date(f.planned).getTime() : null,
    };
    void save(f.id ? `/v1/contests/${f.id}` : "/v1/contests", "ContestInput", body, "Concurso guardado");
  }
</script>

<section class="stack">
  <div class="row spread">
    <h1>Programa</h1>
    {#if canEdit}<button class="primary" onclick={newStage}>Nueva etapa</button>{/if}
  </div>
  {#if error}<p class="error">{error}</p>{/if}
  {#if message && !error}<p class="ok">{message}</p>{/if}

  {#if stageForm}
    <Modal onclose={closeForms}>
    <form class="panel" onsubmit={submitStage}>
      <h2>{stageForm.id ? "Editar etapa" : "Nueva etapa"}</h2>
      <div class="grid">
        <label>Nombre <input bind:value={stageForm.name} required /></label>
        <label>Orden <input type="number" bind:value={stageForm.sort_order} /></label>
        <label>
          Equipos
          <select bind:value={stageForm.grouping}>
            {#each Object.values(Grouping) as g (g)}
              <option value={g}>{groupingLabel[g]}</option>
            {/each}
          </select>
        </label>
        {#if Number(stageForm.grouping) === Grouping.Blocks}
          <label>Por bloque <input type="number" min="1" bind:value={stageForm.block} required /></label>
        {/if}
      </div>
      {#if error}<p class="error">{error}</p>{/if}
      <div class="row">
        <button class="primary" type="submit" disabled={busy}>Guardar</button>
        <button class="ghost" type="button" onclick={closeForms}>Cancelar</button>
      </div>
    </form>
    </Modal>
  {/if}

  {#if contestForm}
    <Modal onclose={closeForms}>
    <form class="panel" onsubmit={submitContest}>
      <h2>{contestForm.id ? "Editar concurso" : "Nuevo concurso"}</h2>
      {#if contestForm.locked}
        <p class="muted">Ya comenzó: solo nombre, descripción y orden.</p>
      {/if}
      <div class="grid">
        <label>Nombre <input bind:value={contestForm.name} required /></label>
        <label>Orden <input type="number" bind:value={contestForm.sort_order} /></label>
        <label>
          Tipo
          <select bind:value={contestForm.kind} disabled={contestForm.locked}>
            {#each Object.values(ContestKind) as k (k)}
              <option value={k}>{kindLabel[k]}</option>
            {/each}
          </select>
        </label>
        <label>Hora <input type="datetime-local" bind:value={contestForm.planned} /></label>
      </div>
      <label>Descripción <input bind:value={contestForm.description} /></label>

      {#if Number(contestForm.kind) === ContestKind.FixedScan}
        <label>
          Puntos por escaneo
          <input type="number" min="0" bind:value={contestForm.fixed} disabled={contestForm.locked} required />
        </label>
      {:else}
        <label>
          Puntos por puesto
          <input bind:value={contestForm.ladder} disabled={contestForm.locked} placeholder="10, 9, 8, 7" />
        </label>
        {#if Number(contestForm.kind) === ContestKind.RankedScan}
          <label>
            Puntos para los demás
            <input type="number" min="0" bind:value={contestForm.fallback} disabled={contestForm.locked} />
          </label>
        {/if}
      {/if}
      {#if error}<p class="error">{error}</p>{/if}
      <div class="row">
        <button class="primary" type="submit" disabled={busy}>Guardar</button>
        <button class="ghost" type="button" onclick={closeForms}>Cancelar</button>
      </div>
    </form>
    </Modal>
  {/if}

  {#each schedule?.stages ?? [] as stage (stage.id)}
    <div class="panel">
      <div class="row spread">
        <h2>{stage.name}</h2>
        {#if canEdit}
          <span class="row">
            <button class="ghost" onclick={() => editStage(stage)}>Editar</button>
            <button onclick={() => newContest(stage)}>Nuevo concurso</button>
            {#if canRemove(stage.contests.map((c) => c.state))}
              <button
                class="ghost"
                disabled={busy}
                onclick={() => remove(`/v1/stages/${stage.id}/delete`, stageQuestion(stage), "Etapa eliminada")}
                >Eliminar</button
              >
            {/if}
          </span>
        {/if}
      </div>
      <p class="muted">
        {groupingLabel[stage.grouping]}{stage.block_size ? ` de ${stage.block_size}` : ""} ·
        {stage.teams.length} equipos
      </p>
      <div class="chips">
        {#each stage.teams as team (team.id)}
          <span class="chip static">{team.name} · {team.members}</span>
        {/each}
      </div>

      <table>
        <thead>
          <tr><th>Concurso</th><th>Tipo</th><th>Puntos</th><th>Estado</th><th></th></tr>
        </thead>
        <tbody>
          {#each stage.contests as c (c.id)}
            <tr>
              <td>
                <strong>{c.name}</strong>
                {#if c.planned_start_ms}<div class="muted small">{when(c.planned_start_ms)}</div>{/if}
              </td>
              <td>{kindLabel[c.kind]}</td>
              <td class="small">
                {#if c.kind === ContestKind.FixedScan}
                  {c.fixed_points} por escaneo
                {:else}
                  {c.ladder.map((l) => `${ordinal(l.position)} ${l.points}`).join(" · ")}
                  {#if c.kind === ContestKind.RankedScan}· luego {c.default_points}{/if}
                {/if}
              </td>
              <td><span class="badge">{stateLabel[c.state]}</span></td>
              <td class="row">
                {#if canEdit}
                  <button class="ghost" onclick={() => editContest(stage, c)}>Editar</button>
                  {#if isAdmin() && c.state !== RunState.Pending}
                    <button class="ghost" disabled={busy} onclick={() => reset(c)}>Reiniciar</button>
                  {/if}
                  {#if canRemove([c.state])}
                    <button
                      class="ghost"
                      disabled={busy}
                      onclick={() => remove(`/v1/contests/${c.id}/delete`, contestQuestion(c), "Concurso eliminado")}
                      >Eliminar</button
                    >
                  {/if}
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/each}

  {#if schedule && schedule.stages.length === 0}
    <p class="muted">Sin etapas.</p>
  {/if}
</section>
