// A tiny hash router: #/participantes, #/programa, ... A hash router needs no
// server rewrite rules, so the same build works in a browser and in the
// desktop app.

export const routes = {
  leaderboard: "/tablero",
  live: "/en-vivo",
  schedule: "/programa",
  participants: "/participantes",
  churches: "/iglesias",
  users: "/usuarios",
  history: "/historial",
  reports: "/reportes",
  registrations: "/inscripciones",
} as const;

/**
 * Splits the address into the page and its tab, so a reload or a shared
 * link opens the same tab: "#/inscripciones/staff" -> page and "staff".
 * "#/programa" -> { path: "/programa", sub: "" }
 */
function current(): { path: string; sub: string } {
  const raw = location.hash.replace(/^#/, "") || routes.live;
  const page = Object.values(routes).find((r) => raw === r || raw.startsWith(`${r}/`));
  return page ? { path: page, sub: raw.slice(page.length + 1) } : { path: raw, sub: "" };
}

const start = current();

export const router = $state({
  path: start.path,
  /** The tab within the page, from the address: "staff" in "#/inscripciones/staff". */
  sub: start.sub,
  /** The last panel page shown, where the public leaderboard's "back" leads. */
  lastPanel: start.path === routes.leaderboard ? (routes.live as string) : start.path,
});

window.addEventListener("hashchange", () => {
  const now = current();
  router.path = now.path;
  router.sub = now.sub;
  if (router.path !== routes.leaderboard) router.lastPanel = router.path;
});

/**
 * Notes the open tab in the address, without adding a history step.
 * ("staff") on #/inscripciones -> #/inscripciones/staff
 */
export function setSub(sub: string): void {
  router.sub = sub;
  history.replaceState(history.state, "", `#${router.path}${sub ? `/${sub}` : ""}`);
}

/**
 * The tab named in the address, if it is one of the page's own.
 * (["forms", "staff"], "forms") with #/inscripciones/staff -> "staff"
 */
export function subOr<T extends string>(tabs: readonly T[], fallback: T): T {
  return (tabs as readonly string[]).includes(router.sub) ? (router.sub as T) : fallback;
}
