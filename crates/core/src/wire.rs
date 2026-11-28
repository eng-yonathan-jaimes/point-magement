//! Messages between the apps and the server.
//!
//! Encoded as compact MessagePack [decision 26 in docs/implementation_plan.md]:
//!
//! - Struct fields go by **position**, not by name. `rmp_serde::to_vec`
//!   writes a struct as an array, so field names never cross the network.
//! - Ids and chip codes travel as raw bytes (`bin 8`), not as text.
//! - Times travel as whole milliseconds since the Unix epoch.
//! - Small enums travel as a single integer.
//!
//! Both ends must agree on field order. Every request carries
//! [`PROTOCOL_HEADER`] with [`PROTOCOL_VERSION`], and the server refuses a
//! mismatch with "Actualice la aplicación".
//!
//! The web admin panel keeps its own copy of every field order in
//! `apps/web/src/wire-schema.json`. A test in this file fails if the two
//! drift apart. **When you add, remove or reorder a field: bump
//! [`PROTOCOL_VERSION`] and update that file.**

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_repr::{Deserialize_repr, Serialize_repr};

use crate::error::{Error, Result};
use crate::ids::ClientScanId;

/// Wire protocol version. See the module docs before changing any type here.
pub const PROTOCOL_VERSION: u16 = 2;

/// Header every client request carries, holding [`PROTOCOL_VERSION`].
pub const PROTOCOL_HEADER: &str = "x-pm-protocol";

/// Header on every server response: server time in milliseconds, so any
/// answer, even an empty "not modified", refines a phone's clock.
pub const SERVER_TIME_HEADER: &str = "x-pm-server-time";

/// Media type of every request and response body.
pub const CONTENT_TYPE: &str = "application/msgpack";

/// Largest number of queued scans a phone sends in one request.
pub const MAX_SCAN_BATCH: usize = 50;

/// Encodes MessagePack bytes.
/// ScanBatch -> [0x92, 0x01, ...]
pub fn encode<T: Serialize>(what: &'static str, value: &T) -> Result<Vec<u8>> {
    rmp_serde::to_vec(value).map_err(|source| Error::Encode { what, source })
}

/// Decodes MessagePack bytes.
/// [0x92, 0x01, ...] -> ScanBatch
pub fn decode<T: for<'de> Deserialize<'de>>(what: &'static str, bytes: &[u8]) -> Result<T> {
    rmp_serde::from_slice(bytes).map_err(|source| Error::Decode { what, source })
}

/// A one-byte enum on the wire, with a default for [`Default`] derives.
macro_rules! wire_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $value:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize_repr, Deserialize_repr)]
        #[repr(u8)]
        pub enum $name {
            #[default]
            $($(#[$vmeta])* $variant = $value),+
        }
    };
}

// ================================================================ scanning

wire_enum!(
    /// How the participant code was read.
    Source {
        Nfc = 0,
        Qr = 1,
        /// The number printed on the shirt, keyed in by staff.
        Typed = 2,
    }
);

impl Source {
    /// Names SQL source.
    /// Source::Qr -> "qr"
    #[must_use]
    pub fn as_sql(self) -> &'static str {
        match self {
            Self::Nfc => "nfc",
            Self::Qr => "qr",
            Self::Typed => "typed",
        }
    }
}

/// One tap, as the phone recorded it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanRequest {
    #[serde(with = "bytes16")]
    pub client_scan_id: ClientScanId,
    /// The participant code, after the chip or QR payload has been opened.
    #[serde(with = "bytes16")]
    pub code: [u8; 16],
    pub source: Source,
    /// Tap time on the server's clock: the phone's clock plus its measured
    /// offset. This is the ranking key.
    pub tapped_at_ms: i64,
}

/// Scans sent together, oldest tap first. One tap is a batch of one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanBatch {
    pub scans: Vec<ScanRequest>,
}

wire_enum!(
    /// What happened to one scan. Mirrors the statuses of `record_scan`.
    ScanStatus {
        /// Points were awarded.
        Ok = 0,
        /// This person was already scanned in this activity. Nothing changed.
        Duplicate = 1,
        /// This exact scan was already stored; the original result is repeated.
        AlreadyProcessed = 2,
        /// No active participant has this code.
        UnknownCode = 3,
        /// No scan activity was running at the tap time.
        NoActiveActivity = 4,
    }
);

impl ScanStatus {
    /// Parses scan status.
    /// "duplicate" -> ScanStatus::Duplicate
    pub fn from_sql(text: &str) -> Result<Self> {
        Ok(match text {
            "ok" => Self::Ok,
            "duplicate" => Self::Duplicate,
            "already_processed" => Self::AlreadyProcessed,
            "unknown_code" => Self::UnknownCode,
            "no_active_activity" => Self::NoActiveActivity,
            other => return Err(Error::Invalid(format!("unknown scan status {other:?}"))),
        })
    }
}

/// The server's answer for one scan: everything the result card shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanResult {
    #[serde(with = "bytes16")]
    pub client_scan_id: ClientScanId,
    pub status: ScanStatus,
    pub participant_name: Option<String>,
    pub activity_name: Option<String>,
    pub previous_total: Option<i32>,
    pub points_awarded: Option<i32>,
    pub new_total: Option<i32>,
    /// Place in a ranked activity. Provisional until the ranking freezes.
    pub position: Option<i32>,
}

