//! Codecs for the admin screens on the phone: the live program, the
//! leaderboard, participants and churches. Every rule stays on the server;
//! this only turns its answers into Kotlin records, and Kotlin's input into
//! request bodies.

use pm_core::ids::{from_hex16, new_client_scan_id, to_hex};
use pm_core::wire::{
    self, CancelScanRequest, CancelScanResponse, CancelStatus, Church, ChurchInput, ContestKind,
    ControlResponse, ControlStatus, EntrySource, Leaderboard, Participant, ParticipantInput,
    PointHistory, PointsAdjusted, PointsAdjustment, RunState, Saved, Schedule,
};

use crate::{ActivityView, FfiError};

// ---------------------------------------------------------------- program

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RunStateView {
    Pending,
    Running,
    Ended,
}

impl From<RunState> for RunStateView {
    /// Converts run state.
    /// RunState::Running -> RunStateView::Running
    fn from(s: RunState) -> Self {
        match s {
            RunState::Pending => Self::Pending,
            RunState::Running => Self::Running,
            RunState::Ended => Self::Ended,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ContestKindView {
    RankedScan,
    FixedScan,
    Team,
}

impl From<ContestKind> for ContestKindView {
    /// Converts contest kind.
    /// ContestKind::Team -> ContestKindView::Team
    fn from(k: ContestKind) -> Self {
        match k {
            ContestKind::RankedScan => Self::RankedScan,
            ContestKind::FixedScan => Self::FixedScan,
            ContestKind::Team => Self::Team,
        }
    }
}

/// One activity of the program, in running order.
#[derive(Clone, Debug, uniffi::Record)]
pub struct ProgramItemView {
    pub activity_id: i32,
    pub name: String,
    pub kind: ContestKindView,
    pub state: RunStateView,
    pub planned_start_ms: Option<i64>,
    pub started_at_ms: Option<i64>,
    pub ended_at_ms: Option<i64>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct ProgramStageView {
    pub name: String,
    pub items: Vec<ProgramItemView>,
}

/// Decodes schedule program.
/// [bytes] -> [ProgramStageView { name: "Day 1", .. }]
#[uniffi::export]
pub fn decode_program(body: Vec<u8>) -> Result<Vec<ProgramStageView>, FfiError> {
    let schedule: Schedule = wire::decode("Schedule", &body)?;
    Ok(schedule
        .stages
        .into_iter()
        .map(|stage| ProgramStageView {
            name: stage.name,
            items: stage
                .contests
                .into_iter()
                .map(|c| ProgramItemView {
                    activity_id: c.activity_id,
                    name: c.name,
                    kind: c.kind.into(),
                    state: c.state.into(),
                    planned_start_ms: c.planned_start_ms,
                    started_at_ms: c.started_at_ms,
                    ended_at_ms: c.ended_at_ms,
                })
                .collect(),
        })
        .collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ControlOutcome {
    Ok,
    AlreadyRunning,
    AlreadyEnded,
    OtherRunning,
    NotRunning,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct ControlResultView {
    pub outcome: ControlOutcome,
    pub current: Option<ActivityView>,
}

/// Decodes control answer.
/// [bytes] -> ControlResultView { outcome: Ok, .. }
#[uniffi::export]
pub fn decode_control(body: Vec<u8>) -> Result<ControlResultView, FfiError> {
    let r: ControlResponse = wire::decode("ControlResponse", &body)?;
    Ok(ControlResultView {
        outcome: match r.status {
            ControlStatus::Ok => ControlOutcome::Ok,
            ControlStatus::AlreadyRunning => ControlOutcome::AlreadyRunning,
            ControlStatus::AlreadyEnded => ControlOutcome::AlreadyEnded,
            ControlStatus::OtherRunning => ControlOutcome::OtherRunning,
            ControlStatus::NotRunning => ControlOutcome::NotRunning,
        },
        current: r.current.as_ref().map(ActivityView::from),
    })
}

// ------------------------------------------------------------ leaderboard

#[derive(Clone, Debug, uniffi::Record)]
pub struct LeaderRowView {
    pub rank: i32,
    pub number: i32,
    /// First name and last initial only.
    pub name: String,
    pub total: i32,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct LeaderboardView {
    pub rows: Vec<LeaderRowView>,
    pub participants: i32,
}

/// Decodes the leaderboard.
/// [bytes] -> LeaderboardView { rows: [Ana P. 120, ..] }
#[uniffi::export]
pub fn decode_leaderboard(body: Vec<u8>) -> Result<LeaderboardView, FfiError> {
    let b: Leaderboard = wire::decode("Leaderboard", &body)?;
    Ok(LeaderboardView {
        rows: b
            .rows
            .into_iter()
            .map(|r| LeaderRowView {
                rank: r.rank,
                number: r.number,
                name: r.name,
                total: r.total,
            })
            .collect(),
        participants: b.participants,
    })
}

// ----------------------------------------------- participants and churches

#[derive(Clone, Debug, uniffi::Record)]
pub struct ChurchView {
    pub id: i32,
    pub name: String,
    pub address: Option<String>,
}

/// Decodes church list.
/// [bytes] -> [ChurchView { name: "Central", .. }]
#[uniffi::export]
pub fn decode_churches(body: Vec<u8>) -> Result<Vec<ChurchView>, FfiError> {
    let churches: Vec<Church> = wire::decode("Church list", &body)?;
    Ok(churches
        .into_iter()
        .map(|c| ChurchView {
            id: c.id,
            name: c.name,
            address: c.address,
        })
        .collect())
}

/// Encodes church input.
/// ("Central", Some("Main St 1")) -> [bytes]
#[uniffi::export]
pub fn encode_church(name: String, address: Option<String>) -> Result<Vec<u8>, FfiError> {
    Ok(wire::encode("ChurchInput", &ChurchInput { name, address })?)
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct ParticipantView {
    pub id: i32,
    pub number: i32,
    pub first_name: String,
    pub last_name: String,
    pub age: Option<i32>,
    pub church_id: Option<i32>,
    pub active: bool,
    pub total: i32,
}

/// Decodes participant list.
/// [bytes] -> [ParticipantView { number: 17, .. }]
#[uniffi::export]
pub fn decode_participants(body: Vec<u8>) -> Result<Vec<ParticipantView>, FfiError> {
    let people: Vec<Participant> = wire::decode("Participant list", &body)?;
    Ok(people
        .into_iter()
        .map(|p| ParticipantView {
            id: p.id,
            number: p.number,
            first_name: p.first_name,
            last_name: p.last_name,
            age: p.age,
            church_id: p.church_id,
            active: p.active,
            total: p.total,
        })
        .collect())
}

/// Encodes participant input.
/// ("Ana", "Pérez", number 17) -> [bytes]
#[uniffi::export]
pub fn encode_participant(
    number: Option<i32>,
    first_name: String,
    last_name: String,
    age: Option<i32>,
    church_id: Option<i32>,
    active: bool,
) -> Result<Vec<u8>, FfiError> {
    Ok(wire::encode(
        "ParticipantInput",
        &ParticipantInput {
            number,
            first_name,
            last_name,
            age,
            church_id,
            active,
        },
    )?)
}

/// Decodes saved id.
/// [bytes] -> 42
#[uniffi::export]
pub fn decode_saved(body: Vec<u8>) -> Result<i32, FfiError> {
    let saved: Saved = wire::decode("Saved", &body)?;
    Ok(saved.id)
}

// --------------------------------------------------------- points by hand

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum EntrySourceView {
    Nfc,
    Qr,
    Typed,
    Manual,
    System,
}

impl From<EntrySource> for EntrySourceView {
    /// Maps a ledger source.
    /// EntrySource::Typed -> EntrySourceView::Typed
    fn from(s: EntrySource) -> Self {
        match s {
            EntrySource::Nfc => Self::Nfc,
            EntrySource::Qr => Self::Qr,
            EntrySource::Typed => Self::Typed,
            EntrySource::Manual => Self::Manual,
            EntrySource::System => Self::System,
        }
    }
}

/// One row of a participant's points ledger.
#[derive(Clone, Debug, uniffi::Record)]
pub struct PointEntryView {
    /// Newer rows have larger ids; pass the newest one held as `after`.
    pub id: i64,
    pub at_ms: i64,
    /// Positive when added, negative when removed.
    pub delta: i32,
    /// What was asked, when a removal stopped at zero.
    pub requested: Option<i32>,
    pub total_after: i32,
    pub source: EntrySourceView,
    pub activity: Option<String>,
    pub position: Option<i32>,
    pub by: String,
    pub reason: Option<String>,
    /// The scan to pass to `encode_cancel_scan`, while it can be cancelled.
    pub cancel_scan: Option<String>,
    pub cancelled: bool,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct PointHistoryView {
    pub total: i32,
    pub entries: Vec<PointEntryView>,
    /// Pass back with `after`: while it is unchanged, only newer rows come.
    pub revision: i64,
}

/// Decodes a points ledger.
/// GET /v1/participants/17/history body -> PointHistoryView { total: 35, .. }
#[uniffi::export]
pub fn decode_point_history(body: Vec<u8>) -> Result<PointHistoryView, FfiError> {
    let h: PointHistory = wire::decode("PointHistory", &body)?;
    Ok(PointHistoryView {
        total: h.total,
        revision: h.revision,
        entries: h
            .entries
            .into_iter()
            .map(|e| PointEntryView {
                id: e.id,
                at_ms: e.at_ms,
                delta: e.delta,
                requested: e.requested,
                total_after: e.total_after,
                source: e.source.into(),
                activity: e.activity,
                position: e.position,
                by: e.by,
                reason: e.reason,
                cancel_scan: e.cancel_scan.map(|id| to_hex(&id)),
                cancelled: e.cancelled,
            })
            .collect(),
    })
}

/// A fresh id for a change by hand. Keep it until the change succeeds:
/// sending it again after a lost answer is then recognised, not repeated.
/// () -> "9f3c…" (32 hex characters)
#[uniffi::export]
#[must_use]
pub fn new_request_id() -> String {
    to_hex(&new_client_scan_id())
}

/// Encodes a change by hand: positive `delta` adds, negative removes.
/// ("9f3c…", -10, "Se salió de la fila") -> PointsAdjustment bytes
#[uniffi::export]
pub fn encode_points_adjustment(
    request_id: String,
    delta: i32,
    reason: String,
) -> Result<Vec<u8>, FfiError> {
    Ok(wire::encode(
        "PointsAdjustment",
        &PointsAdjustment {
            client_request_id: from_hex16(&request_id)?,
            delta,
            reason,
        },
    )?)
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct PointsAdjustedView {
    pub requested: i32,
    pub applied: i32,
    pub new_total: i32,
}

/// Decodes what a change by hand did.
/// body -> PointsAdjustedView { requested: 8, applied: 5, new_total: 0 }
#[uniffi::export]
pub fn decode_points_adjusted(body: Vec<u8>) -> Result<PointsAdjustedView, FfiError> {
    let r: PointsAdjusted = wire::decode("PointsAdjusted", &body)?;
    Ok(PointsAdjustedView {
        requested: r.requested,
        applied: r.applied,
        new_total: r.new_total,
    })
}

/// Encodes cancelling a scan. `scan` is a history row's `cancel_scan`, or
/// the id a scan card was queued under (with or without dashes).
/// ("0b7e…", "Camiseta equivocada") -> CancelScanRequest bytes
#[uniffi::export]
pub fn encode_cancel_scan(scan: String, reason: String) -> Result<Vec<u8>, FfiError> {
    Ok(wire::encode(
        "CancelScanRequest",
        &CancelScanRequest {
            client_scan_id: from_hex16(&scan.replace('-', ""))?,
            reason,
        },
    )?)
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct CancelResultView {
    pub already_cancelled: bool,
    pub removed: i32,
    pub new_total: i32,
}

/// Decodes the answer to cancelling a scan.
/// body -> CancelResultView { removed: 10, new_total: 25, .. }
#[uniffi::export]
pub fn decode_cancel_scan(body: Vec<u8>) -> Result<CancelResultView, FfiError> {
    let r: CancelScanResponse = wire::decode("CancelScanResponse", &body)?;
    Ok(CancelResultView {
        already_cancelled: r.status == CancelStatus::AlreadyCancelled,
        removed: r.removed,
        new_total: r.new_total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pm_core::wire::{ContestView, PointEntry, StageView};

    #[test]
    fn a_history_keeps_its_row_ids_and_revision() {
        let history = PointHistory {
            total: 15,
            entries: vec![
                PointEntry {
                    id: 9,
                    delta: 5,
                    ..PointEntry::default()
                },
                PointEntry {
                    id: 4,
                    delta: 10,
                    ..PointEntry::default()
                },
            ],
            revision: 3,
        };
        let view = decode_point_history(wire::encode("h", &history).unwrap()).unwrap();
        assert_eq!(
            view.entries.iter().map(|e| e.id).collect::<Vec<_>>(),
            vec![9, 4]
        );
        assert_eq!((view.total, view.revision), (15, 3));
    }

    #[test]
    fn the_program_keeps_stage_and_running_order() {
        let schedule = Schedule {
            stages: vec![StageView {
                name: "Mañana".into(),
                contests: vec![
                    ContestView {
                        activity_id: 7,
                        name: "Oración".into(),
                        state: RunState::Ended,
                        ..ContestView::default()
                    },
                    ContestView {
                        activity_id: 8,
                        name: "Carrera".into(),
                        kind: ContestKind::RankedScan,
                        state: RunState::Running,
                        ..ContestView::default()
                    },
                ],
                ..StageView::default()
            }],
            current: None,
        };
        let program = decode_program(wire::encode("s", &schedule).unwrap()).unwrap();
        let items = &program[0].items;
        assert_eq!(program[0].name, "Mañana");
        assert_eq!(
            (items[0].activity_id, items[0].state),
            (7, RunStateView::Ended)
        );
        assert_eq!(
            (items[1].kind, items[1].state),
            (ContestKindView::RankedScan, RunStateView::Running)
        );
    }

    #[test]
    fn a_participant_encodes_as_the_server_reads_it() {
        let body = encode_participant(None, "Ana".into(), "Gómez".into(), Some(12), Some(3), true)
            .unwrap();
        let input: ParticipantInput = wire::decode("p", &body).unwrap();
        assert_eq!(
            input,
            ParticipantInput {
                number: None,
                first_name: "Ana".into(),
                last_name: "Gómez".into(),
                age: Some(12),
                church_id: Some(3),
                active: true,
            }
        );
    }

    #[test]
    fn a_scan_is_cancelled_by_either_form_of_its_id() {
        let id = [0xab; 16];
        let hex = to_hex(&id);
        let uuid = pm_core::ids::to_uuid_text(&id);
        for given in [hex, uuid] {
            let body = encode_cancel_scan(given, "Camiseta equivocada".into()).unwrap();
            let req: CancelScanRequest = wire::decode("c", &body).unwrap();
            assert_eq!(req.client_scan_id, id);
        }
    }

    #[test]
    fn a_change_by_hand_keeps_its_request_id() {
        let id = new_request_id();
        let body = encode_points_adjustment(id.clone(), -10, "Se salió".into()).unwrap();
        let req: PointsAdjustment = wire::decode("p", &body).unwrap();
        assert_eq!((to_hex(&req.client_request_id), req.delta), (id, -10));
    }

    #[test]
    fn lists_decode_in_order() {
        let churches = vec![
            Church {
                id: 1,
                name: "Central".into(),
                address: None,
            },
            Church {
                id: 2,
                name: "Norte".into(),
                address: Some("Calle 1".into()),
            },
        ];
        let views = decode_churches(wire::encode("c", &churches).unwrap()).unwrap();
        assert_eq!(views.iter().map(|c| c.id).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(views[1].address.as_deref(), Some("Calle 1"));
    }
}
