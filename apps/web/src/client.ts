// Page-side handle on the store worker.
//
// Turns the postMessage protocol into promises, so callers write
// `await store.members()` and never see a message id.

import type { CallName, Calls, FromWorker, Request } from "./protocol";
import { isReady } from "./protocol";

type Pending = {
  resolve: (value: unknown) => void;
  reject: (reason: Error) => void;
};

export class StoreClient {
  #worker: Worker;
  #pending = new Map<number, Pending>();
  #nextId = 1;
  #ready: Promise<void>;

  constructor() {
    this.#worker = new Worker(new URL("./worker.ts", import.meta.url), {
      type: "module",
    });

    let settleReady: () => void;
    let failReady: (e: Error) => void;
    this.#ready = new Promise((resolve, reject) => {
      settleReady = resolve;
      failReady = reject;
    });

    this.#worker.onmessage = (event: MessageEvent<FromWorker>) => {
      const message = event.data;

      if (isReady(message)) {
        settleReady();
        return;
      }

      // Startup failure is reported with id -1, before any call exists.
      if (message.id === -1 && !message.ok) {
        failReady(new Error(message.error));
        return;
      }

      const waiting = this.#pending.get(message.id);
      if (!waiting) return;
      this.#pending.delete(message.id);

      if (message.ok) waiting.resolve(message.value);
      else waiting.reject(new Error(message.error));
    };

    this.#worker.onerror = (event) => {
      const error = new Error(event.message || "store worker crashed");
      failReady(error);
      for (const [, waiting] of this.#pending) waiting.reject(error);
      this.#pending.clear();
    };
  }

  /** Resolves once the database is open and usable. */
  ready(): Promise<void> {
    return this.#ready;
  }

  async #call<K extends CallName>(
    op: K,
    ...args: Calls[K]["args"]
  ): Promise<Calls[K]["result"]> {
    await this.#ready;
    const id = this.#nextId++;

    const answer = new Promise<unknown>((resolve, reject) => {
      this.#pending.set(id, { resolve, reject });
    });

    this.#worker.postMessage({ id, op, args } satisfies Request<K>);
    return (await answer) as Calls[K]["result"];
  }

  deviceId = () => this.#call("deviceId");
  members = () => this.#call("members");
  hasPending = () => this.#call("hasPending");

  register = (displayName: string, externalRef: string | null) =>
    this.#call("register", displayName, externalRef);

  rename = (member: string, displayName: string) =>
    this.#call("rename", member, displayName);

  earn = (member: string, amount: number, reason: string) =>
    this.#call("earn", member, amount, reason);

  spend = (member: string, amount: number, reason: string) =>
    this.#call("spend", member, amount, reason);

  adjust = (member: string, delta: number, reason: string) =>
    this.#call("adjust", member, delta, reason);

  deactivate = (member: string, reason: string | null) =>
    this.#call("deactivate", member, reason);

  sync = () => this.#call("sync");
}