/// Answer to a [`ScanBatch`]: one result per scan in the same order, plus
/// what the scan screen needs so it never fetches anything separately.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanBatchResponse {
    pub results: Vec<ScanResult>,
    pub current: Option<CurrentActivity>,
    pub server_time_ms: i64,
}

// ============================================================== activities

wire_enum!(
    /// Which screen the phone shows while an activity runs.
    ActivityKind {
        /// Staff scan shirts; points go to each scanned person.
        Scan = 0,
        /// Staff type in one result per team.
        Team = 1,
    }
);

/// The activity running right now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrentActivity {
    pub id: i32,
    pub name: String,
    pub kind: ActivityKind,
    pub stage_name: String,
    pub started_at_ms: i64,
}

/// Answer to the idle "what is running now" check. When nothing changed the
/// server sends "not modified" with no body instead of this.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityStatus {
    pub current: Option<CurrentActivity>,
    pub server_time_ms: i64,
}

// ==================================================================== auth

wire_enum!(
    Role {
        Admin = 0,
        Staff = 1,
    }
);

wire_enum!(
    /// Extra rights an admin grants to a staff member.
    Permission {
        Scan = 0,
        RegisterParticipants = 1,
        ManualPoints = 2,
        ManageSchedule = 3,
    }
);

impl Permission {
    pub const ALL: [Self; 4] = [
        Self::Scan,
        Self::RegisterParticipants,
        Self::ManualPoints,
        Self::ManageSchedule,
    ];

    /// Names SQL permission.
    /// Permission::ManualPoints -> "manual_points"
    #[must_use]
    pub fn as_sql(self) -> &'static str {
        match self {
            Self::Scan => "scan",
            Self::RegisterParticipants => "register_participants",
            Self::ManualPoints => "manual_points",
            Self::ManageSchedule => "manage_schedule",
        }
    }

    /// Parses permission text.
    /// "scan" -> Permission::Scan
    pub fn from_sql(text: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.as_sql() == text)
            .ok_or_else(|| Error::Invalid(format!("unknown permission {text:?}")))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    /// Shown in the admin panel's session list, e.g. "Samsung A15".
    pub device_label: String,
}

/// Who is logged in, and what they may do.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Me {
    pub id: i32,
    pub display_name: String,
    pub role: Role,
    /// Empty for admins, who may do everything.
    pub permissions: Vec<Permission>,
    /// Argon2id hash of this user's access code, so the phone can unlock
    /// with no signal. `None` until an admin sets a code.
    pub access_code_hash: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginResponse {
    /// Bearer token for the `authorization` header.
    pub token: String,
    pub me: Me,
    pub server_time_ms: i64,
}

// ==================================================================== roster

/// One participant, as the phone caches it to show names with no signal.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterEntry {
    #[serde(with = "bytes16")]
    pub code: [u8; 16],
    pub number: i32,
    pub name: String,
    pub active: bool,
}

/// Participants changed since the version the phone already has.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterResponse {
    /// Pass back as `since` next time.
    pub version: i64,
    pub entries: Vec<RosterEntry>,
}

// ============================================================= team results

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LadderStep {
    pub position: i32,
    pub points: i32,
}

/// A result already entered for a team.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwardInfo {
    pub points: i32,
    pub position: Option<i32>,
    pub members: i32,
    pub by: String,
    pub at_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamCard {
    pub team_id: i32,
    pub name: String,
    pub members: i32,
    pub award: Option<AwardInfo>,
}

/// What the team results screen shows: the running team activity, its
/// placement ladder, and the teams this user may enter results for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamBoard {
    pub activity: Option<CurrentActivity>,
    pub ladder: Vec<LadderStep>,
    pub teams: Vec<TeamCard>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamAwardRequest {
    /// Minted on the client; a retried request is answered, not repeated.
    #[serde(with = "bytes16")]
    pub client_request_id: [u8; 16],
    pub activity_id: i32,
    pub team_id: i32,
    /// Finishing position from the ladder. Exactly one of `position` and
    /// `points` is set.
    pub position: Option<i32>,
    /// A typed number of points per member.
    pub points: Option<i32>,
}

wire_enum!(
    /// Mirrors the statuses of `award_team_points`.
    AwardStatus {
        Ok = 0,
        AlreadyProcessed = 1,
        AlreadyAwarded = 2,
        NotTeamActivity = 3,
        NotRunning = 4,
        WrongStage = 5,
        NotAssigned = 6,
        NoPointsForPosition = 7,
    }
);

