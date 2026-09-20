// Typed wrapper over the Tauri command surface.
//
// Every call here maps one-to-one onto a `#[tauri::command]` in
// src-tauri/src/lib.rs. Keeping the mapping mechanical means a rename on the
// Rust side shows up as a TypeScript error rather than a runtime `undefined`.

import { invoke } from "@tauri-apps/api/core";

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

export const api = {
  deviceId: () => invoke<string>("device_id"),
  members: () => invoke<Member[]>("members"),
  member: (id: string) => invoke<Member | null>("member", { id }),
  hasPending: () => invoke<boolean>("has_pending"),

  register: (displayName: string, externalRef: string | null) =>
    invoke<string>("register", { displayName, externalRef }),

  rename: (member: string, displayName: string) =>
    invoke<string>("rename", { member, displayName }),

  earn: (member: string, amount: number, reason: string) =>
    invoke<string>("earn", { member, amount, reason }),

  spend: (member: string, amount: number, reason: string) =>
    invoke<string>("spend", { member, amount, reason }),

  adjust: (member: string, delta: number, reason: string) =>
    invoke<string>("adjust", { member, delta, reason }),

  deactivate: (member: string, reason: string | null) =>
    invoke<string>("deactivate", { member, reason }),

  syncNow: () => invoke<SyncReport>("sync_now"),
};
