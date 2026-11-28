<script lang="ts">
  import { liveLoad } from "../lib/live";
  import { get, getList, post, saveBlob } from "../lib/api";
  import { intOrNull, errorText } from "../lib/format";
  import Modal from "../lib/Modal.svelte";
  import PointsHistory from "../lib/PointsHistory.svelte";
  import { can, isAdmin } from "../lib/session.svelte";
  import {
    Permission,
    type Church,
    type ImportResponse,
    type Participant,
    type ParticipantDeleted,
    type ParticipantInput,
    type Saved,
    type TagResponse,
  } from "../lib/types";

  let people = $state<Participant[]>([]);
  let churches = $state<Church[]>([]);
  let search = $state("");
  let error = $state("");
  let message = $state("");
  let busy = $state(false);

  const canEdit = $derived(can(Permission.RegisterParticipants));
  const churchName = $derived(new Map(churches.map((c) => [c.id, c.name])));

  const shown = $derived.by(() => {
    const q = search.trim().toLowerCase();
    if (!q) return people;
    return people.filter(
      (p) =>
        String(p.number) === q ||
        `${p.first_name} ${p.last_name}`.toLowerCase().includes(q),
    );
  });

  /**
   * Loads participants, churches.
   * () -> people = [..], churches = [..]
   */
  async function load() {
    try {
      people = await getList<Participant>("Participant", "/v1/participants");
    } catch (e) {
      error = errorText(e);
    }
  }
  async function loadChurches() {
    try {
      churches = await getList<Church>("Church", "/v1/churches");
    } catch (e) {
      error = errorText(e);
    }
  }
  // Totals are on this list, so scans and team results change it too. A
  // church change also sends "participants" (server events.rs).
  liveLoad(["participants", "scores"], load);
  liveLoad(["churches"], loadChurches);

  // -------------------------------------------------------------------- form

  let form = $state<{
    id: number | null;
    number: string;
    first_name: string;
    last_name: string;
    age: string;
    church_id: string;
    active: boolean;
  } | null>(null);

  /**
   * Opens empty form.
   * () -> form { id: null, number: "", .. }
   */
  function newPerson() {
    form = { id: null, number: "", first_name: "", last_name: "", age: "", church_id: "", active: true };
  }

  /**
   * Opens edit form.
   * Participant { number: 17 } -> form { number: "17", .. }
   */
  function edit(p: Participant) {
    form = {
      id: p.id,
      number: String(p.number),
      first_name: p.first_name,
      last_name: p.last_name,
      age: p.age == null ? "" : String(p.age),
      church_id: p.church_id == null ? "" : String(p.church_id),
      active: p.active,
    };
  }

  /**
   * Saves participant form.
   * form { first_name: "Ana" } -> "Participante registrado"
   */
  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!form) return;
    const body: ParticipantInput = {
      number: intOrNull(form.number),
      first_name: form.first_name,
      last_name: form.last_name,
      age: intOrNull(form.age),
      church_id: intOrNull(form.church_id),
      active: form.active,
    };
    busy = true;
    error = "";
    try {
      const path = form.id ? `/v1/participants/${form.id}` : "/v1/participants";
      await post<Saved>(path, "ParticipantInput", body, "Saved");
      message = form.id ? "Participante actualizado" : "Participante registrado";
      form = null;
      await load();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  // ------------------------------------------------------------------ delete

  /**
   * Deletes a participant with no points; the last number takes their place.
   * #5 Ana -> "#143 Daniela Chaparro ahora es #5: reimprima su carnet."
   */
  async function remove(p: Participant) {
    const last = people.reduce((max, q) => (q.number > max.number ? q : max), p);
    const moves =
      last.id !== p.id
        ? `

#${last.number} ${last.first_name} ${last.last_name} pasará a ser #${p.number}: ` +
          "su chip y su QR siguen sirviendo, pero hay que reimprimir su carnet y puede cambiar de equipo."
        : "";
    if (!confirm(`¿Eliminar a #${p.number} ${p.first_name} ${p.last_name}? No se puede deshacer.${moves}`)) return;
    busy = true;
    error = "";
    message = "";
    try {
      const r = await post<ParticipantDeleted>(`/v1/participants/${p.id}/delete`, null, null, "ParticipantDeleted");
      message =
        r.moved_name && r.moved_from !== null
          ? `Eliminado. #${r.moved_from} ${r.moved_name} ahora es #${r.number}: reimprima su carnet.`
          : `Eliminado. El #${r.number} era el último número.`;
      await load();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  // ------------------------------------------------------------------ import

  let importErrors = $state<string[]>([]);

  /**
   * Imports chosen file.
   * list.xlsx -> "120 importados"
   */
  async function importFile(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = "";
    if (!file) return;
    busy = true;
    error = "";
    importErrors = [];
    try {
      const resp = await post<ImportResponse>(
        "/v1/participants/import",
        "ImportRequest",
        { file_name: file.name, bytes: new Uint8Array(await file.arrayBuffer()) },
        "ImportResponse",
      );
      if (resp.errors.length > 0) {
        importErrors = resp.errors;
        error = "No se importó nada. Corrija:";
      } else {
        message = `${resp.imported} importados`;
        await load();
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  /**
   * Downloads import template.
   * click -> plantilla-participantes.csv
   */
  function downloadTemplate() {
    const rows = [
      "número;nombre;apellido;edad;iglesia",
      "1;Ana;Gómez;12;Iglesia Central",
      ";Juan;Pérez;;Iglesia Central",
    ];
    const blob = new Blob(["﻿" + rows.join("\r\n") + "\r\n"], { type: "text/csv;charset=utf-8" });
    saveBlob(blob, "plantilla-participantes.csv");
  }

  let showHelp = $state(false);

  // -------------------------------------------------------------------- QR

  let tag = $state<{ tag: TagResponse; image: string } | null>(null);

  /** The participant whose points history is open. */
  let historyOf = $state<Participant | null>(null);

  /**
   * Shows participant QR.
   * Participant 17 -> QR image dialog
   */
  async function showQr(p: Participant) {
    try {
      const t = await get<TagResponse>("TagResponse", `/v1/participants/${p.id}/tag`);
      // Loaded on demand, so the public leaderboard never downloads it.
      const { default: QRCode } = await import("qrcode");
      const image = await QRCode.toDataURL(t.qr_text, { margin: 1, width: 320 });
      tag = { tag: t, image };
    } catch (e) {
      error = errorText(e);
    }
  }
</script>

<section class="stack">
  <div class="row spread">
    <h1>Participantes</h1>
    {#if canEdit}
      <span class="row">
        <button class="ghost" onclick={() => (showHelp = !showHelp)}>Ayuda</button>
        <label class="button">
          Importar
          <input type="file" accept=".csv,.xlsx" hidden onchange={importFile} disabled={busy} />
        </label>
        <button class="primary" onclick={newPerson}>Nuevo</button>
      </span>
    {/if}
  </div>

  {#if showHelp}
    <div class="panel stack">
      <h2>Importar</h2>
      <p>Excel (.xlsx) o CSV. Primera fila: <strong>nombre</strong>, <strong>apellido</strong> y, si quiere,
        <strong>número</strong>, <strong>edad</strong>, <strong>iglesia</strong>.</p>
      <p class="muted">Todo o nada: si una fila falla, no se guarda ninguna. Máx. 5000 filas.</p>
      <span class="row"><button onclick={downloadTemplate}>Plantilla</button></span>
    </div>
  {/if}

  {#if error}
    <div class="error">
      <p>{error}</p>
      {#if importErrors.length}
        <ul>{#each importErrors as e (e)}<li>{e}</li>{/each}</ul>
      {/if}
    </div>
  {/if}
  {#if message && !error}<p class="ok">{message}</p>{/if}

  {#if form}
    <form class="panel" onsubmit={submit}>
      <h2>{form.id ? "Editar participante" : "Nuevo participante"}</h2>
      <div class="grid">
        <label>
          Número
          <input type="number" min="1" bind:value={form.number} placeholder="Auto" />
        </label>
        <label>Nombre <input bind:value={form.first_name} required /></label>
        <label>Apellido <input bind:value={form.last_name} required /></label>
        <label>Edad <input type="number" min="0" max="120" bind:value={form.age} /></label>
        <label>
          Iglesia
          <select bind:value={form.church_id}>
            <option value="">Sin iglesia</option>
            {#each churches as c (c.id)}<option value={String(c.id)}>{c.name}</option>{/each}
          </select>
        </label>
        <label class="check"><input type="checkbox" bind:checked={form.active} /> Activo</label>
      </div>
      <div class="row">
        <button class="primary" type="submit" disabled={busy}>Guardar</button>
        <button class="ghost" type="button" onclick={() => (form = null)}>Cancelar</button>
      </div>
    </form>
  {/if}

  <div class="panel">
    <div class="row spread">
      <input class="search" placeholder="Buscar" bind:value={search} />
      <span class="muted">{shown.length} de {people.length}</span>
    </div>
    <div class="scroll">
      <table>
        <thead>
          <tr><th>#</th><th>Nombre</th><th>Edad</th><th>Iglesia</th><th>Puntos</th><th></th></tr>
        </thead>
        <tbody>
          {#each shown as p (p.id)}
            <tr class:inactive={!p.active}>
              <td>{p.number}</td>
              <td>{p.first_name} {p.last_name}{#if !p.active} <span class="muted small">(inactivo)</span>{/if}</td>
              <td>{p.age ?? ""}</td>
              <td>{p.church_id ? (churchName.get(p.church_id) ?? "") : ""}</td>
              <td class="num">{p.total}</td>
              <td class="row">
                <button class="ghost" onclick={() => (historyOf = p)}>Puntos</button>
                {#if canEdit}
                  <button class="ghost" onclick={() => edit(p)}>Editar</button>
                  <button class="ghost" onclick={() => showQr(p)}>QR</button>
                {/if}
                {#if isAdmin() && p.total === 0}
                  <button class="ghost" onclick={() => remove(p)} disabled={busy}>Eliminar</button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  </div>

  {#if historyOf}
    <Modal onclose={() => (historyOf = null)}>
      <PointsHistory person={historyOf} onclose={() => (historyOf = null)} />
    </Modal>
  {/if}

  {#if tag}
    <div class="overlay">
      <div class="panel dialog printable" role="dialog" aria-modal="true" aria-label="Código QR">
        <p class="big">#{tag.tag.number} · {tag.tag.name}</p>
        <img src={tag.image} alt={`Código QR de ${tag.tag.name}`} />
        <div class="row no-print">
          <button class="primary" onclick={() => window.print()}>Imprimir</button>
          <button class="ghost" onclick={() => (tag = null)}>Cerrar</button>
        </div>
      </div>
    </div>
  {/if}
</section>
