// A tiny hash router: #/participantes, #/programa, ... A hash router needs no
// server rewrite rules, so the same build works in a browser and in the
// desktop app.

export const routes = {
  leaderboard: "/tablero",
  login: "/entrar",
  live: "/en-vivo",
  schedule: "/programa",
  participants: "/participantes",
  churches: "/iglesias",
  users: "/usuarios",
  history: "/historial",
  reports: "/reportes",
} as const;

export type Route = (typeof routes)[keyof typeof routes];

/**
 * Reads current path.
 * "#/programa" -> "/programa"
 */
function current(): string {
  return location.hash.replace(/^#/, "") || routes.live;
}

const start = current();

export const router = $state({
  path: start,
  /** The last panel page shown, where the public leaderboard's "back" leads. */
  lastPanel: start === routes.leaderboard ? (routes.live as string) : start,
});

window.addEventListener("hashchange", () => {
  router.path = current();
  if (router.path !== routes.leaderboard) router.lastPanel = router.path;
});

/**
 * Navigates to page.
 * "/iglesias" -> location.hash = "#/iglesias"
 */
export function go(path: Route): void {
  location.hash = path;
}
