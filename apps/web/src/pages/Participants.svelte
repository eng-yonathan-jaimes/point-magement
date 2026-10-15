<script lang="ts">
  import { onMount } from "svelte";
  import { onChange } from "../lib/live";
  import { get, getList, post } from "../lib/api";
  import { intOrNull } from "../lib/format";
  import Modal from "../lib/Modal.svelte";
  import PointsHistory from "../lib/PointsHistory.svelte";
  import { can } from "../lib/session.svelte";
  import {
    Permission,
    type Church,
    type ImportResponse,
    type Participant,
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
      [people, churches] = await Promise.all([
        getList<Participant>("Participant", "/v1/participants"),
        getList<Church>("Church", "/v1/churches"),
      ]);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }
  onMount(() => {
    void load();
    // Totals are on this list, so scans and team results change it too.
    return onChange(["participants", "churches", "scores"], load);
  });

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
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  // ------------------------------------------------------------------ import

  let importErrors = $state<string[]>([]);

  /**
   * Imports chosen file.
   * list.xlsx -> "Se importaron 120 participantes"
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
        error = "No se importó nada. Corrija estas filas y vuelva a intentarlo:";
      } else {
        message = `Se importaron ${resp.imported} participantes`;
        await load();
      }
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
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
    const link = document.createElement("a");
    link.href = URL.createObjectURL(blob);
    link.download = "plantilla-participantes.csv";
    link.click();
    URL.revokeObjectURL(link.href);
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
      error = e instanceof Error ? e.message : String(e);
    }
  }
</script>

<section class="stack">
  <div class="row spread">
    <h1>Participantes</h1>
    {#if canEdit}
      <span class="row">
        <button class="ghost" onclick={() => (showHelp = !showHelp)}>¿Cómo importar?</button>
        <label class="button">
          Importar CSV o Excel
          <input type="file" accept=".csv,.xlsx" hidden onchange={importFile} disabled={busy} />
        </label>
        <button class="primary" onclick={newPerson}>Nuevo participante</button>
      </span>
    {/if}
  </div>

  {#if showHelp}
    <div class="panel stack">
      <h2>Cómo importar participantes</h2>
      <p>
        Use un archivo de Excel (.xlsx, se lee la primera hoja) o CSV. La primera fila lleva los títulos de las
        columnas, en cualquier orden; las tildes y mayúsculas no importan.
      </p>
      <table>
        <thead><tr><th>Columna</th><th></th><th>Qué va</th></tr></thead>
        <tbody>
          <tr><td><strong>nombre</strong></td><td>obligatoria</td><td>Nombre o nombres</td></tr>
          <tr><td><strong>apellido</strong></td><td>obligatoria</td><td>Apellido o apellidos</td></tr>
          <tr>
            <td><strong>número</strong></td><td>opcional</td>
            <td>El número de la camiseta. Si queda vacío se asigna el siguiente libre.</td>
          </tr>
          <tr><td><strong>edad</strong></td><td>opcional</td><td>Solo el número</td></tr>
          <tr>
            <td><strong>iglesia</strong></td><td>opcional</td>
            <td>Nombre de la iglesia. Si no existe, se crea.</td>
          </tr>
        </tbody>
      </table>
      <p class="muted">
        Se importa todo o nada: si alguna fila tiene un error, no se guarda ninguna y se indica qué filas corregir.
        Un número que ya existe se rechaza. Hasta 5000 filas.
      </p>
      <span class="row"><button onclick={downloadTemplate}>Descargar plantilla</button></span>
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
          <input type="number" min="1" bind:value={form.number} placeholder="Siguiente disponible" />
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
      <input class="search" placeholder="Buscar por número o nombre" bind:value={search} />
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
