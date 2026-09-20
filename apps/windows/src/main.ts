// Windows shell UI.
//
// Intentionally plain: no framework, no state library. The Rust side owns
// every piece of state that matters, so this file is a rendering function
// plus event handlers, and there is nothing here worth a re-render
// abstraction.

import { api, type Member, type SyncReport } from "./api";
import "./styles.css";

const el = <T extends HTMLElement>(id: string): T => {
  const found = document.getElementById(id);
  if (!found) throw new Error(`missing element #${id}`);
  return found as T;
};

let members: Member[] = [];
let selected: string | null = null;

async function refresh(): Promise<void> {
  members = await api.members();
  if (selected && !members.some((m) => m.id === selected)) selected = null;
  render();
  await refreshPendingBadge();
}

async function refreshPendingBadge(): Promise<void> {
  const pending = await api.hasPending();
  const badge = el("sync-state");
  badge.textContent = pending ? "unsynced changes" : "up to date";
  badge.className = pending ? "badge badge-warn" : "badge badge-ok";
}

function render(): void {
  const list = el("member-list");
  list.replaceChildren();

  if (members.length === 0) {
    const empty = document.createElement("p");
    empty.className = "empty";
    empty.textContent = "No members yet. Add one to get started.";
    list.append(empty);
    return;
  }

  for (const m of members) {
    const row = document.createElement("button");
    row.className = "member" + (m.id === selected ? " selected" : "");
    row.classList.toggle("inactive", !m.active);
    row.onclick = () => {
      selected = m.id;
      render();
    };

    const name = document.createElement("span");
    name.className = "member-name";
    name.textContent = m.display_name;

    const balance = document.createElement("span");
    balance.className = "member-balance";
    balance.textContent = `${m.balance}`;

    row.append(name, balance);
    list.append(row);
  }
}

function status(message: string, kind: "ok" | "error" = "ok"): void {
  const bar = el("status");
  bar.textContent = message;
  bar.className = `status status-${kind}`;
}

/** Run an action, refresh, and turn any failure into a visible message. */
async function guard(what: string, action: () => Promise<unknown>): Promise<void> {
  try {
    await action();
    await refresh();
    status(what);
  } catch (e) {
    status(`${what} failed: ${String(e)}`, "error");
  }
}

function requireSelection(): string {
  if (!selected) throw new Error("select a member first");
  return selected;
}

function amountFrom(id: string): number {
  const raw = el<HTMLInputElement>(id).value.trim();
  const n = Number(raw);
  if (!Number.isInteger(n) || n <= 0) {
    throw new Error("amount must be a whole number above zero");
  }
  return n;
}

function describe(report: SyncReport): string {
  const parts = [`pushed ${report.pushed}`, `pulled ${report.pulled}`];
  if (report.rejected.length > 0) {
    parts.push(`${report.rejected.length} rejected`);
  }
  return parts.join(", ");
}

function wire(): void {
  el("add-member").onclick = () =>
    guard("member added", async () => {
      const input = el<HTMLInputElement>("new-member-name");
      const name = input.value.trim();
      if (!name) throw new Error("enter a name");
      await api.register(name, null);
      input.value = "";
    });

  el("earn").onclick = () =>
    guard("points added", () =>
      api.earn(
        requireSelection(),
        amountFrom("amount"),
        el<HTMLInputElement>("reason").value.trim() || "manual entry",
      ),
    );

  el("spend").onclick = () =>
    guard("points redeemed", () =>
      api.spend(
        requireSelection(),
        amountFrom("amount"),
        el<HTMLInputElement>("reason").value.trim() || "manual entry",
      ),
    );

  el("sync").onclick = async () => {
    status("syncing...");
    try {
      const report = await api.syncNow();
      await refresh();

      if (report.rejected.length > 0) {
        // Rejections are lost work. They get their own visible treatment
        // rather than being folded into the summary line.
        const detail = report.rejected
          .map((r) => `${r.code}: ${r.detail}`)
          .join("\n");
        status(`${describe(report)}\n${detail}`, "error");
      } else {
        status(describe(report));
      }
    } catch (e) {
      status(`sync failed: ${String(e)}`, "error");
    }
  };
}

async function boot(): Promise<void> {
  wire();
  el("device-id").textContent = await api.deviceId();
  await refresh();
  status("ready");
}

boot().catch((e: unknown) => {
  document.body.textContent = `Could not start: ${String(e)}`;
});
