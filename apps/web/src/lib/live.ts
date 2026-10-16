// Live change notices from the server (GET /v1/events), so every open
// screen refreshes the moment something changes anywhere: a church added on
// the desktop shows up in the browser at once, with nobody reloading.
//
// The stream carries topic names only; each screen refetches its own data.
// fetch() is used rather than EventSource, which cannot send the login
// header or the protocol header.

import { onMount } from "svelte";
import { API_URL, baseHeaders, getToken } from "./api";

/** Mirrors `Topic` in crates/server/src/events.rs. */
export const TOPICS = ["activity", "schedule", "teams", "scores", "participants", "churches", "users"] as const;
export type Topic = (typeof TOPICS)[number];

/** A burst of notices, such as ten phones scanning at once, causes one reload. */
const SETTLE_MS = 250;
const RETRY_MIN_MS = 1_000;
const RETRY_MAX_MS = 15_000;
/** The server sends a keep-alive every 20 s; this long with nothing means
 * the connection died without closing (sleep, Wi-Fi change). Reconnecting
 * reloads every screen, so nothing is left stale. */
const SILENT_MS = 60_000;

interface Listener {
  topics: Set<Topic>;
  reload: () => unknown;
  timer?: ReturnType<typeof setTimeout>;
  /** A reload is running; another notice waits for it. */
  running?: boolean;
  again?: boolean;
}

const listeners = new Set<Listener>();
let abort: AbortController | null = null;
/** The login the open stream was made with; a different one reconnects. */
let streamToken: string | null = null;

/**
 * Subscribes to changes.
 * (["churches"], reload) -> reload runs on "churches"
 */
export function onChange(topics: Topic[], reload: () => unknown): () => void {
  const listener: Listener = { topics: new Set(topics), reload };
  listeners.add(listener);
  if (!abort || streamToken !== getToken()) start();
  return () => {
    clearTimeout(listener.timer);
    listeners.delete(listener);
    if (listeners.size === 0) stop();
  };
}

/**
 * Schedules listener reloads.
 * "scores" -> leaderboard reload in 250 ms
 */
function notify(topic: string): void {
  for (const l of listeners) {
    if (topic !== "all" && !l.topics.has(topic as Topic)) continue;
    if (l.timer !== undefined) continue;
    schedule(l);
  }
}

/**
 * Runs a reload after the settle time, never two at once for one screen.
 * notice during a reload -> one more reload when it ends
 */
function schedule(l: Listener): void {
  l.timer = setTimeout(() => {
    l.timer = undefined;
    if (l.running) {
      l.again = true;
      return;
    }
    l.running = true;
    void Promise.resolve()
      .then(l.reload)
      .catch(() => {})
      .finally(() => {
        l.running = false;
        if (l.again && listeners.has(l)) {
          l.again = false;
          schedule(l);
        }
      });
  }, SETTLE_MS);
}

/**
 * Stops event stream.
 * open stream -> closed
 */
function stop(): void {
  abort?.abort();
  abort = null;
}

/**
 * Starts event stream.
 * () -> connected to /v1/events
 */
function start(): void {
  stop();
  const controller = new AbortController();
  abort = controller;
  streamToken = getToken();
  void keepListening(controller.signal);
}

/**
 * Reconnects with backoff.
 * drop -> retry after 1 s, 2 s, 4 s ... 15 s
 */
async function keepListening(signal: AbortSignal): Promise<void> {
  let delay = RETRY_MIN_MS;
  while (!signal.aborted) {
    try {
      await listen(signal, () => (delay = RETRY_MIN_MS));
    } catch {
      // Dropped or refused: wait and try again.
    }
    if (signal.aborted) return;
    await sleep(delay, signal);
    delay = Math.min(delay * 2, RETRY_MAX_MS);
  }
}

/**
 * Reads event stream.
 * "event: change\ndata: scores" -> notify("scores")
 */
async function listen(signal: AbortSignal, connected: () => void): Promise<void> {
  const connection = new AbortController();
  const end = () => connection.abort();
  signal.addEventListener("abort", end, { once: true });
  let watchdog = setTimeout(end, SILENT_MS);
  try {
    await read(connection.signal, connected, () => {
      clearTimeout(watchdog);
      watchdog = setTimeout(end, SILENT_MS);
    });
  } finally {
    clearTimeout(watchdog);
    signal.removeEventListener("abort", end);
  }
}

async function read(signal: AbortSignal, connected: () => void, alive: () => void): Promise<void> {
  const resp = await fetch(`${API_URL}/v1/events`, {
    headers: baseHeaders(streamToken),
    signal,
    cache: "no-store",
  });
  if (!resp.ok || !resp.body) throw new Error(`events: ${resp.status}`);

  const reader = resp.body.pipeThrough(new TextDecoderStream()).getReader();
  let buf = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return;
    alive();
    buf += value;
    for (let end = buf.indexOf("\n\n"); end >= 0; end = buf.indexOf("\n\n")) {
      const lines = buf.slice(0, end).split("\n");
      buf = buf.slice(end + 2);
      const field = (name: string) =>
        lines.find((l) => l.startsWith(name))?.slice(name.length).trim();
      const event = field("event:");
      if (event === "ready") {
        connected();
        notify("all");
      } else if (event === "change") {
        notify(field("data:") ?? "all");
      }
    }
  }
}

/**
 * Waits or aborts.
 * (1000, signal) -> resolves after 1 s
 */
function sleep(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    const done = () => {
      clearTimeout(timer);
      signal.removeEventListener("abort", done);
      resolve();
    };
    const timer = setTimeout(done, ms);
    signal.addEventListener("abort", done, { once: true });
  });
}

/**
 * Loads now and again on every change to `topics`, while the calling
 * component is on screen. Call it while the component is being created.
 * (["churches"], load) -> load() now, and on each "churches"
 */
export function liveLoad(topics: readonly Topic[], load: () => unknown): void {
  onMount(() => {
    void load();
    return onChange([...topics], load);
  });
}
