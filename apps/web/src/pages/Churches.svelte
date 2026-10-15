<script lang="ts">
  import { onMount } from "svelte";
  import { onChange } from "../lib/live";
  import { getList, post } from "../lib/api";
  import { orNull } from "../lib/format";
  import type { Church, Saved } from "../lib/types";

  let churches = $state<Church[]>([]);
  let form = $state<{ id: number | null; name: string; address: string } | null>(null);
  let error = $state("");
  let busy = $state(false);

  /**
   * Loads church list.
   * GET /v1/churches -> churches = [{ name: "Central" }, ..]
   */
  async function load() {
    try {
      churches = await getList<Church>("Church", "/v1/churches");
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }
  onMount(() => {
    void load();
    return onChange(["churches"], load);
  });

  /**
   * Saves church form.
   * { name: "Central", address: "" } -> saved, list reloaded
   */
  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!form) return;
    busy = true;
    error = "";
    try {
      const path = form.id ? `/v1/churches/${form.id}` : "/v1/churches";
      await post<Saved>(path, "ChurchInput", { name: form.name, address: orNull(form.address) }, "Saved");
      form = null;
      await load();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<section class="stack">
  <div class="row spread">
    <h1>Iglesias</h1>
    <button class="primary" onclick={() => (form = { id: null, name: "", address: "" })}>Nueva iglesia</button>
  </div>
  {#if error}<p class="error">{error}</p>{/if}

  {#if form}
    <form class="panel" onsubmit={submit}>
      <div class="grid">
        <label>Nombre <input bind:value={form.name} required /></label>
        <label>Dirección <input bind:value={form.address} /></label>
      </div>
      <div class="row">
        <button class="primary" type="submit" disabled={busy}>Guardar</button>
        <button class="ghost" type="button" onclick={() => (form = null)}>Cancelar</button>
      </div>
    </form>
  {/if}

  <div class="panel">
    <ul class="list">
      {#each churches as c (c.id)}
        <li class="row spread">
          <span><strong>{c.name}</strong> <span class="muted small">{c.address ?? ""}</span></span>
          <button class="ghost" onclick={() => (form = { id: c.id, name: c.name, address: c.address ?? "" })}>
            Editar
          </button>
        </li>
      {/each}
    </ul>
    {#if churches.length === 0}<p class="muted">Todavía no hay iglesias.</p>{/if}
  </div>
</section>