impl AwardStatus {
    /// Parses award status.
    /// "already_awarded" -> AwardStatus::AlreadyAwarded
    pub fn from_sql(text: &str) -> Result<Self> {
        Ok(match text {
            "ok" => Self::Ok,
            "already_processed" => Self::AlreadyProcessed,
            "already_awarded" => Self::AlreadyAwarded,
            "not_team_activity" => Self::NotTeamActivity,
            "not_running" => Self::NotRunning,
            "wrong_stage" => Self::WrongStage,
            "not_assigned" => Self::NotAssigned,
            "no_points_for_position" => Self::NoPointsForPosition,
            other => return Err(Error::Invalid(format!("unknown award status {other:?}"))),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamAwardResponse {
    pub status: AwardStatus,
    /// The result now stored for the team, whether just entered or earlier.
    pub award: Option<AwardInfo>,
}

// ===================================================== live activity control

wire_enum!(
    /// Mirrors the statuses of `start_activity` and `end_activity`.
    ControlStatus {
        Ok = 0,
        AlreadyRunning = 1,
        AlreadyEnded = 2,
        OtherRunning = 3,
        NotRunning = 4,
    }
);

impl ControlStatus {
    /// Parses control status.
    /// "other_running" -> ControlStatus::OtherRunning
    pub fn from_sql(text: &str) -> Result<Self> {
        Ok(match text {
            "ok" => Self::Ok,
            "already_running" => Self::AlreadyRunning,
            "already_ended" => Self::AlreadyEnded,
            "other_running" => Self::OtherRunning,
            "not_running" => Self::NotRunning,
            other => return Err(Error::Invalid(format!("unknown control status {other:?}"))),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlResponse {
    pub status: ControlStatus,
    pub current: Option<CurrentActivity>,
}

// ================================================================ schedule

wire_enum!(
    Grouping {
        Individual = 0,
        Blocks = 1,
        LastDigit = 2,
        EvenOdd = 3,
    }
);

impl Grouping {
    /// Names SQL grouping.
    /// Grouping::EvenOdd -> "even_odd"
    #[must_use]
    pub fn as_sql(self) -> &'static str {
        match self {
            Self::Individual => "individual",
            Self::Blocks => "blocks",
            Self::LastDigit => "last_digit",
            Self::EvenOdd => "even_odd",
        }
    }

    /// Parses grouping text.
    /// "last_digit" -> Grouping::LastDigit
    pub fn from_sql(text: &str) -> Result<Self> {
        Ok(match text {
            "individual" => Self::Individual,
            "blocks" => Self::Blocks,
            "last_digit" => Self::LastDigit,
            "even_odd" => Self::EvenOdd,
            other => return Err(Error::Invalid(format!("unknown grouping {other:?}"))),
        })
    }
}

wire_enum!(
    /// How a contest scores. The admin screens treat a contest and its one
    /// activity as a single item [decision 19].
    ContestKind {
        RankedScan = 0,
        FixedScan = 1,
        Team = 2,
    }
);

impl From<ContestKind> for ActivityKind {
    /// Which phone screen a contest needs.
    /// ContestKind::Team -> ActivityKind::Team; either scan -> Scan
    fn from(kind: ContestKind) -> Self {
        match kind {
            ContestKind::Team => Self::Team,
            ContestKind::RankedScan | ContestKind::FixedScan => Self::Scan,
        }
    }
}

impl ContestKind {
    /// Names SQL scoring.
    /// ContestKind::Team -> "manual"
    #[must_use]
    pub fn as_sql(self) -> &'static str {
        match self {
            Self::RankedScan => "ranked_scan",
            Self::FixedScan => "fixed_scan",
            Self::Team => "manual",
        }
    }

    /// Parses scoring mode.
    /// "ranked_scan" -> ContestKind::RankedScan
    pub fn from_sql(text: &str) -> Result<Self> {
        Ok(match text {
            "ranked_scan" => Self::RankedScan,
            "fixed_scan" => Self::FixedScan,
            "manual" => Self::Team,
            other => return Err(Error::Invalid(format!("unknown scoring mode {other:?}"))),
        })
    }
}

wire_enum!(
    RunState {
        Pending = 0,
        Running = 1,
        Ended = 2,
    }
);

impl RunState {
    /// Parses run state.
    /// "running" -> RunState::Running
    pub fn from_sql(text: &str) -> Result<Self> {
        Ok(match text {
            "pending" => Self::Pending,
            "running" => Self::Running,
            "ended" => Self::Ended,
            other => return Err(Error::Invalid(format!("unknown activity state {other:?}"))),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamView {
    pub id: i32,
    pub name: String,
    pub members: i32,
}

/// A contest and its single activity, as one item.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContestView {
    pub id: i32,
    pub activity_id: i32,
    pub name: String,
    pub description: Option<String>,
    pub sort_order: i32,
    pub kind: ContestKind,
    /// Scan ladder for ranked scans, placement ladder for team contests.
    pub ladder: Vec<LadderStep>,
    pub fixed_points: Option<i32>,
    pub default_points: i32,
    pub planned_start_ms: Option<i64>,
    pub state: RunState,
    pub started_at_ms: Option<i64>,
    pub ended_at_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageView {
    pub id: i32,
    pub name: String,
    pub sort_order: i32,
    pub grouping: Grouping,
    pub block_size: Option<i32>,
    pub teams: Vec<TeamView>,
    pub contests: Vec<ContestView>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub stages: Vec<StageView>,
    pub current: Option<CurrentActivity>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageInput {
    pub name: String,
    pub sort_order: i32,
    pub grouping: Grouping,
    pub block_size: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContestInput {
    pub stage_id: i32,
    pub name: String,
    pub description: Option<String>,
    pub sort_order: i32,
    pub kind: ContestKind,
    /// Points by position, 1st first.
    pub ladder: Vec<i32>,
    pub fixed_points: Option<i32>,
    pub default_points: i32,
    pub planned_start_ms: Option<i64>,
}

// ============================================================ participants

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Church {
    pub id: i32,
    pub name: String,
    pub address: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChurchInput {
    pub name: String,
    pub address: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    pub id: i32,
    pub number: i32,
    pub first_name: String,
    pub last_name: String,
    pub age: Option<i32>,
    pub church_id: Option<i32>,
    pub active: bool,
    pub total: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticipantInput {
    /// `None` on create assigns the next free number.
    pub number: Option<i32>,
    pub first_name: String,
    pub last_name: String,
    pub age: Option<i32>,
    pub church_id: Option<i32>,
    pub active: bool,
}

/// A CSV or XLSX file to import.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRequest {
    pub file_name: String,
    #[serde(with = "serde_bytes_vec")]
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportResponse {
    /// Rows imported. Zero whenever `errors` is not empty: an import is all
    /// or nothing.
    pub imported: i32,
    /// Spanish messages, each naming its row.
    pub errors: Vec<String>,
}

/// What deleting a participant did. The one with the highest number takes
/// the deleted number, so numbers stay 1..N.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticipantDeleted {
    /// The number that was deleted, and that `moved_name` now has.
    pub number: i32,
    /// Who moved into it, if anyone: they need a new printed carnet.
    pub moved_name: Option<String>,
    /// The number they had before.
    pub moved_from: Option<i32>,
}

/// What goes on a participant's chip and QR code.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagResponse {
    pub number: i32,
    pub name: String,
    /// The sealed payload to write to the NFC chip.
    #[serde(with = "serde_bytes_vec")]
    pub payload: Vec<u8>,
    /// The same payload as text, for the QR code.
    pub qr_text: String,
}

// =========================================================== registrations
//
// The sign-up workbook, loaded by an admin (migrations/0010). Admins only:
// it holds health and contact data, minors' included.

/// One registration form, linked to its participant when matched.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    pub id: i32,
    pub participant_id: Option<i32>,
    /// The linked participant's number.
    pub number: Option<i32>,
    /// "2026-10-22 08:31", the form's local time.
    pub submitted_at: Option<String>,
    pub email: Option<String>,
    pub filled_by: Option<String>,
    pub first_name: String,
    pub last_name: Option<String>,
    pub sex: Option<String>,
    pub doc_type: Option<String>,
    pub doc_number: Option<String>,
    pub birthplace: Option<String>,
    /// "2010-02-12".
    pub birth_date: Option<String>,
    pub age: Option<i32>,
    pub address: Option<String>,
    pub phone: Option<String>,
    pub shirt_size: Option<String>,
    pub health_insurance: Option<String>,
    pub blood_type: Option<String>,
    pub allergies: Option<String>,
    pub medication: Option<String>,
    pub church: Option<String>,
    pub pastor: Option<String>,
    pub youth_leader: Option<String>,
    pub accepts_rules: Option<String>,
    pub guardian_name: Option<String>,
    pub guardian_doc_type: Option<String>,
    pub guardian_doc_number: Option<String>,
    pub guardian_authorizes: Option<String>,
    /// Link to the photo of the guardian's ID.
    pub guardian_doc_photo: Option<String>,
}

/// A minor's guardian permit being followed up.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardianPermit {
    pub id: i32,
    pub participant_id: Option<i32>,
    pub number: Option<i32>,
    pub first_name: String,
    pub last_name: Option<String>,
    pub age: Option<i32>,
    pub church: Option<String>,
    pub pastor: Option<String>,
    pub leader: Option<String>,
    pub conditions: Option<String>,
    pub guardian_name: Option<String>,
    pub guardian_doc_type: Option<String>,
    pub guardian_doc_number: Option<String>,
    pub authorizes: Option<String>,
    /// "done", "asked", "waiting", "no need", as written in the workbook.
    pub status: Option<String>,
}

/// A name on a plain list: who withdrew, the staff.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedRow {
    pub id: i32,
    pub name: String,
}

/// A staff member and what they do at the event, for their carnet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaffMember {
    pub id: i32,
    pub name: String,
    /// Any of STAFF_ROLES in crates/server/src/routes/registrations.rs,
    /// in that order.
    pub roles: Vec<String>,
    /// The zone they serve in, 1 to 99: the "ZONA 6" on their carnet.
    pub zone: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeItem {
    pub sex: Option<String>,
    pub size: Option<String>,
}

/// One reply to the shirt size sheet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeReply {
    pub id: i32,
    pub submitted_at: Option<String>,
    pub email: Option<String>,
    pub filled_by: Option<String>,
    pub items: Vec<SizeItem>,
}

/// Everything loaded from the workbook, for the admin's page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationBook {
    pub registrations: Vec<Registration>,
    pub permits: Vec<GuardianPermit>,
    pub withdrawn: Vec<NamedRow>,
    pub staff: Vec<StaffMember>,
    pub size_replies: Vec<SizeReply>,
}

/// What an upload of the workbook loaded.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationImportResponse {
    pub registrations: i32,
    /// Registrations matched to a participant.
    pub linked: i32,
    pub permits: i32,
    pub withdrawn: i32,
    pub staff: i32,
    pub size_replies: i32,
    /// Spanish notes: rows not linked, sheets not found.
    pub notes: Vec<String>,
}

// =================================================================== users

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: i32,
    pub username: String,
    pub first_name: String,
    pub last_name: String,
    pub role: Role,
    pub active: bool,
    pub permissions: Vec<Permission>,
    pub has_access_code: bool,
    /// Teams this staff member may enter results for, across all stages.
    pub team_ids: Vec<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserInput {
    pub username: String,
    pub first_name: String,
    pub last_name: String,
    pub role: Role,
    pub active: bool,
    pub permissions: Vec<Permission>,
    /// Set to change; `None` keeps the current one. Required on create.
    pub password: Option<String>,
    /// Set to change; `None` keeps the current one.
    pub access_code: Option<String>,
    pub team_ids: Vec<i32>,
}

// ============================================================= leaderboard

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaderRow {
    pub rank: i32,
    pub number: i32,
    /// First name and last initial only [decision 12].
    pub name: String,
    pub total: i32,
    pub won: i32,
    pub lost: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leaderboard {
    pub rows: Vec<LeaderRow>,
    pub participants: i32,
}

// ========================================================= points by hand

wire_enum!(
    /// Where a row of the points ledger came from.
    EntrySource {
        Nfc = 0,
        Qr = 1,
        Typed = 2,
        /// Added or removed by hand, including a cancelled scan's removal.
        Manual = 3,
        /// Automatic corrections, such as re-ranking after a late scan.
        System = 4,
    }
);

impl EntrySource {
    /// Reads a database source.
    /// "typed" -> EntrySource::Typed
    pub fn from_sql(text: &str) -> Result<Self> {
        Ok(match text {
            "nfc" => Self::Nfc,
            "qr" => Self::Qr,
            "typed" => Self::Typed,
            "manual" => Self::Manual,
            "system" => Self::System,
            other => return Err(Error::Invalid(format!("unknown point source {other:?}"))),
        })
    }
}

/// One row of a participant's points ledger.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointEntry {
    /// The ledger row. Newer rows have larger ids, so a client holding rows
    /// up to one asks only for those after it.
    pub id: i64,
    pub at_ms: i64,
    /// Positive when points were added, negative when removed.
    pub delta: i32,
    /// What was asked, when less was applied: a removal stopped at zero.
    pub requested: Option<i32>,
    pub total_after: i32,
    pub source: EntrySource,
    pub activity: Option<String>,
    pub position: Option<i32>,
    /// Who did it: the staff member who scanned, awarded or adjusted.
    pub by: String,
    pub reason: Option<String>,
    /// The scan this row recorded, while it can still be cancelled.
    #[serde(with = "opt_bytes16")]
    pub cancel_scan: Option<[u8; 16]>,
    /// This row's scan was cancelled later.
    pub cancelled: bool,
}

/// A participant's points ledger, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointHistory {
    pub total: i32,
    pub entries: Vec<PointEntry>,
    /// Changes whenever rows already sent change: a scan cancelled, an
    /// activity reset or deleted. Sent back with `after`, it gets only the
    /// rows added since; once it has changed, the whole history again.
    pub revision: i64,
}

/// Points added (positive `delta`) or removed (negative) by hand.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointsAdjustment {
    /// Minted by the client: a copy of the same request counts once.
    #[serde(with = "bytes16")]
    pub client_request_id: [u8; 16],
    pub delta: i32,
    pub reason: String,
}

/// What a change by hand did. `applied` is less than `requested` when a
/// removal stopped at zero [decision 4].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointsAdjusted {
    pub requested: i32,
    pub applied: i32,
    pub new_total: i32,
}

/// Cancel a scan recorded by mistake [decision 20].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelScanRequest {
    #[serde(with = "bytes16")]
    pub client_scan_id: [u8; 16],
    pub reason: String,
}

wire_enum!(
    CancelStatus {
        Ok = 0,
        AlreadyCancelled = 1,
    }
);

impl CancelStatus {
    /// Parses `cancel_scan`'s status.
    /// "already_cancelled" -> CancelStatus::AlreadyCancelled
    pub fn from_sql(text: &str) -> Result<Self> {
        Ok(match text {
            "ok" => Self::Ok,
            "already_cancelled" => Self::AlreadyCancelled,
            other => return Err(Error::Invalid(format!("unknown cancel status {other:?}"))),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelScanResponse {
    pub status: CancelStatus,
    /// Points taken back from the participant.
    pub removed: i32,
    pub new_total: i32,
}

// ======================================================= sessions and audit

/// A device where a user is logged in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: i64,
    /// The phone model, or the browser's description of itself.
    pub device: String,
    pub created_ms: i64,
    pub last_seen_ms: i64,
    /// The session making this request.
    pub current: bool,
}

/// One entry of the general audit log, already put in words.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub id: i64,
    pub at_ms: i64,
    /// Who did it; `None` for the system.
    pub by: Option<String>,
    /// Spanish, e.g. "Inició «Carrera de relevos»".
    pub what: String,
}

/// One row of the points ledger of everyone, newest first. Pages go by
/// `entry.id`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointFeedEntry {
    pub participant_id: i32,
    /// "#12 Ana Gómez".
    pub participant: String,
    pub entry: PointEntry,
}

// ================================================================= reports

/// A church's standing: everyone active from it, added up.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChurchStanding {
    /// "Sin iglesia" gathers participants with none.
    pub name: String,
    pub participants: i32,
    pub total: i32,
    /// Its highest scorer, "#12 Ana Gómez".
    pub best: Option<String>,
    pub best_total: i32,
}

/// The event in numbers, for the reports page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventSummary {
    /// Active participants.
    pub participants: i32,
    /// Points everyone active holds now.
    pub points: i32,
    pub activities_done: i32,
    pub activities_total: i32,
    /// Scans that stand (not cancelled).
    pub scans: i32,
    pub team_results: i32,
    /// Highest total first.
    pub churches: Vec<ChurchStanding>,
}

// ================================================================ generic

/// Id of something just created.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub id: i32,
}

