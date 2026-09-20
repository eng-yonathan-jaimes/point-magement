/// <reference lib="webworker" />

// Store worker.
//
// Everything that touches the database happens here. OPFS exposes
// `createSyncAccessHandle` only off the main thread, and the Rust store is a
// blocking API, so running it on the page would both fail outright and, if
// it did not, freeze the UI on every query.
//
// This worker also performs the sync HTTP. It already holds the encoded
// bodies, and keeping `fetch` here means the page never has to understand
// MessagePack.

import init, { PointClient, initStorage } from "./wasm/pm_wasm.js";
import type { CallName, Request, Response, SyncReport } from "./protocol";

const DB_FILE = "point.db";
const CONTENT_TYPE = "application/msgpack";
const PROTOCOL_VERSION = "1.0";

// Same origin by default. Set VITE_SERVER_URL to point at a remote server.
const SERVER_URL: string = (
  import.meta.env?.VITE_SERVER_URL ?? ""
).replace(/\/$/, "");

let client: PointClient;

async function boot(): Promise<void> {
  await init();
  // Registers the OPFS SyncAccessHandle pool VFS and makes it the default.
  // Must finish before the client is constructed, or the database would
  // open in memory and vanish on reload.
  await initStorage();
  client = new PointClient(DB_FILE);
  self.postMessage({ ready: true });
}

async function post(path: string, body: Uint8Array): Promise<Uint8Array> {
  const resp = await fetch(`${SERVER_URL}${path}`, {
    method: "POST",
    headers: {
      "content-type": CONTENT_TYPE,
      "x-pm-protocol": PROTOCOL_VERSION,
    },
    // Copy into a fresh buffer: the view handed over by wasm points into
    // linear memory, which can be moved or freed by the next Rust call.
    body: new Uint8Array(body),
  });

  const bytes = new Uint8Array(await resp.arrayBuffer());

  if (!resp.ok) {
    throw new Error(`server returned ${resp.status} for ${path}`);
  }

  return bytes;
}

/**
 * Push everything queued, then pull until caught up.
 *
 * Push comes first. Pulling first would fold remote events on top of local
 * ones the server has not seen, so a spend checked against the result would
 * have been checked against a state no server ever held.
 */
async function sync(): Promise<SyncReport> {
  const report: SyncReport = {
    pushed: 0,
    pulled: 0,
    rejected: [],
    watermark: 0,
  };

  const pushBody = client.nextPushBody();
  if (pushBody) {
    const answer = await post("/v1/sync/push", pushBody);
    const outcome = client.onPushResponse(answer);
    report.pushed = outcome.accepted;
    report.rejected = outcome.rejected;
  }

  for (;;) {
    const answer = await post("/v1/sync/pull", client.nextPullBody());
    const outcome = client.onPullResponse(answer);
    report.pulled += outcome.applied;
    report.watermark = outcome.watermark;
    if (!outcome.more) break;
  }

  return report;
}

/** Dispatch table. Keys match `Calls` in protocol.ts. */
const handlers: Record<CallName, (...args: never[]) => unknown> = {
  deviceId: () => client.deviceId(),
  members: () => client.members(),
  hasPending: () => client.hasPending(),
  register: (name: string, ref: string | null) => client.register(name, ref ?? undefined),
  rename: (m: string, name: string) => client.rename(m, name),
  earn: (m: string, amount: number, reason: string) => client.earn(m, amount, reason),
  spend: (m: string, amount: number, reason: string) => client.spend(m, amount, reason),
  adjust: (m: string, delta: number, reason: string) => client.adjust(m, delta, reason),
  deactivate: (m: string, reason: string | null) => client.deactivate(m, reason ?? undefined),
  sync,
} as Record<CallName, (...args: never[]) => unknown>;

self.onmessage = async (event: MessageEvent<Request>) => {
  const { id, op, args } = event.data;

  const reply = (r: Response) => self.postMessage(r);

  const handler = handlers[op];
  if (!handler) {
    reply({ id, ok: false, error: `unknown operation ${op}` });
    return;
  }

  try {
    const value = await handler(...(args as never[]));
    reply({ id, ok: true, value } as Response);
  } catch (e) {
    // Rust errors arrive as JS Error objects via wasm-bindgen. Anything
    // else is stringified rather than dropped.
    reply({ id, ok: false, error: e instanceof Error ? e.message : String(e) });
  }
};

boot().catch((e: unknown) => {
  self.postMessage({
    id: -1,
    ok: false,
    error: `worker failed to start: ${e instanceof Error ? e.message : String(e)}`,
  });
});
