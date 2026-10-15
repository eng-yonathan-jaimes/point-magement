//! Codecs for the admin screens on the phone: the live program, the
//! leaderboard, participants and churches. Every rule stays on the server;
//! this only turns its answers into Kotlin records, and Kotlin's input into
//! request bodies.

use pm_core::wire::{
    self, Church, ChurchInput, ContestKind, ControlResponse, ControlStatus, Leaderboard,
    Participant, ParticipantInput, RunState, Saved, Schedule,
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

#[cfg(test)]
mod tests {
    use super::*;
    use pm_core::wire::{ContestView, StageView};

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