/// Body of any failed request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// Stable token for the client to branch on, e.g. `protocol_mismatch`.
    pub code: String,
    /// Spanish text safe to show staff.
    pub message: String,
}

// ========================================================= byte codecs

/// Serialize `[u8; 16]` as MessagePack `bin 8` (18 bytes on the wire) rather
/// than as an array of 16 integers (up to 33 bytes).
mod bytes16 {
    use super::{Deserializer, Serializer, Visitor, de};

    /// Writes 16 bytes.
    /// [u8; 16] -> bin 8 (18 bytes)
    pub fn serialize<S: Serializer>(value: &[u8; 16], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(value)
    }

    /// Reads 16 bytes.
    /// bin 8 (18 bytes) -> [u8; 16]
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 16], D::Error> {
        struct Sixteen;

        impl<'de> Visitor<'de> for Sixteen {
            type Value = [u8; 16];

            /// Describes expected input.
            /// -> "16 bytes"
            fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str("exactly 16 bytes")
            }

            /// Accepts byte string.
            /// b"...16 bytes" -> [u8; 16]
            fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<Self::Value, E> {
                v.try_into().map_err(|_| E::invalid_length(v.len(), &self))
            }

            /// Accepts number array.
            /// [1, 2, ...16 numbers] -> [u8; 16]
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = [0u8; 16];
                for (i, slot) in out.iter_mut().enumerate() {
                    *slot = seq
                        .next_element()?
                        .ok_or_else(|| de::Error::invalid_length(i, &self))?;
                }
                Ok(out)
            }
        }

        d.deserialize_bytes(Sixteen)
    }
}

