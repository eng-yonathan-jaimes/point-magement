<script lang="ts">
  import { onMount } from "svelte";
  import { onChange } from "../lib/live";
  import { get, getList, post } from "../lib/api";
  import { orNull, permissionLabel } from "../lib/format";
  import Modal from "../lib/Modal.svelte";
  import PasswordInput from "../lib/PasswordInput.svelte";
  import Sessions from "../lib/Sessions.svelte";
  import {
    Permission,
    Role,
    type Saved,
    type Schedule,
    type User,
    type UserInput,
  } from "../lib/types";

  let users = $state<User[]>([]);
  let schedule = $state<Schedule | null>(null);
  let error = $state("");
  let message = $state("");
  let busy = $state(false);
  /** The user whose sessions window is open. */
  let sessionsOf = $state<User | null>(null);

  /**
   * Loads users, schedule.
   * () -> users = [..], schedule = {..}
   */
  async function load() {
    try {
      [users, schedule] = await Promise.all([
        getList<User>("User", "/v1/users"),
        get<Schedule>("Schedule", "/v1/schedule"),
      ]);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }
  onMount(() => {
    void load();
    return onChange(["users", "schedule"], load);
  });

  const teamName = $derived(
    new Map(
      (schedule?.stages ?? []).flatMap((s) => s.teams.map((t) => [t.id, `${s.name}: ${t.name}`] as const)),
    ),
  );

  let form = $state<{
    id: number | null;
    username: string;
    first_name: string;
    last_name: string;
    role: Role;
    active: boolean;
    permissions: Permission[];
    password: string;
    access_code: string;
    team_ids: number[];
    has_access_code: boolean;
  } | null>(null);

  /**
   * Opens new user.
   * () -> form { role: Staff, permissions: [Scan] }
   */
  function newUser() {
    form = {
      id: null,
      username: "",
      first_name: "",
      last_name: "",
      role: Role.Staff,
      active: true,
      // Staff scan by default; everything else is granted one by one.
      permissions: [Permission.Scan],
      password: "",
      access_code: "",
      team_ids: [],
      has_access_code: false,
    };
  }

  /**
   * Opens user edit.
   * User { username: "ana" } -> form { username: "ana", .. }
   */
  function edit(u: User) {
    form = {
      id: u.id,
      username: u.username,
      first_name: u.first_name,
      last_name: u.last_name,
      role: u.role,
      active: u.active,
      permissions: [...u.permissions],
      password: "",
      access_code: "",
      team_ids: [...u.team_ids],
      has_access_code: u.has_access_code,
    };
  }

  /**
   * Toggles list item.
   * ([1, 2], 2) -> [1], ([1], 2) -> [1, 2]
   */
  function toggle<T>(list: T[], item: T): T[] {
    return list.includes(item) ? list.filter((x) => x !== item) : [...list, item];
  }

  /**
   * Saves user form.
   * form { username: "ana" } -> "Usuario guardado"
   */
  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!form) return;
    const f = form;
    const body: UserInput = {
      username: f.username,
      first_name: f.first_name,
      last_name: f.last_name,
      role: Number(f.role) as Role,
      active: f.active,
      permissions: f.permissions,
      password: orNull(f.password),
      access_code: orNull(f.access_code),
      team_ids: f.team_ids,
    };
    busy = true;
    error = "";
    try {
      await post<Saved>(f.id ? `/v1/users/${f.id}` : "/v1/users", "UserInput", body, "Saved");
      message = "Usuario guardado";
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
    <h1>Usuarios</h1>
    <button class="primary" onclick={newUser}>Nuevo usuario</button>
  </div>
  {#if error}<p class="error">{error}</p>{/if}
  {#if message && !error}<p class="ok">{message}</p>{/if}

  {#if form}
    <form class="panel" onsubmit={submit}>
      <h2>{form.id ? "Editar usuario" : "Nuevo usuario"}</h2>
      <div class="grid">
        <label>Usuario <input bind:value={form.username} autocomplete="off" required /></label>
        <label>Nombre <input bind:value={form.first_name} required /></label>
        <label>Apellido <input bind:value={form.last_name} required /></label>
        <label>
          Rol
          <select bind:value={form.role}>
            <option value={Role.Staff}>Colaborador</option>
            <option value={Role.Admin}>Administrador</option>
          </select>
        </label>
        <label>
          Contraseña {form.id ? "(dejar vacía para no cambiarla)" : ""}
          <PasswordInput bind:value={form.password} autocomplete="new-password" required={!form.id} minlength={8} />
        </label>
        <label>
          Código de acceso, 4 a 8 dígitos {form.has_access_code ? "(ya tiene uno)" : ""}
          <input inputmode="numeric" pattern={"[0-9]{4,8}"} bind:value={form.access_code} autocomplete="off" />
        </label>
        <label class="check"><input type="checkbox" bind:checked={form.active} /> Activo</label>
      </div>

      {#if Number(form.role) === Role.Staff}
        <h3>Permisos</h3>
        <div class="chips">
          {#each Object.values(Permission) as p (p)}
            <label class="check">
              <input
                type="checkbox"
                checked={form.permissions.includes(p)}
                onchange={() => form && (form.permissions = toggle(form.permissions, p))}
              />
              {permissionLabel[p]}
            </label>
          {/each}
        </div>

        <h3>Equipos que puede calificar</h3>
        {#each schedule?.stages ?? [] as stage (stage.id)}
          {#if stage.teams.length}
            <p class="muted small">{stage.name}</p>
            <div class="chips">
              {#each stage.teams as team (team.id)}
                <label class="check">
                  <input
                    type="checkbox"
                    checked={form.team_ids.includes(team.id)}
                    onchange={() => form && (form.team_ids = toggle(form.team_ids, team.id))}
                  />
                  {team.name}
                </label>
              {/each}
            </div>
          {/if}
        {/each}
      {/if}

      <div class="row">
        <button class="primary" type="submit" disabled={busy}>Guardar</button>
        <button class="ghost" type="button" onclick={() => (form = null)}>Cancelar</button>
      </div>
    </form>
  {/if}

  <div class="panel scroll">
    <table>
      <thead>
        <tr><th>Nombre</th><th>Usuario</th><th>Rol</th><th>Permisos</th><th>Equipos</th><th></th></tr>
      </thead>
      <tbody>
        {#each users as u (u.id)}
          <tr class:inactive={!u.active}>
            <td>{u.first_name} {u.last_name}{#if !u.active} <span class="muted small">(inactivo)</span>{/if}</td>
            <td>{u.username}</td>
            <td>{u.role === Role.Admin ? "Administrador" : "Colaborador"}</td>
            <td class="small">
              {u.role === Role.Admin ? "Todos" : u.permissions.map((p) => permissionLabel[p]).join(", ")}
            </td>
            <td class="small">{u.team_ids.map((id) => teamName.get(id) ?? id).join(", ")}</td>
            <td class="row">
              <button class="ghost" onclick={() => edit(u)}>Editar</button>
              <button class="ghost" onclick={() => (sessionsOf = u)}>Sesiones</button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>

  {#if sessionsOf}
    <Modal onclose={() => (sessionsOf = null)}>
      <Sessions user={sessionsOf} onclose={() => (sessionsOf = null)} />
    </Modal>
  {/if}
</section>
