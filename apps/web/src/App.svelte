<script lang="ts">
  import { onMount } from "svelte";
  import { router, routes } from "./lib/router.svelte";
  import { onChange } from "./lib/live";
  import { can, isAdmin, logout, refreshMe, restore, session } from "./lib/session.svelte";
  import { Permission } from "./lib/types";
  import Churches from "./pages/Churches.svelte";
  import History from "./pages/History.svelte";
  import Leaderboard from "./pages/Leaderboard.svelte";
  import Live from "./pages/Live.svelte";
  import Login from "./pages/Login.svelte";
  import Participants from "./pages/Participants.svelte";
  import Registrations from "./pages/Registrations.svelte";
  import Reports from "./pages/Reports.svelte";
  import Schedule from "./pages/Schedule.svelte";
  import Users from "./pages/Users.svelte";

  onMount(() => {
    void restore();
    // The menu follows this user's permissions as an admin changes them.
    return onChange(["users"], refreshMe);
  });

  const isPublic = $derived(router.path === routes.leaderboard);

  const links = $derived(
    [
      { path: routes.live, label: "En vivo", show: true },
      { path: routes.schedule, label: "Programa", show: true },
      { path: routes.participants, label: "Participantes", show: true },
      { path: routes.churches, label: "Iglesias", show: can(Permission.RegisterParticipants) },
      { path: routes.registrations, label: "Inscripciones", show: isAdmin() },
      { path: routes.users, label: "Usuarios", show: isAdmin() },
      { path: routes.history, label: "Historial", show: isAdmin() },
      { path: routes.reports, label: "Reportes", show: isAdmin() },
      { path: routes.leaderboard, label: "Tabla", show: true },
    ].filter((l) => l.show),
  );
</script>

{#if isPublic}
  <Leaderboard />
{:else if !session.checked}
  <p class="center muted">Cargando…</p>
{:else if !session.me}
  <Login />
{:else}
  <header class="topbar">
    <strong class="brand">Gestión de Puntos</strong>
    <nav>
      {#each links as link (link.path)}
        <a href={`#${link.path}`} class:active={router.path === link.path}>{link.label}</a>
      {/each}
    </nav>
    <div class="who">
      <span class="muted">{session.me.display_name}</span>
      <button class="ghost" onclick={logout}>Salir</button>
    </div>
  </header>

  <main class="page">
    {#if router.path === routes.schedule}
      <Schedule />
    {:else if router.path === routes.participants}
      <Participants />
    {:else if router.path === routes.churches}
      <Churches />
    {:else if router.path === routes.registrations && isAdmin()}
      <Registrations />
    {:else if router.path === routes.users && isAdmin()}
      <Users />
    {:else if router.path === routes.history && isAdmin()}
      <History />
    {:else if router.path === routes.reports && isAdmin()}
      <Reports />
    {:else}
      <Live />
    {/if}
  </main>
{/if}
