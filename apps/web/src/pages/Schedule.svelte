<script lang="ts">
  import { onMount } from "svelte";
  import { onChange } from "../lib/live";
  import { get, post } from "../lib/api";
  import { groupingLabel, intOrNull, kindLabel, orNull, ordinal, parseLadder, stateLabel, when } from "../lib/format";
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
      error = e instanceof Error ? e.message : String(e);
    }
  }
  onMount(() => {
    void load();
    return onChange(["schedule"], load);
  });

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
      error = e instanceof Error ? e.message : String(e);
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

  /** Warning added to every question about something that already gave points. */
  const TAKES_POINTS =
    "Se quitarán todos los puntos y resultados que dio, a todos los participantes. Esto no se puede deshacer.";

  /**
   * Words contest delete.
   * pending Relay -> "¿Eliminar el concurso «Relay»?"
   */
  function contestQuestion(c: ContestView): string {
    return c.state === RunState.Pending
      ? `¿Eliminar el concurso «${c.name}»?`
      : `«${c.name}» ya se jugó. ${TAKES_POINTS}\n\n¿Eliminar el concurso?`;
  }

  /**
   * Words stage delete.
   * Day 1 with 3 contests -> "¿Eliminar la etapa «Day 1» ... 3 concursos?"
   */
  function stageQuestion(stage: StageView): string {
    const base = `¿Eliminar la etapa «${stage.name}» con sus equipos y sus ${stage.contests.length} concursos?`;
    return stage.contests.every((c) => c.state === RunState.Pending)
      ? base
      : `Algunos concursos de esta etapa ya se jugaron. ${TAKES_POINTS}\n\n${base}`;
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
    const question =
      `¿Reiniciar «${c.name}»? ${TAKES_POINTS}\n\n` +
      "Quedará «Pendiente» y no empezará hasta que la inicie en «En vivo».";
    await remove(`/v1/activities/${c.activity_id}/reset`, question, `«${c.name}» quedó sin iniciar`);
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
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  // ------------------------------------------------------------------ stages

  let stageForm = $state<(StageInput & { id: number | null; block: string }) | null>(null);

  /**
   * Opens new stage.
   * 2 stages exist -> stageForm { sort_order: 3, block_size: 20 }
   */
  function newStage() {
    stageForm = {
      id: null,
      name: "",
      sort_order: (schedule?.stages.length ?? 0) + 1,
      grouping: Grouping.Blocks,
      block_size: 20,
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
      block_size: s.block_size,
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
      error = "La tabla de puntos debe ser una lista de números, por ejemplo: 10, 9, 8";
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
  <p class="muted">
    Ningún concurso empieza solo: queda «Pendiente» hasta que lo inicie en «En vivo» con «Iniciar ahora».
  </p>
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
          Cómo se forman los equipos
          <select bind:value={stageForm.grouping}>
            {#each Object.values(Grouping) as g (g)}
              <option value={g}>{groupingLabel[g]}</option>
            {/each}
          </select>
        </label>
        {#if Number(stageForm.grouping) === Grouping.Blocks}
          <label>Participantes por bloque <input type="number" min="1" bind:value={stageForm.block} required /></label>
        {/if}
      </div>
      <p class="muted small">
        Los equipos se calculan con el número de cada participante. Solo se pueden cambiar mientras
        ninguna actividad de la etapa haya comenzado.
      </p>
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
        <p class="muted">La actividad ya comenzó: solo se puede cambiar el nombre, la descripción y el orden.</p>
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
        <label>Hora prevista <input type="datetime-local" bind:value={contestForm.planned} /></label>
      </div>
      <label>Descripción <input bind:value={contestForm.description} /></label>

      {#if Number(contestForm.kind) === ContestKind.FixedScan}
        <label>
          Puntos por escaneo
          <input type="number" min="0" bind:value={contestForm.fixed} disabled={contestForm.locked} required />
        </label>
      {:else}
        <label>
          {Number(contestForm.kind) === ContestKind.Team
            ? "Puntos por puesto del equipo (1.º, 2.º, 3.º…)"
            : "Puntos por orden de llegada (1.º, 2.º, 3.º…)"}
          <input bind:value={contestForm.ladder} disabled={contestForm.locked} placeholder="10, 9, 8, 7" />
        </label>
        {#if Number(contestForm.kind) === ContestKind.RankedScan}
          <label>
            Puntos para quien llegue después de la tabla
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
            <button class="ghost" onclick={() => editStage(stage)}>Editar etapa</button>
            <button onclick={() => newContest(stage)}>Nuevo concurso</button>
            {#if canRemove(stage.contests.map((c) => c.state))}
              <button
                class="ghost"
                disabled={busy}
                onclick={() => remove(`/v1/stages/${stage.id}/delete`, stageQuestion(stage), "Etapa eliminada")}
                >Eliminar etapa</button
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
                {#if c.planned_start_ms}<div class="muted small">Previsto: {when(c.planned_start_ms)}</div>{/if}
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
    <p class="muted">Todavía no hay etapas.</p>
  {/if}
</section>
