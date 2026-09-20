// Message contract between the page and the store worker.
//
// The worker owns the database, so every read and write is a round trip.
// Requests carry an id and the worker echoes it back, which is what lets
// several calls be in flight without the replies getting crossed.

export interface Member {
  id: string;
  display_name: string;
  external_ref: string | null;
  balance: number;
  active: boolean;
  updated_at_ms: number;
}

export interface Rejection {
  eventId: string;
  code: string;
  detail: string;
}

export interface SyncReport {
  pushed: number;
  pulled: number;
  rejected: Rejection[];
  watermark: number;
}

/** Calls the page may make. Keys match the worker dispatch table. */
export interface Calls {
  deviceId: { args: []; result: string };
  members: { args: []; result: Member[] };
  hasPending: { args: []; result: boolean };
  register: { args: [displayName: string, externalRef: string | null]; result: string };
  rename: { args: [member: string, displayName: string]; result: string };
  earn: { args: [member: string, amount: number, reason: string]; result: string };
  spend: { args: [member: string, amount: number, reason: string]; result: string };
  adjust: { args: [member: string, delta: number, reason: string]; result: string };
  deactivate: { args: [member: string, reason: string | null]; result: string };
  sync: { args: []; result: SyncReport };
}

export type CallName = keyof Calls;

export interface Request<K extends CallName = CallName> {
  id: number;
  op: K;
  args: Calls[K]["args"];
}

export type Response<K extends CallName = CallName> =
  | { id: number; ok: true; value: Calls[K]["result"] }
  | { id: number; ok: false; error: string };

/** Sent once, unprompted, when the worker has finished opening the store. */
export interface ReadyMessage {
  ready: true;
}

export type FromWorker = Response | ReadyMessage;

export const isReady = (m: FromWorker): m is ReadyMessage =>
  (m as ReadyMessage).ready === true;
