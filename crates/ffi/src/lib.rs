//! UniFFI surface for the Android scanning app.
//!
//! Kotlin owns the NFC reader, the camera, the HTTP client and the screens.
//! This layer owns what must be exactly right: opening chip payloads, the
//! durable outbox, the wire encoding, and the clock correction that decides
//! rankings.
//!
//! The network stays in Kotlin. Rust hands over the bytes to send and takes
//! the bytes that came back, so no async runtime crosses the boundary.
//!
//! Typical scan:
//!
//! ```text
//! tag read ─▶ read_chip(payload) ─▶ enqueue(code, Nfc, since boot, wall) ─▶ show name
//!                                                                          │
//! next_batch_body() ─▶ OkHttp POST ─▶ apply_response(body) ─▶ show points
//! ```

// UniFFI-exported methods have to take owned values. The generated
// scaffolding materialises each argument out of the FFI buffer immediately
// before the call, so there is no longer-lived borrow to hand over, and
// switching a parameter to `&str` would simply fail to generate.
#![allow(clippy::needless_pass_by_value)]

use std::sync::{Mutex, MutexGuard};

use pm_core::chip::{ChipKey, Keyring};
use pm_core::clock::{ClockOffset, ClockSync};
use pm_core::ids::{from_hex16, new_client_scan_id, to_hex, to_uuid_text};
use pm_core::outbox::Outbox;
use pm_core::wire::{
    self, ActivityKind, ActivityStatus, AwardInfo, AwardStatus, CurrentActivity, ErrorBody,
    LoginRequest, LoginResponse, Me, Permission, Role, RosterResponse, ScanBatchResponse,
    ScanRequest, ScanResult, ScanStatus, Source, TagResponse, TeamAwardRequest, TeamAwardResponse,
    TeamBoard,
};

uniffi::setup_scaffolding!();

mod admin;

// ----------------------------------------------------------------- errors

/// Errors crossing into Kotlin. Coarse on purpose: Kotlin needs to know
/// whether to tell staff, retry, or report a bug.
///
/// The text field is `detail`, not `message`: in Kotlin every exception
/// already has a `message`, and a field of that name fails to compile.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    /// The tag or QR code is not a valid participant payload.
    #[error("{detail}")]
    BadTag { detail: String },

    /// The phone's local storage failed.
    #[error("storage: {detail}")]
    Storage { detail: String },

    /// A server answer could not be read, usually a version mismatch.
    #[error("protocol: {detail}")]
    Protocol { detail: String },
}

impl From<pm_core::Error> for FfiError {
    /// Converts core error.
    /// Error::Chip("wrong length") -> FfiError::BadTag
    fn from(e: pm_core::Error) -> Self {
        let detail = e.to_string();
        match e {
            pm_core::Error::Chip(_) | pm_core::Error::Invalid(_) => Self::BadTag { detail },
            pm_core::Error::Encode { .. } | pm_core::Error::Decode { .. } => {
                Self::Protocol { detail }
            }
            _ => Self::Storage { detail },
        }
    }
}

// ------------------------------------------------------------ Kotlin types

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ScanSource {
    Nfc,
    Qr,
    /// The shirt number, keyed in when neither chip nor QR can be read.
    Typed,
}