/// Serialize `Option<[u8; 16]>` as MessagePack `bin 8`, or nil.
mod opt_bytes16 {
    use super::{Deserialize, Deserializer, Serializer};

    /// Writes 16 bytes or nil.
    /// Some([u8; 16]) -> bin 8, None -> nil
    #[allow(clippy::ref_option)] // serde's `with` passes `&Option<T>`
    pub fn serialize<S: Serializer>(value: &Option<[u8; 16]>, s: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(v) => s.serialize_bytes(v),
            None => s.serialize_none(),
        }
    }

    /// Reads 16 bytes or nil.
    /// nil -> None, bin 8 -> Some([u8; 16])
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 16]>, D::Error> {
        #[derive(Deserialize)]
        struct Sixteen(#[serde(with = "super::bytes16")] [u8; 16]);
        Ok(Option::<Sixteen>::deserialize(d)?.map(|s| s.0))
    }
}

/// Serialize `Vec<u8>` as MessagePack `bin`, not as an array of integers.
mod serde_bytes_vec {
    use super::{Deserializer, Serializer, Visitor, de};

    /// Writes byte blob.
    /// vec![1, 2, 3] -> bin [01 02 03]
    #[allow(clippy::ptr_arg)] // serde's `with` passes `&Vec<u8>`
    pub fn serialize<S: Serializer>(value: &Vec<u8>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(value)
    }

