// TypeScript shapes of the wire types in crates/core/src/wire.rs. Field names
// match the Rust fields exactly; their order lives in wire-schema.json.

export const Role = { Admin: 0, Staff: 1 } as const;
export type Role = (typeof Role)[keyof typeof Role];

export const Permission = {
  Scan: 0,
  RegisterParticipants: 1,
  ManualPoints: 2,
  ManageSchedule: 3,
} as const;
export type Permission = (typeof Permission)[keyof typeof Permission];

export const ActivityKind = { Scan: 0, Team: 1 } as const;
export type ActivityKind = (typeof ActivityKind)[keyof typeof ActivityKind];

export const Grouping = { Individual: 0, Blocks: 1, LastDigit: 2, EvenOdd: 3 } as const;
export type Grouping = (typeof Grouping)[keyof typeof Grouping];

export const ContestKind = { RankedScan: 0, FixedScan: 1, Team: 2 } as const;
export type ContestKind = (typeof ContestKind)[keyof typeof ContestKind];

export const RunState = { Pending: 0, Running: 1, Ended: 2 } as const;
export type RunState = (typeof RunState)[keyof typeof RunState];

export const ControlStatus = {
  Ok: 0,
  AlreadyRunning: 1,
  AlreadyEnded: 2,
  OtherRunning: 3,
  NotRunning: 4,
} as const;
export type ControlStatus = (typeof ControlStatus)[keyof typeof ControlStatus];

export const AwardStatus = {
  Ok: 0,
  AlreadyProcessed: 1,
  AlreadyAwarded: 2,
  NotTeamActivity: 3,
  NotRunning: 4,
  WrongStage: 5,
  NotAssigned: 6,
  NoPointsForPosition: 7,
} as const;
export type AwardStatus = (typeof AwardStatus)[keyof typeof AwardStatus];

export interface Me {
  id: number;
  display_name: string;
  role: Role;
  permissions: Permission[];
  access_code_hash: string | null;
}

export interface LoginResponse {
  token: string;
  me: Me;
  server_time_ms: number;
}

export interface CurrentActivity {
  id: number;
  name: string;
  kind: ActivityKind;
  stage_name: string;
  started_at_ms: number;
}

export interface LadderStep {
  position: number;
  points: number;
}

export interface AwardInfo {
  points: number;
  position: number | null;
  members: number;
  by: string;
  at_ms: number;
}

export interface TeamCard {
  team_id: number;
  name: string;
  members: number;
  award: AwardInfo | null;
}

export interface TeamBoard {
  activity: CurrentActivity | null;
  ladder: LadderStep[];
  teams: TeamCard[];
}

export interface TeamAwardResponse {
  status: AwardStatus;
  award: AwardInfo | null;
}

export interface ControlResponse {
  status: ControlStatus;
  current: CurrentActivity | null;
}

export interface TeamView {
  id: number;
  name: string;
  members: number;
}

export interface ContestView {
  id: number;
  activity_id: number;
  name: string;
  description: string | null;
  sort_order: number;
  kind: ContestKind;
  ladder: LadderStep[];
  fixed_points: number | null;
  default_points: number;
  planned_start_ms: number | null;
  state: RunState;
  started_at_ms: number | null;
  ended_at_ms: number | null;
}

export interface StageView {
  id: number;
  name: string;
  sort_order: number;
  grouping: Grouping;
  block_size: number | null;
  teams: TeamView[];
  contests: ContestView[];
}

export interface Schedule {
  stages: StageView[];
  current: CurrentActivity | null;
}

export interface StageInput {
  name: string;
  sort_order: number;
  grouping: Grouping;
  block_size: number | null;
}

export interface ContestInput {
  stage_id: number;
  name: string;
  description: string | null;
  sort_order: number;
  kind: ContestKind;
  ladder: number[];
  fixed_points: number | null;
  default_points: number;
  planned_start_ms: number | null;
}

export interface Church {
  id: number;
  name: string;
  address: string | null;
}

export interface Participant {
  id: number;
  number: number;
  first_name: string;
  last_name: string;
  age: number | null;
  church_id: number | null;
  active: boolean;
  total: number;
}

export interface ParticipantInput {
  number: number | null;
  first_name: string;
  last_name: string;
  age: number | null;
  church_id: number | null;
  active: boolean;
}

export interface ImportResponse {
  imported: number;
  errors: string[];
}

export interface TagResponse {
  number: number;
  name: string;
  payload: Uint8Array;
  qr_text: string;
}

export interface User {
  id: number;
  username: string;
  first_name: string;
  last_name: string;
  role: Role;
  active: boolean;
  permissions: Permission[];
  has_access_code: boolean;
  team_ids: number[];
}

export interface UserInput {
  username: string;
  first_name: string;
  last_name: string;
  role: Role;
  active: boolean;
  permissions: Permission[];
  password: string | null;
  access_code: string | null;
  team_ids: number[];
}

export interface LeaderRow {
  rank: number;
  number: number;
  name: string;
  total: number;
  won: number;
  lost: number;
}

export interface Leaderboard {
  rows: LeaderRow[];
  participants: number;
}

export const EntrySource = { Nfc: 0, Qr: 1, Typed: 2, Manual: 3, System: 4 } as const;
export type EntrySource = (typeof EntrySource)[keyof typeof EntrySource];

export const CancelStatus = { Ok: 0, AlreadyCancelled: 1 } as const;
export type CancelStatus = (typeof CancelStatus)[keyof typeof CancelStatus];

export interface PointEntry {
  at_ms: number;
  /** Positive when points were added, negative when removed. */
  delta: number;
  /** What was asked, when a removal stopped at zero. */
  requested: number | null;
  total_after: number;
  source: EntrySource;
  activity: string | null;
  position: number | null;
  by: string;
  reason: string | null;
  /** The scan this row recorded, while it can still be cancelled. */
  cancel_scan: Uint8Array | null;
  cancelled: boolean;
}

export interface PointHistory {
  total: number;
  entries: PointEntry[];
}

export interface PointsAdjustment {
  client_request_id: Uint8Array;
  delta: number;
  reason: string;
}

export interface PointsAdjusted {
  requested: number;
  applied: number;
  new_total: number;
}

export interface CancelScanRequest {
  client_scan_id: Uint8Array;
  reason: string;
}

export interface CancelScanResponse {
  status: CancelStatus;
  removed: number;
  new_total: number;
}

export interface SessionInfo {
  id: number;
  device: string;
  created_ms: number;
  last_seen_ms: number;
  current: boolean;
}

export interface AuditEntry {
  id: number;
  at_ms: number;
  by: string | null;
  what: string;
}

export interface PointFeedEntry {
  id: number;
  participant_id: number;
  participant: string;
  entry: PointEntry;
}

export interface ChurchStanding {
  name: string;
  participants: number;
  total: number;
  best: string | null;
  best_total: number;
}

export interface EventSummary {
  participants: number;
  points: number;
  activities_done: number;
  activities_total: number;
  scans: number;
  team_results: number;
  churches: ChurchStanding[];
}

export interface Saved {
  id: number;
}

export interface ErrorBody {
  code: string;
  message: string;
}