impl From<ScanSource> for Source {
    /// Converts scan source.
    /// ScanSource::Qr -> Source::Qr
    fn from(s: ScanSource) -> Self {
        match s {
            ScanSource::Nfc => Self::Nfc,
            ScanSource::Qr => Self::Qr,
            ScanSource::Typed => Self::Typed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ScanOutcome {
    Ok,
    Duplicate,
    AlreadyProcessed,
    UnknownCode,
    NoActiveActivity,
}

impl From<ScanStatus> for ScanOutcome {
    /// Converts scan status.
    /// ScanStatus::Duplicate -> ScanOutcome::Duplicate
    fn from(s: ScanStatus) -> Self {
        match s {
            ScanStatus::Ok => Self::Ok,
            ScanStatus::Duplicate => Self::Duplicate,
            ScanStatus::AlreadyProcessed => Self::AlreadyProcessed,
            ScanStatus::UnknownCode => Self::UnknownCode,
            ScanStatus::NoActiveActivity => Self::NoActiveActivity,
        }
    }
}

/// One chip key, as shipped in the app.
#[derive(Clone, Debug, uniffi::Record)]
pub struct ChipKeyInput {
    pub version: u8,
    /// 32 bytes.
    pub key: Vec<u8>,
}

/// The result card for one scan.
#[derive(Clone, Debug, uniffi::Record)]
pub struct ScanView {
    pub client_scan_id: String,
    pub outcome: ScanOutcome,
    pub participant_name: Option<String>,
    pub activity_name: Option<String>,
    pub previous_total: Option<i32>,
    pub points_awarded: Option<i32>,
    pub new_total: Option<i32>,
    pub position: Option<i32>,
}

impl From<&ScanResult> for ScanView {
    /// Builds result card.
    /// &ScanResult -> ScanView { name: "Ana", points: 10, .. }
    fn from(r: &ScanResult) -> Self {
        Self {
            client_scan_id: to_uuid_text(&r.client_scan_id),
            outcome: r.status.into(),
            participant_name: r.participant_name.clone(),
            activity_name: r.activity_name.clone(),
            previous_total: r.previous_total,
            points_awarded: r.points_awarded,
            new_total: r.new_total,
            position: r.position,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ActivityScreen {
    /// Show the scan screen.
    Scan,
    /// Show the team results screen.
    Team,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct ActivityView {
    pub id: i32,
    pub name: String,
    pub screen: ActivityScreen,
    pub stage_name: String,
    pub started_at_ms: i64,
}

impl From<&CurrentActivity> for ActivityView {
    /// Builds activity view.
    /// &CurrentActivity -> ActivityView { name: "Relay", .. }
    fn from(a: &CurrentActivity) -> Self {
        Self {
            id: a.id,
            name: a.name.clone(),
            screen: match a.kind {
                ActivityKind::Scan => ActivityScreen::Scan,
                ActivityKind::Team => ActivityScreen::Team,
            },
            stage_name: a.stage_name.clone(),
            started_at_ms: a.started_at_ms,
        }
    }
}

/// What a batch answer changed.
#[derive(Clone, Debug, uniffi::Record)]
pub struct BatchOutcome {
    pub results: Vec<ScanView>,
    pub current: Option<ActivityView>,
    pub pending: u64,
}

/// A participant from the cached roster.
#[derive(Clone, Debug, uniffi::Record)]
pub struct KnownView {
    pub number: i32,
    pub name: String,
    pub active: bool,
}

/// A participant found by the number printed on their shirt.
#[derive(Clone, Debug, uniffi::Record)]
pub struct NumberView {
    /// The participant code, as hex, ready for `enqueue`.
    pub code: String,
    pub number: i32,
    pub name: String,
    pub active: bool,
}

// -------------------------------------------------------- login and session

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PermissionView {
    Scan,
    RegisterParticipants,
    ManualPoints,
    ManageSchedule,
}

impl From<Permission> for PermissionView {
    /// Converts permission view.
    /// Permission::Scan -> PermissionView::Scan
    fn from(p: Permission) -> Self {
        match p {
            Permission::Scan => Self::Scan,
            Permission::RegisterParticipants => Self::RegisterParticipants,
            Permission::ManualPoints => Self::ManualPoints,
            Permission::ManageSchedule => Self::ManageSchedule,
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct MeView {
    pub id: i32,
    pub display_name: String,
    pub is_admin: bool,
    /// Empty for admins, who may do everything.
    pub permissions: Vec<PermissionView>,
    /// Kept on the phone so the app unlocks with no signal.
    pub access_code_hash: Option<String>,
}

impl From<Me> for MeView {
    /// Converts user view.
    /// Me { username: "ana", .. } -> MeView { username: "ana", .. }
    fn from(me: Me) -> Self {
        Self {
            id: me.id,
            display_name: me.display_name,
            is_admin: me.role == Role::Admin,
            permissions: me
                .permissions
                .into_iter()
                .map(PermissionView::from)
                .collect(),
            access_code_hash: me.access_code_hash,
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct LoginView {
    pub token: String,
    pub me: MeView,
    pub server_time_ms: i64,
}

// ------------------------------------------------------------ team results

#[derive(Clone, Debug, uniffi::Record)]
pub struct LadderView {
    pub position: i32,
    pub points: i32,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct AwardView {
    pub points: i32,
    pub position: Option<i32>,
    pub members: i32,
    pub by: String,
    pub at_ms: i64,
}

impl From<AwardInfo> for AwardView {
    /// Converts award view.
    /// AwardInfo { points: 30, .. } -> AwardView { points: 30, .. }
    fn from(a: AwardInfo) -> Self {
        Self {
            points: a.points,
            position: a.position,
            members: a.members,
            by: a.by,
            at_ms: a.at_ms,
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct TeamCardView {
    pub team_id: i32,
    pub name: String,
    pub members: i32,
    pub award: Option<AwardView>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct TeamBoardView {
    pub activity: Option<ActivityView>,
    pub ladder: Vec<LadderView>,
    pub teams: Vec<TeamCardView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AwardOutcome {
    Ok,
    AlreadyProcessed,
    AlreadyAwarded,
    NotTeamActivity,
    NotRunning,
    WrongStage,
    NotAssigned,
    NoPointsForPosition,
}

impl From<AwardStatus> for AwardOutcome {
    /// Converts award status.
    /// AwardStatus::NotRunning -> AwardOutcome::NotRunning
    fn from(s: AwardStatus) -> Self {
        match s {
            AwardStatus::Ok => Self::Ok,
            AwardStatus::AlreadyProcessed => Self::AlreadyProcessed,
            AwardStatus::AlreadyAwarded => Self::AlreadyAwarded,
            AwardStatus::NotTeamActivity => Self::NotTeamActivity,
            AwardStatus::NotRunning => Self::NotRunning,
            AwardStatus::WrongStage => Self::WrongStage,
            AwardStatus::NotAssigned => Self::NotAssigned,
            AwardStatus::NoPointsForPosition => Self::NoPointsForPosition,
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct AwardResultView {
    pub outcome: AwardOutcome,
    pub award: Option<AwardView>,
}

/// What to write on a participant's chip.
#[derive(Clone, Debug, uniffi::Record)]
pub struct TagView {
    pub number: i32,
    pub name: String,
    pub payload: Vec<u8>,
}

// ---------------------------------------------------------- free codecs

/// Returns protocol version.
/// () -> 1
#[uniffi::export]
#[must_use]
pub fn protocol_version() -> u16 {
    wire::PROTOCOL_VERSION
}

/// Checks access code.
/// ("1234", "$argon2id$...") -> true
#[uniffi::export]
#[must_use]
pub fn verify_access_code(code: String, hash: String) -> bool {
    pm_core::secret::verify(&code, &hash)
}

/// Encodes login request.
/// ("ana", "secret", "Samsung A15") -> [bytes]
#[uniffi::export]
pub fn encode_login(
    username: String,
    password: String,
    device_label: String,
) -> Result<Vec<u8>, FfiError> {
    Ok(wire::encode(
        "LoginRequest",
        &LoginRequest {
            username,
            password,
            device_label,
        },
    )?)
}

/// Decodes login answer.
/// [bytes] -> LoginView { token: "abc...", .. }
#[uniffi::export]
pub fn decode_login(body: Vec<u8>) -> Result<LoginView, FfiError> {
    let r: LoginResponse = wire::decode("LoginResponse", &body)?;
    Ok(LoginView {
        token: r.token,
        me: r.me.into(),
        server_time_ms: r.server_time_ms,
    })
}

/// Decodes current user.
/// [bytes] -> MeView { username: "ana", .. }
#[uniffi::export]
pub fn decode_me(body: Vec<u8>) -> Result<MeView, FfiError> {
    Ok(wire::decode::<Me>("Me", &body)?.into())
}

/// Reads error message.
/// [error bytes] -> "Código desconocido"
#[uniffi::export]
#[must_use]
pub fn decode_error(body: Vec<u8>) -> String {
    wire::decode::<ErrorBody>("ErrorBody", &body)
        .map_or_else(|_| "Error del servidor".to_owned(), |e| e.message)
}

/// Reads error code.
/// [error bytes] -> "protocol_mismatch"
#[uniffi::export]
#[must_use]
pub fn decode_error_code(body: Vec<u8>) -> String {
    wire::decode::<ErrorBody>("ErrorBody", &body).map_or_else(|_| String::new(), |e| e.code)
}

/// Decodes team board.
/// [bytes] -> TeamBoardView { teams: [...], .. }
#[uniffi::export]
pub fn decode_team_board(body: Vec<u8>) -> Result<TeamBoardView, FfiError> {
    let b: TeamBoard = wire::decode("TeamBoard", &body)?;
    Ok(TeamBoardView {
        activity: b.activity.as_ref().map(ActivityView::from),
        ladder: b
            .ladder
            .into_iter()
            .map(|l| LadderView {
                position: l.position,
                points: l.points,
            })
            .collect(),
        teams: b
            .teams
            .into_iter()
            .map(|t| TeamCardView {
                team_id: t.team_id,
                name: t.name,
                members: t.members,
                award: t.award.map(AwardView::from),
            })
            .collect(),
    })
}

/// Encodes team award.
/// (team 3, position 1) -> [bytes]
#[uniffi::export]
pub fn encode_team_award(
    activity_id: i32,
    team_id: i32,
    position: Option<i32>,
    points: Option<i32>,
) -> Result<Vec<u8>, FfiError> {
    Ok(wire::encode(
        "TeamAwardRequest",
        &TeamAwardRequest {
            client_request_id: new_client_scan_id(),
            activity_id,
            team_id,
            position,
            points,
        },
    )?)
}

/// Decodes award answer.
/// [bytes] -> AwardResultView { outcome: Ok, .. }
#[uniffi::export]
pub fn decode_team_award(body: Vec<u8>) -> Result<AwardResultView, FfiError> {
    let r: TeamAwardResponse = wire::decode("TeamAwardResponse", &body)?;
    Ok(AwardResultView {
        outcome: r.status.into(),
        award: r.award.map(AwardView::from),
    })
}

/// Decodes chip tag.
/// [bytes] -> TagView { payload: [46 bytes], qr: "UAJ4..." }
#[uniffi::export]
pub fn decode_tag(body: Vec<u8>) -> Result<TagView, FfiError> {
    let t: TagResponse = wire::decode("TagResponse", &body)?;
    Ok(TagView {
        number: t.number,
        name: t.name,
        payload: t.payload,
    })
}

// ------------------------------------------------------------- the object

/// The phone's scanning state: outbox, chip keys and clock.
#[derive(uniffi::Object)]
pub struct Scanner {
    outbox: Mutex<Outbox>,
    keys: Keyring,
    clock: Mutex<ClockSync>,
}

impl std::fmt::Debug for Scanner {
    /// Prints scanner safely.
    /// Scanner -> "Scanner { .. }"
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scanner").finish_non_exhaustive()
    }
}

#[uniffi::export]
impl Scanner {
    /// Opens phone scanner.
    /// ("files/outbox.db", [key v1]) -> Scanner
    #[uniffi::constructor]
    pub fn open(db_path: String, chip_keys: Vec<ChipKeyInput>) -> Result<Self, FfiError> {
        let keys = chip_keys
            .iter()
            .map(|k| ChipKey::new(k.version, &k.key))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            outbox: Mutex::new(Outbox::open(&db_path)?),
            keys: Keyring::new(keys),
            clock: Mutex::new(ClockSync::default()),
        })
    }

    /// Reads NFC chip.
    /// [46-byte payload] -> "3fa2...c9" (hex code)
    pub fn read_chip(&self, payload: Vec<u8>) -> Result<String, FfiError> {
        Ok(to_hex(&self.keys.open(&payload)?))
    }

    /// Reads QR code.
    /// "UAJ4..." -> "3fa2...c9" (hex code)
    pub fn read_qr(&self, text: String) -> Result<String, FfiError> {
        Ok(to_hex(&self.keys.open_qr(&text)?))
    }

    /// Checks recent read.
    /// ("3fa2...c9", since 10:00) -> true
    pub fn seen_since(&self, code: String, since_ms: i64) -> Result<bool, FfiError> {
        Ok(self.outbox().seen_since(&from_hex16(&code)?, since_ms)?)
    }

    /// Queues one tap. `phone_clock_ms` is the clock the samples were taken
    /// with, time since boot; `wall_clock_ms` stands in before the first
    /// sample and records when the tap was queued.
    /// ("3fa2...c9", Nfc, since boot, now) -> "01923a4b-..." (scan id)
    pub fn enqueue(
        &self,
        code: String,
        source: ScanSource,
        phone_clock_ms: i64,
        wall_clock_ms: i64,
    ) -> Result<String, FfiError> {
        let tapped_at_ms = self.corrected_now(phone_clock_ms, wall_clock_ms);
        let scan = ScanRequest {
            client_scan_id: new_client_scan_id(),
            code: from_hex16(&code)?,
            source: source.into(),
            tapped_at_ms,
        };
        self.outbox().enqueue(&scan, wall_clock_ms)?;
        Ok(to_uuid_text(&scan.client_scan_id))
    }

    /// Builds next batch.
    /// limit 50 -> Some([request bytes]) or None
    pub fn next_batch_body(&self, limit: u32) -> Result<Option<Vec<u8>>, FfiError> {
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        match self.outbox().next_batch(limit)? {
            None => Ok(None),
            Some(batch) => Ok(Some(wire::encode("ScanBatch", &batch)?)),
        }
    }

    /// Applies batch answer.
    /// [response bytes] -> BatchOutcome { cleared: 3, .. }
    pub fn apply_response(
        &self,
        body: Vec<u8>,
        sent_at_ms: i64,
        received_at_ms: i64,
    ) -> Result<BatchOutcome, FfiError> {
        let resp: ScanBatchResponse = wire::decode("ScanBatchResponse", &body)?;
        self.observe_clock(sent_at_ms, resp.server_time_ms, received_at_ms);

        let mut outbox = self.outbox();
        outbox.apply_results(&resp.results)?;

        Ok(BatchOutcome {
            results: resp.results.iter().map(ScanView::from).collect(),
            current: resp.current.as_ref().map(ActivityView::from),
            pending: outbox.pending_count()?,
        })
    }

    /// Refines clock offset. Pass time since boot for `sent_at_ms` and
    /// `received_at_ms`, the clock that never jumps (see `pm_core::clock`).
    /// (sent 1000, server 6100, received 1200) -> offset 5000
    pub fn observe_clock(&self, sent_at_ms: i64, server_time_ms: i64, received_at_ms: i64) {
        self.clock_lock().observe(ClockOffset::measure(
            sent_at_ms,
            server_time_ms,
            received_at_ms,
        ));
    }

    /// The server's time now, from the same clocks as `enqueue`, so a
    /// phone set to the wrong time still shows how long ago things were.
    /// (since boot 2000, wall now) after a 5000 ms offset -> 7000
    pub fn server_now_ms(&self, phone_clock_ms: i64, wall_clock_ms: i64) -> i64 {
        self.corrected_now(phone_clock_ms, wall_clock_ms)
    }

    /// Counts pending scans.
    /// scanner -> 3
    pub fn pending_count(&self) -> Result<u64, FfiError> {
        Ok(self.outbox().pending_count()?)
    }

    /// Applies activity check.
    /// [status bytes] -> Some(ActivityView { name: "Relay", .. })
    pub fn apply_activity_status(
        &self,
        body: Vec<u8>,
        sent_at_ms: i64,
        received_at_ms: i64,
    ) -> Result<Option<ActivityView>, FfiError> {
        let status: ActivityStatus = wire::decode("ActivityStatus", &body)?;
        self.observe_clock(sent_at_ms, status.server_time_ms, received_at_ms);
        Ok(status.current.as_ref().map(ActivityView::from))
    }

    /// Stores roster download.
    /// [roster bytes] -> 12 (names changed)
    pub fn apply_roster(&self, body: Vec<u8>) -> Result<u32, FfiError> {
        let roster: RosterResponse = wire::decode("RosterResponse", &body)?;
        self.outbox().apply_roster(&roster)?;
        Ok(u32::try_from(roster.entries.len()).unwrap_or(u32::MAX))
    }

    /// Reads roster version.
    /// scanner -> Some(42) (None = full download)
    pub fn roster_since(&self) -> Result<Option<i64>, FfiError> {
        Ok(self.outbox().roster_version()?)
    }

    /// Finds code owner.
    /// "3fa2...c9" -> Some(KnownView { name: "Ana", .. })
    pub fn who(&self, code: String) -> Result<Option<KnownView>, FfiError> {
        Ok(self
            .outbox()
            .known(&from_hex16(&code)?)?
            .map(|k| KnownView {
                number: k.number,
                name: k.name,
                active: k.active,
            }))
    }

    /// Finds shirt number.
    /// 17 -> Some(NumberView { name: "Ana", code: "3fa2..." })
    pub fn find_number(&self, number: i32) -> Result<Option<NumberView>, FfiError> {
        Ok(self
            .outbox()
            .by_number(number)?
            .map(|(code, k)| NumberView {
                code: to_hex(&code),
                number: k.number,
                name: k.name,
                active: k.active,
            }))
    }

    /// Clears cached roster.
    /// 120 participants -> 0 participants
    pub fn clear_roster(&self) -> Result<(), FfiError> {
        Ok(self.outbox().clear_roster()?)
    }
}

impl Scanner {
    /// Gives server time, from time since boot once a sample exists and from
    /// the wall clock before.
    /// (since boot 2000, wall now) -> 7000
    fn corrected_now(&self, phone_clock_ms: i64, wall_clock_ms: i64) -> i64 {
        self.clock_lock().correct_or(phone_clock_ms, wall_clock_ms)
    }

    /// Locks the outbox.
    /// &Scanner -> MutexGuard<Outbox>
    fn outbox(&self) -> MutexGuard<'_, Outbox> {
        // A poisoned lock means an earlier call panicked mid-write. SQLite
        // rolled that write back, so the queue itself is intact; recover it
        // rather than stop scanning.
        self.outbox
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Locks the clock.
    /// &Scanner -> MutexGuard<ClockSync>
    fn clock_lock(&self) -> MutexGuard<'_, ClockSync> {
        self.clock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scanner() -> (Scanner, Keyring) {
        let key = vec![7u8; 32];
        let ring = Keyring::new(vec![ChipKey::new(1, &key).unwrap()]);
        let s = Scanner {
            outbox: Mutex::new(Outbox::open_in_memory().unwrap()),
            keys: ring.clone(),
            clock: Mutex::new(ClockSync::default()),
        };
        (s, ring)
    }

    #[test]
    fn a_tap_goes_from_chip_to_outbox_to_request() {
        let (s, ring) = scanner();
        let code = [0x2a; 16];
        let payload = ring.seal(&code).unwrap();

        let read = s.read_chip(payload.to_vec()).unwrap();
        assert_eq!(read, to_hex(&code));

        s.observe_clock(1_000, 6_050, 1_100); // phone 5 s slow
        s.enqueue(read, ScanSource::Nfc, 2_000, 1_795_000_000_000)
            .unwrap();
        assert_eq!(s.pending_count().unwrap(), 1);

        let body = s.next_batch_body(10).unwrap().unwrap();
        let batch: pm_core::wire::ScanBatch = wire::decode("ScanBatch", &body).unwrap();
        assert_eq!(batch.scans[0].code, code);
        assert_eq!(
            batch.scans[0].tapped_at_ms, 7_000,
            "stamped on the server's clock"
        );
    }

    #[test]
    fn an_answer_clears_the_outbox() {
        let (s, _) = scanner();
        s.enqueue(to_hex(&[1; 16]), ScanSource::Qr, 10, 10).unwrap();
        let body = s.next_batch_body(10).unwrap().unwrap();
        let batch: pm_core::wire::ScanBatch = wire::decode("ScanBatch", &body).unwrap();

        let answer = ScanBatchResponse {
            results: vec![ScanResult {
                client_scan_id: batch.scans[0].client_scan_id,
                status: ScanStatus::Ok,
                participant_name: Some("Ana Gómez".into()),
                activity_name: Some("Carrera".into()),
                previous_total: Some(0),
                points_awarded: Some(10),
                new_total: Some(10),
                position: Some(1),
            }],
            current: None,
            server_time_ms: 20,
        };
        let out = s
            .apply_response(wire::encode("r", &answer).unwrap(), 10, 30)
            .unwrap();
        assert_eq!(out.pending, 0);
        assert_eq!(out.results[0].outcome, ScanOutcome::Ok);
        assert_eq!(out.results[0].new_total, Some(10));
    }

    #[test]
    fn server_time_follows_the_measured_offset() {
        let (s, _) = scanner();
        let wall = 1_795_000_000_000;
        assert_eq!(
            s.server_now_ms(2_000, wall),
            wall,
            "the wall clock until measured"
        );
        s.observe_clock(1_000, 6_050, 1_100); // phone 5 s slow
        assert_eq!(s.server_now_ms(2_000, wall), 7_000);
    }

    #[test]
    fn a_foreign_tag_is_a_bad_tag() {
        let (s, _) = scanner();
        assert!(matches!(
            s.read_chip(b"hello".to_vec()),
            Err(FfiError::BadTag { .. })
        ));
    }
}
