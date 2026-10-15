// Live change notices from the server (GET /v1/events), so every open
// screen refreshes the moment something changes anywhere: a church added on
// the desktop shows up in the browser at once, with nobody reloading.
//
// The stream carries topic names only; each screen refetches its own data.
// fetch() is used rather than EventSource, which cannot send the login
// header or the protocol header.

import { API_URL, PROTOCOL_VERSION, getToken } from "./api";

/** Mirrors `Topic` in crates/server/src/events.rs. */
export type Topic = "activity" | "schedule" | "teams" | "scores" | "participants" | "churches" | "users";

/** A burst of notices, such as ten phones scanning at once, causes one reload. */
const SETTLE_MS = 250;
const RETRY_MIN_MS = 1_000;
const RETRY_MAX_MS = 15_000;

interface Listener {
  topics: Set<Topic>;
  reload: () => unknown;
  timer?: ReturnType<typeof setTimeout>;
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
    l.timer = setTimeout(() => {
      l.timer = undefined;
      void l.reload();
    }, SETTLE_MS);
  }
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
  const headers: Record<string, string> = { "x-pm-protocol": PROTOCOL_VERSION };
  if (streamToken) headers.authorization = `Bearer ${streamToken}`;
  const resp = await fetch(`${API_URL}/v1/events`, { headers, signal, cache: "no-store" });
  if (!resp.ok || !resp.body) throw new Error(`events: ${resp.status}`);

  const reader = resp.body.pipeThrough(new TextDecoderStream()).getReader();
  let buf = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return;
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
    const timer = setTimeout(resolve, ms);
    signal.addEventListener(
      "abort",
      () => {
        clearTimeout(timer);
        resolve();
      },
      { once: true },
    );
  });
}