    /// Reads byte blob.
    /// bin [01 02 03] -> vec![1, 2, 3]
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        struct Bytes;

        impl<'de> Visitor<'de> for Bytes {
            type Value = Vec<u8>;

            /// Describes expected input.
            /// -> "bytes"
            fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str("bytes")
            }

            /// Accepts borrowed bytes.
            /// &[1, 2, 3] -> vec![1, 2, 3]
            fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<Self::Value, E> {
                Ok(v.to_vec())
            }

            /// Accepts owned bytes.
            /// Vec[1, 2, 3] -> vec![1, 2, 3]
            fn visit_byte_buf<E: de::Error>(self, v: Vec<u8>) -> Result<Self::Value, E> {
                Ok(v)
            }

            /// Accepts number array.
            /// [1, 2, 3] -> vec![1, 2, 3]
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(b) = seq.next_element()? {
                    out.push(b);
                }
                Ok(out)
            }
        }

        d.deserialize_byte_buf(Bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_scan() -> ScanRequest {
        ScanRequest {
            client_scan_id: crate::ids::new_client_scan_id(),
            code: [0xab; 16],
            source: Source::Nfc,
            tapped_at_ms: 1_795_000_000_123,
        }
    }

    #[test]
    fn a_scan_batch_round_trips() {
        let batch = ScanBatch {
            scans: vec![sample_scan(), sample_scan()],
        };
        let bytes = encode("ScanBatch", &batch).unwrap();
        assert_eq!(decode::<ScanBatch>("ScanBatch", &bytes).unwrap(), batch);
    }

    #[test]
    fn a_response_round_trips() {
        let resp = ScanBatchResponse {
            results: vec![ScanResult {
                client_scan_id: [7; 16],
                status: ScanStatus::Ok,
                participant_name: Some("Ana Gómez".into()),
                activity_name: Some("Carrera".into()),
                previous_total: Some(40),
                points_awarded: Some(10),
                new_total: Some(50),
                position: Some(1),
            }],
            current: Some(CurrentActivity {
                id: 3,
                name: "Carrera".into(),
                kind: ActivityKind::Scan,
                stage_name: "Etapa 1".into(),
                started_at_ms: 1_795_000_000_000,
            }),
            server_time_ms: 1_795_000_000_500,
        };
        let bytes = encode("ScanBatchResponse", &resp).unwrap();
        assert_eq!(
            decode::<ScanBatchResponse>("ScanBatchResponse", &bytes).unwrap(),
            resp
        );
    }

    #[test]
    fn byte_vectors_travel_as_bin() {
        let req = ImportRequest {
            file_name: "a.csv".into(),
            bytes: vec![200; 100],
        };
        let bytes = encode("ImportRequest", &req).unwrap();
        // bin 8 header plus 100 bytes, not 100 two-byte integers.
        assert!(bytes.len() < 115, "{} bytes", bytes.len());
        assert_eq!(
            decode::<ImportRequest>("ImportRequest", &bytes).unwrap(),
            req
        );
    }

    /// The plan promises a scan of about 45 bytes. Hold the code to it, so a
    /// careless change to the encoding shows up here and not on a slow
    /// connection at the venue.
    #[test]
    fn a_single_scan_stays_small() {
        let batch = ScanBatch {
            scans: vec![sample_scan()],
        };
        let bytes = encode("ScanBatch", &batch).unwrap();
        assert!(
            bytes.len() <= 50,
            "one scan encoded to {} bytes; the budget is 50",
            bytes.len()
        );
    }

    #[test]
    fn no_field_names_cross_the_wire() {
        let bytes = encode("ScanRequest", &sample_scan()).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("tapped_at"), "fields must go by position");
    }

    #[test]
    fn a_short_id_is_refused() {
        // A 3-byte bin where the 16-byte scan id belongs.
        let broken = [0x94, 0xc4, 0x03, 1, 2, 3, 0xc4, 0x10];
        assert!(decode::<ScanRequest>("ScanRequest", &broken).is_err());
    }

    #[test]
    fn rubbish_is_an_error_not_a_panic() {
        assert!(decode::<ScanBatch>("ScanBatch", &[0xc1, 0xff, 0x00]).is_err());
    }

    #[test]
    fn every_sql_status_maps() {
        for s in [
            "ok",
            "duplicate",
            "already_processed",
            "unknown_code",
            "no_active_activity",
        ] {
            ScanStatus::from_sql(s).unwrap();
        }
        assert!(ScanStatus::from_sql("nonsense").is_err());
        for p in Permission::ALL {
            assert_eq!(Permission::from_sql(p.as_sql()).unwrap(), p);
        }
        for k in [
            ContestKind::RankedScan,
            ContestKind::FixedScan,
            ContestKind::Team,
        ] {
            assert_eq!(ContestKind::from_sql(k.as_sql()).unwrap(), k);
        }
    }

    // ------------------------------------------- the web panel's field lists

    /// Field names of `T` in wire order, read from a named encoding.
    fn fields<T: Serialize + Default>() -> Vec<String> {
        let bytes = rmp_serde::to_vec_named(&T::default()).unwrap();
        match rmpv::decode::read_value(&mut bytes.as_slice()).unwrap() {
            rmpv::Value::Map(entries) => entries
                .into_iter()
                .map(|(k, _)| k.as_str().unwrap().to_owned())
                .collect(),
            other => panic!("expected a map, got {other:?}"),
        }
    }

    /// The web panel encodes and decodes by position using the field lists
    /// in `apps/web/src/wire-schema.json`. If a struct here changes and that
    /// file does not, the panel would silently misread data. This test is
    /// what stops that.
    #[test]
    fn the_web_panel_agrees_on_every_field_order() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../apps/web/src/wire-schema.json"
        );
        let text = std::fs::read_to_string(path).expect("apps/web/src/wire-schema.json");
        let schema: std::collections::BTreeMap<String, Vec<String>> =
            serde_json::from_str(&text).expect("wire-schema.json is valid JSON");

        let mut expected = std::collections::BTreeMap::new();
        macro_rules! record {
            ($($t:ident),+ $(,)?) => { $( expected.insert(stringify!($t).to_owned(), fields::<$t>()); )+ };
        }
        record!(
            ScanRequest,
            ScanBatch,
            ScanResult,
            ScanBatchResponse,
            CurrentActivity,
            ActivityStatus,
            LoginRequest,
            Me,
            LoginResponse,
            RosterEntry,
            RosterResponse,
            LadderStep,
            AwardInfo,
            TeamCard,
            TeamBoard,
            TeamAwardRequest,
            TeamAwardResponse,
            ControlResponse,
            TeamView,
            ContestView,
            StageView,
            Schedule,
            StageInput,
            ContestInput,
            Church,
            ChurchInput,
            Participant,
            ParticipantInput,
            ImportRequest,
            ImportResponse,
            ParticipantDeleted,
            TagResponse,
            Registration,
            GuardianPermit,
            NamedRow,
            StaffMember,
            SizeItem,
            SizeReply,
            RegistrationBook,
            RegistrationImportResponse,
            User,
            UserInput,
            LeaderRow,
            Leaderboard,
            PointEntry,
            PointHistory,
            PointsAdjustment,
            PointsAdjusted,
            CancelScanRequest,
            CancelScanResponse,
            SessionInfo,
            AuditEntry,
            PointFeedEntry,
            ChurchStanding,
            EventSummary,
            Saved,
            ErrorBody,
        );

        let web: std::collections::BTreeMap<String, Vec<String>> = schema
            .into_iter()
            .map(|(k, v)| {
                (
                    k,
                    v.into_iter()
                        .map(|f| f.split(':').next().unwrap().to_owned())
                        .collect(),
                )
            })
            .collect();

        for (name, want) in &expected {
            let got = web.get(name);
            assert_eq!(
                got,
                Some(want),
                "apps/web/src/wire-schema.json is out of date for {name}"
            );
        }
        for name in web.keys() {
            assert!(
                expected.contains_key(name),
                "wire-schema.json lists {name}, which is not a wire type"
            );
        }
    }

    /// Real encoded messages for the web panel's own test
    /// (`apps/web/src/wire.test.ts`), which decodes each one and encodes it
    /// back byte for byte. That proves the TypeScript codec, not just the
    /// field lists. Regenerate with `PM_UPDATE_FIXTURES=1 cargo test`.
    #[test]
    #[allow(clippy::too_many_lines)] // sample data, one value per wire type
    fn web_fixtures_are_current() {
        fn fixture<T: Serialize>(name: &'static str, value: &T) -> serde_json::Value {
            serde_json::json!({
                "type": name,
                "hex": crate::ids::to_hex(&encode(name, value).unwrap()),
                "value": value,
            })
        }

        let current = CurrentActivity {
            id: 7,
            name: "Carrera de relevos".into(),
            kind: ActivityKind::Team,
            stage_name: "Etapa 1".into(),
            started_at_ms: 1_795_000_000_000,
        };
        let fixtures = serde_json::Value::Array(vec![
            fixture(
                "Schedule",
                &Schedule {
                    stages: vec![StageView {
                        id: 1,
                        name: "Etapa 1".into(),
                        sort_order: 1,
                        grouping: Grouping::Blocks,
                        block_size: Some(20),
                        teams: vec![TeamView {
                            id: 3,
                            name: "1–20".into(),
                            members: 20,
                        }],
                        contests: vec![ContestView {
                            id: 4,
                            activity_id: 7,
                            name: "Carrera de relevos".into(),
                            description: None,
                            sort_order: 1,
                            kind: ContestKind::Team,
                            ladder: vec![LadderStep {
                                position: 1,
                                points: 50,
                            }],
                            fixed_points: None,
                            default_points: 1,
                            planned_start_ms: Some(1_794_999_000_000),
                            state: RunState::Running,
                            started_at_ms: Some(1_795_000_000_000),
                            ended_at_ms: None,
                        }],
                    }],
                    current: Some(current.clone()),
                },
            ),
            fixture(
                "TeamBoard",
                &TeamBoard {
                    activity: Some(current),
                    ladder: vec![
                        LadderStep {
                            position: 1,
                            points: 50,
                        },
                        LadderStep {
                            position: 2,
                            points: 40,
                        },
                    ],
                    teams: vec![
                        TeamCard {
                            team_id: 3,
                            name: "1–20".into(),
                            members: 20,
                            award: None,
                        },
                        TeamCard {
                            team_id: 4,
                            name: "21–40".into(),
                            members: 19,
                            award: Some(AwardInfo {
                                points: 50,
                                position: Some(1),
                                members: 19,
                                by: "Ana Gómez".into(),
                                at_ms: 1_795_000_100_000,
                            }),
                        },
                    ],
                },
            ),
            fixture(
                "TagResponse",
                &TagResponse {
                    number: 27,
                    name: "Ana Gómez".into(),
                    payload: (0..46).collect(),
                    qr_text: "UAE".into(),
                },
            ),
            fixture(
                "TeamAwardRequest",
                &TeamAwardRequest {
                    client_request_id: [9; 16],
                    activity_id: 7,
                    team_id: 3,
                    position: None,
                    points: Some(35),
                },
            ),
            fixture(
                "User",
                &User {
                    id: 2,
                    username: "samuel".into(),
                    first_name: "Samuel".into(),
                    last_name: "Pérez".into(),
                    role: Role::Staff,
                    active: true,
                    permissions: vec![Permission::Scan, Permission::ManageSchedule],
                    has_access_code: true,
                    team_ids: vec![3, 14],
                },
            ),
            fixture(
                "Leaderboard",
                &Leaderboard {
                    rows: vec![LeaderRow {
                        rank: 1,
                        number: 27,
                        name: "Ana G.".into(),
                        total: 140,
                        won: 145,
                        lost: 5,
                    }],
                    participants: 300,
                },
            ),
            fixture(
                "PointHistory",
                &PointHistory {
                    total: 35,
                    entries: vec![
                        PointEntry {
                            id: 912,
                            at_ms: 1_795_000_090_000,
                            delta: -5,
                            requested: Some(10),
                            total_after: 35,
                            source: EntrySource::Manual,
                            activity: None,
                            position: None,
                            by: "Ada Admin".into(),
                            reason: Some("Se salió de la fila".into()),
                            cancel_scan: None,
                            cancelled: false,
                        },
                        PointEntry {
                            id: 37,
                            at_ms: 1_795_000_000_000,
                            delta: 40,
                            requested: None,
                            total_after: 40,
                            source: EntrySource::Typed,
                            activity: Some("Carrera de relevos".into()),
                            position: Some(2),
                            by: "Luis Pérez".into(),
                            reason: None,
                            cancel_scan: Some([9; 16]),
                            cancelled: false,
                        },
                    ],
                    revision: 4,
                },
            ),
        ]);

        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../apps/web/src/wire-fixtures.json"
        );
        let text = serde_json::to_string_pretty(&fixtures).unwrap() + "\n";
        if std::env::var_os("PM_UPDATE_FIXTURES").is_some() {
            std::fs::write(path, &text).unwrap();
        }
        let on_disk = std::fs::read_to_string(path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert_eq!(
            on_disk, text,
            "apps/web/src/wire-fixtures.json is stale; run PM_UPDATE_FIXTURES=1 cargo test"
        );
    }
}
