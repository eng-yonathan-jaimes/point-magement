<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { ApiError, get, newRequestId, post } from "../lib/api";
  import { awardMessage, clock, controlMessage, kindLabel, ordinal } from "../lib/format";
  import { onChange } from "../lib/live";
  import { can, isAdmin } from "../lib/session.svelte";
  import {
    ActivityKind,
    AwardStatus,
    ContestKind,
    ControlStatus,
    Permission,
    RunState,
    type ContestView,
    type ControlResponse,
    type Saved,
    type Schedule,
    type TeamAwardResponse,
    type TeamBoard,
    type TeamCard,
  } from "../lib/types";

  /**
   * Changes arrive live (lib/live.ts); this slow poll is only a safety net
   * in case a network in between holds the stream back.
   */
  const SAFETY_REFRESH_MS = 30_000;

  let schedule = $state<Schedule | null>(null);
  let board = $state<TeamBoard | null>(null);
  /** An ended team activity the admin opened to fix a missed result. */
  let reviewing = $state<number | null>(null);
  let message = $state("");
  let error = $state("");
  let busy = $state(false);

  const canControl = $derived(can(Permission.ManageSchedule));

  /** Every contest, in the order the event runs them. */
  const ordered = $derived(
    (schedule?.stages ?? []).flatMap((s) => s.contests.map((c) => ({ stage: s.name, contest: c }))),
  );
  const running = $derived(ordered.find((o) => o.contest.state === RunState.Running) ?? null);
  const next = $derived(ordered.find((o) => o.contest.state === RunState.Pending) ?? null);
  const done = $derived(ordered.filter((o) => o.contest.state === RunState.Ended).length);

  /** Ticks so "hace 12 min" stays current between refreshes. */
  let now = $state(Date.now());

  /**
   * Describes elapsed time.
   * 12 minutes ago -> "hace 12 min"
   */
  function elapsed(since: number | null): string {
    if (since == null) return "";
    const mins = Math.max(0, Math.floor((now - since) / 60_000));
    if (mins < 1) return "hace un momento";
    if (mins < 60) return `hace ${mins} min`;
    return `hace ${Math.floor(mins / 60)} h ${mins % 60} min`;
  }

  /**
   * Picks timeline time.
   * pending contest planned 15:00 -> "3:00 p. m."
   */
  function timeOf(c: ContestView): string {
    if (c.state === RunState.Pending) return clock(c.planned_start_ms);
    return clock(c.started_at_ms);
  }

  /**
   * Checks stage finished.
   * [Ended, Ended] -> true, [Ended, Pending] -> false
   */
  const stageDone = (contests: ContestView[]) =>
    contests.length > 0 && contests.every((c) => c.state === RunState.Ended);

  /**
   * Reloads schedule, board.
   * () -> schedule and team board updated
   */
  async function refresh() {
    try {
      schedule = await get<Schedule>("Schedule", "/v1/schedule");
      const path = reviewing ? `/v1/teams/board?activity_id=${reviewing}` : "/v1/teams/board";
      board = await get<TeamBoard>("TeamBoard", path);
      error = "";
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  let timer: ReturnType<typeof setInterval> | undefined;
  let tick: ReturnType<typeof setInterval> | undefined;
  onMount(() => {
    void refresh();
    timer = setInterval(() => void refresh(), SAFETY_REFRESH_MS);
    tick = setInterval(() => (now = Date.now()), 30_000);
    return onChange(["schedule", "activity", "teams"], refresh);
  });
  onDestroy(() => {
    clearInterval(timer);
    clearInterval(tick);
  });

  /**
   * Starts or ends.
   * (Relay, "start") -> Relay running
   */
  async function control(contest: ContestView, action: "start" | "end") {
    const question =
      action === "start"
        ? `¿Iniciar ahora "${contest.name}"?`
        : `¿Terminar ahora "${contest.name}"? Los escaneos posteriores no contarán.`;
    if (!confirm(question)) return;
    busy = true;
    try {
      const resp = await post<ControlResponse>(
        `/v1/activities/${contest.activity_id}/${action}`,
        null,
        null,
        "ControlResponse",
      );
      message = controlMessage[resp.status];
      if (resp.status !== ControlStatus.Ok) error = message;
      reviewing = null;
      await refresh();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  /**
   * Resets a contest.
   * Relay (ended) -> Relay pending, points removed
   */
  async function reset(contest: ContestView) {
    const question =
      `¿Reiniciar «${contest.name}»? Se quitarán todos los puntos y resultados que dio, ` +
      "a todos los participantes. Esto no se puede deshacer.\n\n" +
      "Quedará «Pendiente» hasta que la inicie de nuevo.";
    if (!confirm(question)) return;
    busy = true;
    try {
      await post<Saved>(`/v1/activities/${contest.activity_id}/reset`, null, null, "Saved");
      message = `«${contest.name}» quedó sin iniciar`;
      error = "";
      reviewing = null;
      await refresh();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  /**
   * Opens ended activity.
   * Relay (ended) -> team board for Relay
   */
  async function review(contest: ContestView) {
    reviewing = contest.activity_id;
    await refresh();
  }

  /**
   * Closes ended activity.
   * reviewing Relay -> back to running activity
   */
  async function stopReview() {
    reviewing = null;
    await refresh();
  }

  // ------------------------------------------------------------ team results

  /** The result being prepared, before the confirmation step. */
  let draft = $state<{ team: TeamCard; position: number | null; points: number | null } | null>(
    null,
  );
  /** The team whose "Otro valor" box is open, and what is typed in it. */
  let typingFor = $state<number | null>(null);
  let typed = $state("");

  /** Which teams already hold each place, for the points table at the top. */
  const holders = $derived.by(() => {
    const byPlace = new Map<number, string[]>();
    for (const t of board?.teams ?? []) {
      const place = t.award?.position;
      if (place != null) byPlace.set(place, [...(byPlace.get(place) ?? []), t.name]);
    }
    return byPlace;
  });
  const awarded = $derived((board?.teams ?? []).filter((t) => t.award).length);

  /**
   * Computes draft points.
   * { position: 1 } with ladder 1st=50 -> 50
   */
  function pointsOf(d: NonNullable<typeof draft>): number {
    if (d.points != null) return d.points;
    return board?.ladder.find((l) => l.position === d.position)?.points ?? 0;
  }

  /**
   * Drafts position result.
   * (Team A, 1) -> draft { position: 1 }
   */
  function choosePosition(team: TeamCard, position: number) {
    draft = { team, position, points: null };
  }

  /**
   * Drafts typed points.
   * (Team A, typed "25") -> draft { points: 25 }
   */
  function chooseTyped(team: TeamCard) {
    const n = Number(typed);
    if (typed.trim() === "" || !Number.isInteger(n) || n < 0) {
      error = "Escriba un número entero de puntos, cero o más";
      return;
    }
    error = "";
    typingFor = null;
    draft = { team, position: null, points: n };
  }

  /**
   * Saves team result.
   * draft { Team A, 1st } -> "Resultado guardado"
   */
  async function saveDraft() {
    if (!draft || !board?.activity) return;
    busy = true;
    try {
      const resp = await post<TeamAwardResponse>(
        "/v1/team-awards",
        "TeamAwardRequest",
        {
          client_request_id: newRequestId(),
          activity_id: board.activity.id,
          team_id: draft.team.team_id,
          position: draft.position,
          points: draft.points,
        },
        "TeamAwardResponse",
      );
      const ok = resp.status === AwardStatus.Ok || resp.status === AwardStatus.AlreadyProcessed;
      message = ok ? awardMessage[resp.status] : "";
      error = ok ? "" : awardMessage[resp.status];
      draft = null;
      await refresh();
    } catch (e) {
      error = e instanceof ApiError ? e.message : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<section class="stack">
  {#if error}<p class="error">{error}</p>{/if}
  {#if message && !error}<p class="ok">{message}</p>{/if}

  <!-- What is happening and what comes next, each with its one action. -->
  <div class="hero">
    <div class="panel now" class:idle={!running}>
      <p class="label">{#if running}<span class="live-dot"></span>{/if}Ahora</p>
      {#if running}
        <p class="title">{running.contest.name}</p>
        <p class="muted">{running.stage} · {kindLabel[running.contest.kind]}</p>
        <p class="muted small">
          Empezó a las {clock(running.contest.started_at_ms)} · {elapsed(running.contest.started_at_ms)}
        </p>
        {#if canControl}
          <button class="danger" disabled={busy} onclick={() => control(running.contest, "end")}>
            Terminar ahora
          </button>
        {/if}
      {:else}
        <p class="title muted">Nada en curso</p>
        <p class="muted small">Los teléfonos esperan hasta que inicie una actividad.</p>
      {/if}
    </div>

    <div class="panel">
      <p class="label">Siguiente</p>
      {#if next}
        <p class="title">{next.contest.name}</p>
        <p class="muted">{next.stage} · {kindLabel[next.contest.kind]}</p>
        {#if next.contest.planned_start_ms}
          <p class="muted small">Prevista para las {clock(next.contest.planned_start_ms)}</p>
        {/if}
        {#if canControl}
          {#if running}
            <p class="muted small">Termine primero la actividad en curso.</p>
          {:else}
            <button class="primary" disabled={busy} onclick={() => control(next.contest, "start")}>
              Iniciar ahora
            </button>
          {/if}
        {/if}
      {:else}
        <p class="title muted">{ordered.length ? "No quedan actividades" : "Sin actividades"}</p>
        {#if !ordered.length}<p class="muted small">Créelas en «Programa».</p>{/if}
      {/if}
    </div>
  </div>

  {#if ordered.length}
    <div class="progress-row">
      <div class="progress" role="progressbar" aria-valuemin="0" aria-valuemax={ordered.length} aria-valuenow={done}>
        <span style:width="{(done / ordered.length) * 100}%"></span>
      </div>
      <span class="muted small">{done} de {ordered.length} actividades terminadas</span>
    </div>
  {/if}

  {#if board?.activity}
    <div class="panel">
      <div class="row spread">
        <div>
          <h2>Resultados por equipo · {board.activity.name}</h2>
          <p class="muted small">
            Elija el puesto en que quedó cada equipo. Cada integrante recibe los puntos de ese puesto.
          </p>
        </div>
        {#if reviewing}
          <button class="ghost" onclick={stopReview}>Cerrar corrección</button>
        {/if}
      </div>

      {#if board.teams.length === 0}
        <p class="muted">No tiene equipos asignados en esta etapa.</p>
      {:else}
        <!-- The points table once, which also shows who already holds each place. -->
        <div class="legend">
          <span class="muted small">Puntos por puesto</span>
          {#each board.ladder as step (step.position)}
            {@const holder = holders.get(step.position)}
            <span class="step" class:filled={holder}>
              <strong>{ordinal(step.position)}</strong>
              {step.points} pts{#if holder}<span class="holder"> · {holder.join(", ")}</span>{/if}
            </span>
          {/each}
          <span class="muted small count">{awarded} de {board.teams.length} equipos con resultado</span>
        </div>

        <ul class="teams">
          {#each board.teams as team (team.team_id)}
            <li class="team" class:done={team.award}>
              <div class="team-name">
                <strong>Equipo {team.name}</strong>
                <span class="muted small">{team.members} integrantes</span>
              </div>
              {#if team.award}
                <div class="team-result">
                  <span class="ok">
                    ✓ {team.award.position ? `${ordinal(team.award.position)} puesto · ` : ""}{team.award.points}
                    puntos a cada uno
                  </span>
                  <span class="muted small">{team.award.by}, {clock(team.award.at_ms)}</span>
                </div>
              {:else if typingFor === team.team_id}
                <div class="team-pick">
                  <input
                    class="narrow"
                    type="number"
                    min="0"
                    placeholder="Puntos"
                    aria-label="Puntos por integrante"
                    bind:value={typed}
                    onkeydown={(e) => e.key === "Enter" && chooseTyped(team)}
                  />
                  <span class="muted small">por integrante</span>
                  <button class="primary" onclick={() => chooseTyped(team)}>Siguiente</button>
                  <button class="ghost" onclick={() => (typingFor = null)}>Cancelar</button>
                </div>
              {:else}
                <div class="team-pick" role="group" aria-label={`Puesto del equipo ${team.name}`}>
                  {#each board.ladder as step (step.position)}
                    {@const holder = holders.get(step.position)}
                    <button
                      class="place"
                      class:taken={holder}
                      title={holder ? `${step.points} puntos · ya lo tiene ${holder.join(", ")}` : `${step.points} puntos`}
                      onclick={() => choosePosition(team, step.position)}
                    >
                      {ordinal(step.position)}
                    </button>
                  {/each}
                  <button
                    class="ghost"
                    onclick={() => {
                      typingFor = team.team_id;
                      typed = "";
                    }}>Otro valor</button
                  >
                </div>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}

  {#if draft}
    <div class="overlay">
      <div class="panel dialog" role="dialog" aria-modal="true" aria-label="Confirmar resultado">
        <h2>¿Confirmar resultado?</h2>
        <p class="big">
          Equipo {draft.team.name}{#if draft.position}: {ordinal(draft.position)} puesto{/if}
        </p>
        <p>
          {pointsOf(draft)} puntos para cada uno de sus {draft.team.members} integrantes.
        </p>
        <div class="row">
          <button class="primary" disabled={busy} onclick={saveDraft}>Confirmar</button>
          <button class="ghost" onclick={() => (draft = null)}>Cancelar</button>
        </div>
      </div>
    </div>
  {/if}

  <div class="panel">
    <h2>Programa del evento</h2>
    {#each schedule?.stages ?? [] as stage (stage.id)}
      {@const ended = stage.contests.filter((c) => c.state === RunState.Ended).length}
      <!-- A finished stage folds away, so the part still to come stays in view. -->
      <details class="stage" open={!stageDone(stage.contests)}>
        <summary>
          <span class="stage-name">{stage.name}</span>
          <span class="muted small">
            {#if stageDone(stage.contests)}Terminada{:else}{ended} de {stage.contests.length} terminadas{/if}
          </span>
        </summary>
        {#if stage.contests.length === 0}<p class="muted small">Sin concursos.</p>{/if}
        <ol class="timeline">
          {#each stage.contests as contest (contest.id)}
            {@const isNext = next?.contest.id === contest.id}
            <li
              class="item"
              class:ended={contest.state === RunState.Ended}
              class:running={contest.state === RunState.Running}
              class:next={isNext}
            >
              <span class="time">{timeOf(contest)}</span>
              <span class="rail"><span class="dot">{#if contest.state === RunState.Ended}✓{/if}</span></span>
              <div class="body">
                <p class="name">
                  {contest.name}
                  {#if contest.state === RunState.Running}<span class="tag tag-live">En curso</span>{/if}
                  {#if isNext}<span class="tag">Siguiente</span>{/if}
                </p>
                <p class="muted small">
                  {kindLabel[contest.kind]}
                  {#if contest.state === RunState.Ended}
                    · terminó a las {clock(contest.ended_at_ms)}
                  {:else if contest.state === RunState.Running}
                    · {elapsed(contest.started_at_ms)}
                  {:else if contest.planned_start_ms}
                    · prevista
                  {/if}
                </p>
              </div>
              <div class="actions">
                {#if canControl && contest.state === RunState.Pending && !running}
                  <button class:primary={isNext} disabled={busy} onclick={() => control(contest, "start")}>
                    Iniciar
                  </button>
                {/if}
                {#if isAdmin() && contest.state === RunState.Ended && contest.kind === ContestKind.Team}
                  <button class="ghost" onclick={() => review(contest)}>Corregir resultados</button>
                {/if}
                {#if isAdmin() && contest.state !== RunState.Pending}
                  <button class="ghost" disabled={busy} onclick={() => reset(contest)}>Reiniciar</button>
                {/if}
              </div>
            </li>
          {/each}
        </ol>
      </details>
    {/each}
    {#if schedule && schedule.stages.length === 0}
      <p class="muted">Todavía no hay etapas. Créelas en «Programa».</p>
    {/if}
  </div>

  {#if running && running.contest.kind !== ContestKind.Team && board && !board.activity}
    <p class="muted small">
      Los colaboradores registran esta actividad escaneando con el teléfono.
      {#if schedule?.current?.kind === ActivityKind.Scan}Los puntos aparecen en la tabla pública.{/if}
    </p>
  {/if}
</section>

<style>
  /* ------------------------------------------------------ now and next */

  .hero { display: grid; grid-template-columns: repeat(auto-fit, minmax(280px, 1fr)); gap: 16px; }
  .hero .panel { display: flex; flex-direction: column; gap: 4px; align-items: flex-start; }
  .hero button { margin-top: 10px; }
  .now { border-color: var(--accent); box-shadow: inset 4px 0 0 var(--accent); }
  .now.idle { border-color: var(--line); box-shadow: none; }
  .label {
    display: flex; align-items: center; gap: 8px;
    font-size: 12px; font-weight: 700; letter-spacing: 0.08em; text-transform: uppercase;
    color: var(--muted);
  }
  .now:not(.idle) .label { color: var(--accent); }
  .title { font-size: 22px; font-weight: 700; line-height: 1.25; margin: 2px 0; }
  .live-dot { width: 10px; height: 10px; border-radius: 50%; background: var(--accent); animation: pulse 1.6s infinite; }

  .progress-row { display: flex; align-items: center; gap: 12px; }
  .progress { flex: 1; height: 8px; background: var(--line); border-radius: 999px; overflow: hidden; }
  .progress span { display: block; height: 100%; background: var(--ok); transition: width 0.4s; }

  /* ------------------------------------------------------- team results */

  .legend {
    display: flex; flex-wrap: wrap; align-items: center; gap: 8px;
    margin-top: 12px; padding-bottom: 12px; border-bottom: 1px solid var(--line);
  }
  .step { padding: 4px 12px; border-radius: 999px; border: 1px solid var(--line); font-size: 13px; }
  .step.filled { border-color: var(--ok); }
  .holder { color: var(--ok); }
  .count { margin-left: auto; }

  .teams { list-style: none; margin: 0; padding: 0; }
  .team {
    display: grid; grid-template-columns: minmax(170px, 230px) 1fr; align-items: center;
    gap: 8px 20px; padding: 12px 0; border-bottom: 1px solid var(--line);
  }
  .team:last-child { border-bottom: none; }
  .team-name { display: flex; flex-direction: column; }
  .team-result { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 12px; }
  .team-pick { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .place { min-width: 56px; font-weight: 600; font-size: 15px; }
  .place:hover { background: var(--accent); color: var(--bg); border-color: var(--accent); }
  /* Ties are allowed, so a held place stays clickable, only quieter. */
  .place.taken { opacity: 0.6; }

  @media (max-width: 640px) {
    .team { grid-template-columns: 1fr; }
    .count { margin-left: 0; width: 100%; }
  }

  /* ----------------------------------------------------------- timeline */

  .stage { border-top: 1px solid var(--line); padding: 4px 0; }
  .stage:first-of-type { border-top: none; }
  .stage summary {
    display: flex; align-items: baseline; gap: 12px; cursor: pointer;
    padding: 10px 0; list-style-position: outside;
  }
  .stage-name { font-weight: 700; text-transform: uppercase; letter-spacing: 0.06em; font-size: 13px; }

  .timeline { list-style: none; margin: 0 0 8px; padding: 0; }
  .item { display: grid; grid-template-columns: 84px 20px 1fr auto; column-gap: 12px; }
  .time {
    text-align: right; padding-top: 9px;
    font-size: 13px; color: var(--muted); font-variant-numeric: tabular-nums;
  }
  .rail { position: relative; display: flex; justify-content: center; }
  .rail::before { content: ""; position: absolute; top: 0; bottom: 0; width: 2px; background: var(--line); }
  .item:first-child .rail::before { top: 12px; }
  .item:last-child .rail::before { bottom: calc(100% - 12px); }
  .dot {
    position: relative; margin-top: 5px; width: 16px; height: 16px; border-radius: 50%;
    border: 2px solid var(--muted); background: var(--panel);
    display: grid; place-items: center; font-size: 10px; font-weight: 700; color: var(--bg);
  }
  .ended .dot { background: var(--ok); border-color: var(--ok); }
  .running .dot { background: var(--accent); border-color: var(--accent); animation: pulse 1.6s infinite; }
  .next .dot { border-color: var(--accent); }

  .body { padding: 4px 0 14px; min-width: 0; }
  .name { font-weight: 600; margin: 0; display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .ended .name { color: var(--muted); font-weight: 500; }
  .running .name { font-size: 17px; }
  .tag {
    font-size: 11px; font-weight: 700; letter-spacing: 0.06em; text-transform: uppercase;
    padding: 1px 8px; border-radius: 999px; border: 1px solid var(--accent); color: var(--accent);
  }
  .tag-live { background: var(--accent); color: var(--bg); }

  .actions { display: flex; gap: 6px; align-items: flex-start; padding-top: 2px; }
  .actions button { padding: 4px 10px; font-size: 13px; }

  @media (max-width: 640px) {
    .item { grid-template-columns: 58px 20px 1fr; }
    .actions { grid-column: 3; padding: 0 0 12px; flex-wrap: wrap; }
    .body { padding-bottom: 6px; }
  }

  @keyframes pulse {
    0% { box-shadow: 0 0 0 0 rgb(245 197 66 / 0.6); }
    70% { box-shadow: 0 0 0 8px rgb(245 197 66 / 0); }
    100% { box-shadow: 0 0 0 0 rgb(245 197 66 / 0); }
  }
  @media (prefers-reduced-motion: reduce) {
    .running .dot, .live-dot { animation: none; }
  }
</style>
