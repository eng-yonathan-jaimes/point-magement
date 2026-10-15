//! The HTTP API, end to end: the real router, real MessagePack, real
//! PostgreSQL. Each test gets a fresh database via `#[sqlx::test]`.

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use pm_core::chip::{ChipKey, Keyring};
use pm_core::ids::{from_hex16, new_client_scan_id};
use pm_core::wire::{
    self, ActivityKind, ActivityStatus, AuditEntry, AwardStatus, CancelScanRequest,
    CancelScanResponse, CancelStatus, Church, ChurchInput, ContestInput, ContestKind,
    ControlResponse, ControlStatus, EntrySource, ErrorBody, EventSummary, Grouping, ImportRequest,
    ImportResponse, Leaderboard, LoginRequest, LoginResponse, Me, Participant, ParticipantInput,
    Permission, PointFeedEntry, PointHistory, PointsAdjusted, PointsAdjustment, Role,
    RosterResponse, RunState, Saved, ScanBatch, ScanBatchResponse, ScanRequest, ScanStatus,
    Schedule, SessionInfo, Source, StageInput, TagResponse, TeamAwardRequest, TeamAwardResponse,
    TeamBoard, User, UserInput,
};
use pm_server::{AppState, app};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::PgPool;
use tower::ServiceExt;

const MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");
const CHIP_KEY: [u8; 32] = [7; 32];

// ---------------------------------------------------------------- harness

fn keys() -> Keyring {
    Keyring::new(vec![ChipKey::new(1, &CHIP_KEY).unwrap()])
}

fn router(pool: &PgPool) -> Router {
    app(AppState {
        db: pool.clone(),
        chip_keys: keys(),
        session_days: 7,
        events: pm_server::events::Hub::default(),
    })
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn ok<T: DeserializeOwned>(self) -> T {
        assert!(
            self.status.is_success(),
            "expected success, got {}: {:?}",
            self.status,
            wire::decode::<ErrorBody>("ErrorBody", &self.body).ok()
        );
        wire::decode("reply", &self.body).expect("decodable body")
    }

    fn error(self) -> (StatusCode, ErrorBody) {
        (
            self.status,
            wire::decode("ErrorBody", &self.body).expect("error body"),
        )
    }
}

/// One client, optionally logged in.
struct Client {
    app: Router,
    token: Option<String>,
}

impl Client {
    fn new(pool: &PgPool) -> Self {
        Self {
            app: router(pool),
            token: None,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<Vec<u8>>,
        extra: &[(&str, &str)],
    ) -> Reply {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(wire::PROTOCOL_HEADER, wire::PROTOCOL_VERSION.to_string());
        if let Some(t) = &self.token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        for (k, v) in extra {
            req = req.header(*k, *v);
        }
        let body = match body {
            Some(b) => {
                req = req.header(header::CONTENT_TYPE, wire::CONTENT_TYPE);
                Body::from(b)
            }
            None => Body::empty(),
        };
        let resp = self
            .app
            .clone()
            .oneshot(req.body(body).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let body = resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec();
        Reply {
            status,
            headers,
            body,
        }
    }

    async fn get(&self, path: &str) -> Reply {
        self.send("GET", path, None, &[]).await
    }

    async fn post<T: Serialize>(&self, path: &str, body: &T) -> Reply {
        let bytes = wire::encode("request", body).unwrap();
        self.send("POST", path, Some(bytes), &[]).await
    }

    async fn login(pool: &PgPool, username: &str, password: &str) -> Self {
        let mut c = Self::new(pool);
        let resp: LoginResponse = c
            .post(
                "/v1/auth/login",
                &LoginRequest {
                    username: username.into(),
                    password: password.into(),
                    device_label: "prueba".into(),
                },
            )
            .await
            .ok();
        c.token = Some(resp.token);
        c
    }
}

/// An admin in a fresh database, logged in.
async fn admin(pool: &PgPool) -> Client {
    let hash = pm_core::secret::hash("clave-admin-1").unwrap();
    sqlx::query(
        "INSERT INTO app_user (first_name, last_name, username, password_hash, role)
         VALUES ('Ada', 'Admin', 'admin', $1, 'admin')",
    )
    .bind(hash)
    .execute(pool)
    .await
    .unwrap();
    Client::login(pool, "admin", "clave-admin-1").await
}

fn person(first: &str, last: &str) -> ParticipantInput {
    ParticipantInput {
        number: None,
        first_name: first.into(),
        last_name: last.into(),
        age: Some(12),
        church_id: None,
        active: true,
    }
}

/// `n` participants numbered 1..=n.
async fn people(admin: &Client, n: i32) {
    for i in 1..=n {
        admin
            .post(
                "/v1/participants",
                &person(&format!("Nombre{i}"), &format!("Apellido{i}")),
            )
            .await
            .ok::<Saved>();
    }
}

async fn stage(admin: &Client, name: &str, grouping: Grouping, block: Option<i32>) -> i32 {
    admin
        .post(
            "/v1/stages",
            &StageInput {
                name: name.into(),
                sort_order: 0,
                grouping,
                block_size: block,
            },
        )
        .await
        .ok::<Saved>()
        .id
}

async fn contest(
    admin: &Client,
    stage_id: i32,
    name: &str,
    kind: ContestKind,
    ladder: &[i32],
) -> ContestInput {
    let input = ContestInput {
        stage_id,
        name: name.into(),
        description: None,
        sort_order: 0,
        kind,
        ladder: ladder.to_vec(),
        fixed_points: (kind == ContestKind::FixedScan).then_some(5),
        default_points: 1,
        planned_start_ms: None,
    };
    admin.post("/v1/contests", &input).await.ok::<Saved>();
    input
}

/// The activity id of the contest with this name.
async fn activity_of(admin: &Client, name: &str) -> i32 {
    let s: Schedule = admin.get("/v1/schedule").await.ok();
    s.stages
        .iter()
        .flat_map(|st| &st.contests)
        .find(|c| c.name == name)
        .map(|c| c.activity_id)
        .expect("contest exists")
}

async fn code_of(pool: &PgPool, number: i32) -> [u8; 16] {
    let hex: String =
        sqlx::query_scalar("SELECT code FROM participant WHERE participant_number = $1")
            .bind(number)
            .fetch_one(pool)
            .await
            .unwrap();
    from_hex16(&hex).unwrap()
}

fn tap(code: [u8; 16]) -> ScanRequest {
    ScanRequest {
        client_scan_id: new_client_scan_id(),
        code,
        source: Source::Nfc,
        tapped_at_ms: now_ms(),
    }
}

fn now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

// ------------------------------------------------------------ protocol

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_client_on_another_protocol_version_is_told_to_update(pool: PgPool) {
    let c = Client::new(&pool);
    let req = Request::builder()
        .uri("/v1/leaderboard")
        .header(wire::PROTOCOL_HEADER, "999")
        .body(Body::empty())
        .unwrap();
    let resp = c.app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UPGRADE_REQUIRED);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let err: ErrorBody = wire::decode("ErrorBody", &body).unwrap();
    assert_eq!(err.message, "Actualice la aplicación");
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn every_answer_carries_the_server_clock(pool: PgPool) {
    let c = Client::new(&pool);
    let reply = c.get("/v1/leaderboard").await;
    let stamped: i64 = reply.headers[wire::SERVER_TIME_HEADER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((stamped - now_ms()).abs() < 5_000);
}

// ---------------------------------------------------------------- login

#[sqlx::test(migrator = "MIGRATIONS")]
async fn login_me_and_logout(pool: PgPool) {
    let admin = admin(&pool).await;
    let me: Me = admin.get("/v1/auth/me").await.ok();
    assert_eq!(me.display_name, "Ada Admin");
    assert_eq!(me.role, Role::Admin);

    admin.post("/v1/auth/logout", &()).await.ok::<()>();
    assert_eq!(
        admin.get("/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_wrong_password_and_an_unknown_user_look_the_same(pool: PgPool) {
    admin(&pool).await;
    let c = Client::new(&pool);
    for (user, pass) in [("admin", "incorrecta"), ("nadie", "clave-admin-1")] {
        let (status, err) = c
            .post(
                "/v1/auth/login",
                &LoginRequest {
                    username: user.into(),
                    password: pass.into(),
                    device_label: String::new(),
                },
            )
            .await
            .error();
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(err.code, "bad_login");
    }
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn endpoints_need_a_session(pool: PgPool) {
    let c = Client::new(&pool);
    assert_eq!(
        c.get("/v1/participants").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(c.get("/v1/schedule").await.status, StatusCode::UNAUTHORIZED);
}

// ----------------------------------------------------------------- users

fn staff_input(username: &str, teams: Vec<i32>) -> UserInput {
    UserInput {
        username: username.into(),
        first_name: "Samuel".into(),
        last_name: "Staff".into(),
        role: Role::Staff,
        active: true,
        permissions: vec![Permission::Scan],
        password: Some("clave-staff-1".into()),
        access_code: Some("2468".into()),
        team_ids: teams,
    }
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_new_staff_member_can_log_in_and_unlock_offline(pool: PgPool) {
    let admin = admin(&pool).await;
    admin
        .post("/v1/users", &staff_input("Samuel", vec![]))
        .await
        .ok::<Saved>();

    // Usernames are case-insensitive.
    let staff = Client::login(&pool, "SAMUEL", "clave-staff-1").await;
    let me: Me = staff.get("/v1/auth/me").await.ok();
    assert_eq!(me.role, Role::Staff);
    assert_eq!(me.permissions, vec![Permission::Scan]);

    // The phone checks the access code against this hash with no signal.
    let hash = me.access_code_hash.expect("access code set");
    assert!(pm_core::secret::verify("2468", &hash));
    assert!(!pm_core::secret::verify("1357", &hash));

    // Staff cannot manage users.
    assert_eq!(staff.get("/v1/users").await.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_new_password_logs_the_person_out_everywhere(pool: PgPool) {
    let admin = admin(&pool).await;
    let id = admin
        .post("/v1/users", &staff_input("sam", vec![]))
        .await
        .ok::<Saved>()
        .id;
    let phone = Client::login(&pool, "sam", "clave-staff-1").await;
    assert!(phone.get("/v1/auth/me").await.status.is_success());

    let mut changed = staff_input("sam", vec![]);
    changed.password = Some("otra-clave-9".into());
    changed.access_code = None;
    admin
        .post(&format!("/v1/users/{id}"), &changed)
        .await
        .ok::<Saved>();

    assert_eq!(
        phone.get("/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED
    );
    Client::login(&pool, "sam", "otra-clave-9").await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn an_admin_cannot_remove_their_own_access(pool: PgPool) {
    let admin = admin(&pool).await;
    let users: Vec<User> = admin.get("/v1/users").await.ok();
    let me = &users[0];
    let (status, _) = admin
        .post(
            &format!("/v1/users/{}", me.id),
            &UserInput {
                username: me.username.clone(),
                first_name: me.first_name.clone(),
                last_name: me.last_name.clone(),
                role: Role::Staff,
                active: true,
                permissions: vec![],
                password: None,
                access_code: None,
                team_ids: vec![],
            },
        )
        .await
        .error();
    assert_eq!(status, StatusCode::CONFLICT);
}

// ---------------------------------------------------------- participants

#[sqlx::test(migrator = "MIGRATIONS")]
async fn participants_get_the_next_number_and_a_working_tag(pool: PgPool) {
    let admin = admin(&pool).await;
    let church = admin
        .post(
            "/v1/churches",
            &ChurchInput {
                name: "Central".into(),
                address: None,
            },
        )
        .await
        .ok::<Saved>()
        .id;

    let mut ana = person("Ana", "Gómez");
    ana.church_id = Some(church);
    admin.post("/v1/participants", &ana).await.ok::<Saved>();
    admin
        .post("/v1/participants", &person("Luis", "Pérez"))
        .await
        .ok::<Saved>();

    let list: Vec<Participant> = admin.get("/v1/participants").await.ok();
    assert_eq!(
        list.iter().map(|p| p.number).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(list[0].church_id, Some(church));
    assert_eq!(list[0].age, Some(12));

    // The tag opens, with the phone's key, to the code stored for #1.
    let tag: TagResponse = admin.get("/v1/participants/by-number/1/tag").await.ok();
    assert_eq!(tag.name, "Ana Gómez");
    assert_eq!(keys().open(&tag.payload).unwrap(), code_of(&pool, 1).await);
    assert_eq!(
        keys().open_qr(&tag.qr_text).unwrap(),
        code_of(&pool, 1).await
    );

    // A taken number is refused in Spanish.
    let mut dup = person("Otra", "Persona");
    dup.number = Some(2);
    let (status, err) = admin.post("/v1/participants", &dup).await.error();
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(err.message.contains("número"), "{}", err.message);

    let churches: Vec<Church> = admin.get("/v1/churches").await.ok();
    assert_eq!(churches.len(), 1);
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_bad_import_saves_nothing_and_names_every_row(pool: PgPool) {
    let admin = admin(&pool).await;
    let csv = "Número;Nombre;Apellido;Edad;Iglesia\n1;Ana;Gómez;12;Central\n1;Luis;Pérez;11;Central\n;;Sin;10;\n";
    let resp: ImportResponse = admin
        .post(
            "/v1/participants/import",
            &ImportRequest {
                file_name: "lista.csv".into(),
                bytes: csv.as_bytes().to_vec(),
            },
        )
        .await
        .ok();
    assert_eq!(resp.imported, 0);
    assert_eq!(resp.errors.len(), 2, "{:?}", resp.errors);
    let list: Vec<Participant> = admin.get("/v1/participants").await.ok();
    assert!(list.is_empty(), "all or nothing");
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn an_excel_file_imports_with_churches(pool: PgPool) {
    let admin = admin(&pool).await;

    let mut book = rust_xlsxwriter::Workbook::new();
    let sheet = book.add_worksheet();
    for (col, head) in ["Nombre", "Apellido", "Número", "Iglesia"]
        .iter()
        .enumerate()
    {
        sheet
            .write_string(0, u16::try_from(col).unwrap(), *head)
            .unwrap();
    }
    let rows = [
        ("Ana", "Gómez", 5.0, "Central"),
        ("Luis", "Pérez", 6.0, "central"),
        ("Eva", "Ruiz", 7.0, "Norte"),
    ];
    for (i, (first, last, number, church)) in rows.iter().enumerate() {
        let r = u32::try_from(i).unwrap() + 1;
        sheet.write_string(r, 0, *first).unwrap();
        sheet.write_string(r, 1, *last).unwrap();
        sheet.write_number(r, 2, *number).unwrap();
        sheet.write_string(r, 3, *church).unwrap();
    }
    let bytes = book.save_to_buffer().unwrap();

    let resp: ImportResponse = admin
        .post(
            "/v1/participants/import",
            &ImportRequest {
                file_name: "Participantes.XLSX".into(),
                bytes,
            },
        )
        .await
        .ok();
    assert_eq!(
        (resp.imported, resp.errors.len()),
        (3, 0),
        "{:?}",
        resp.errors
    );

    let list: Vec<Participant> = admin.get("/v1/participants").await.ok();
    assert_eq!(
        list.iter().map(|p| p.number).collect::<Vec<_>>(),
        vec![5, 6, 7]
    );
    let churches: Vec<Church> = admin.get("/v1/churches").await.ok();
    assert_eq!(
        churches.len(),
        2,
        "\"Central\" and \"central\" are one church"
    );
}

// ------------------------------------------------------------- schedule

#[sqlx::test(migrator = "MIGRATIONS")]
async fn the_schedule_shows_stages_teams_and_contests(pool: PgPool) {
    let admin = admin(&pool).await;
    people(&admin, 45).await;
    let s1 = stage(&admin, "Etapa 1", Grouping::Blocks, Some(20)).await;
    stage(&admin, "Etapa 2", Grouping::LastDigit, None).await;
    contest(&admin, s1, "Carrera", ContestKind::Team, &[50, 40, 30]).await;

    let s: Schedule = admin.get("/v1/schedule").await.ok();
    assert_eq!(s.stages.len(), 2);
    let names: Vec<_> = s.stages[0]
        .teams
        .iter()
        .map(|t| (t.name.as_str(), t.members))
        .collect();
    assert_eq!(names, vec![("1–20", 20), ("21–40", 20), ("41–60", 5)]);
    assert_eq!(s.stages[1].teams.len(), 10);

    let c = &s.stages[0].contests[0];
    assert_eq!((c.kind, c.state), (ContestKind::Team, RunState::Pending));
    assert_eq!(
        c.ladder.iter().map(|l| l.points).collect::<Vec<_>>(),
        vec![50, 40, 30]
    );
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn scoring_is_locked_once_an_activity_starts(pool: PgPool) {
    let admin = admin(&pool).await;
    let s1 = stage(&admin, "Etapa 1", Grouping::EvenOdd, None).await;
    let mut input = contest(&admin, s1, "Quiz", ContestKind::Team, &[50, 40]).await;
    let s: Schedule = admin.get("/v1/schedule").await.ok();
    let contest_id = s.stages[0].contests[0].id;
    let activity = s.stages[0].contests[0].activity_id;

    input.ladder = vec![60, 40];
    admin
        .post(&format!("/v1/contests/{contest_id}"), &input)
        .await
        .ok::<Saved>();

    admin
        .post(&format!("/v1/activities/{activity}/start"), &())
        .await
        .ok::<ControlResponse>();

    input.ladder = vec![100, 40];
    let (status, _) = admin
        .post(&format!("/v1/contests/{contest_id}"), &input)
        .await
        .error();
    assert_eq!(status, StatusCode::CONFLICT);

    // Renaming is still fine.
    input.ladder = vec![60, 40];
    input.name = "Quiz bíblico".into();
    admin
        .post(&format!("/v1/contests/{contest_id}"), &input)
        .await
        .ok::<Saved>();
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn the_admin_can_reset_or_delete_even_after_points(pool: PgPool) {
    let admin = admin(&pool).await;
    people(&admin, 25).await;
    let draft = stage(&admin, "Borrador", Grouping::Blocks, Some(20)).await;
    contest(&admin, draft, "Prueba", ContestKind::Team, &[50]).await;
    let used = stage(&admin, "Etapa 1", Grouping::Blocks, Some(20)).await;
    contest(&admin, used, "Carrera", ContestKind::Team, &[50]).await;
    contest(&admin, used, "Sobra", ContestKind::Team, &[50]).await;
    let race = activity_of(&admin, "Carrera").await;

    let mut helper = staff_input("ayudante", vec![]);
    helper.permissions = vec![Permission::ManageSchedule];
    admin.post("/v1/users", &helper).await.ok::<Saved>();
    let staff = Client::login(&pool, "ayudante", "clave-staff-1").await;

    let s: Schedule = admin.get("/v1/schedule").await.ok();
    let id_of = |name: &str| {
        s.stages
            .iter()
            .flat_map(|st| &st.contests)
            .find(|c| c.name == name)
            .unwrap()
            .id
    };
    let t1_20 = s.stages[1].teams[0].id;
    let total_of_1 = || async {
        sqlx::query_scalar::<_, i32>(
            "SELECT ps.total FROM participant_score ps
               JOIN participant p ON p.id = ps.participant_id WHERE p.participant_number = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let run_and_award = || async {
        admin
            .post(&format!("/v1/activities/{race}/start"), &())
            .await
            .ok::<ControlResponse>();
        let award = TeamAwardRequest {
            client_request_id: new_client_scan_id(),
            activity_id: race,
            team_id: t1_20,
            position: Some(1),
            points: None,
        };
        let r: TeamAwardResponse = admin.post("/v1/team-awards", &award).await.ok();
        assert_eq!(r.status, AwardStatus::Ok);
    };

    // A contest that never ran goes for anyone who manages the schedule.
    staff
        .post(&format!("/v1/contests/{}/delete", id_of("Sobra")), &())
        .await
        .ok::<Saved>();

    // 1–20 win the race by mistake.
    run_and_award().await;
    assert_eq!(total_of_1().await, 50);

    // Only the admin can take back points, by reset or by delete.
    let (status, _) = staff
        .post(&format!("/v1/contests/{}/delete", id_of("Carrera")), &())
        .await
        .error();
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = staff
        .post(&format!("/v1/activities/{race}/reset"), &())
        .await
        .error();
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Reset: back to "not started", points gone, ready to start for real.
    admin
        .post(&format!("/v1/activities/{race}/reset"), &())
        .await
        .ok::<Saved>();
    assert_eq!(total_of_1().await, 0);
    let s: Schedule = admin.get("/v1/schedule").await.ok();
    assert_eq!(s.stages[1].contests[0].state, RunState::Pending);
    assert!(
        s.current.is_none(),
        "nothing runs until the admin starts it"
    );

    // It can run again, and be deleted outright with its points.
    run_and_award().await;
    assert_eq!(total_of_1().await, 50);
    admin
        .post(&format!("/v1/contests/{}/delete", id_of("Carrera")), &())
        .await
        .ok::<Saved>();
    assert_eq!(total_of_1().await, 0);

    // Whole stages go too, with their teams and contests.
    admin
        .post(&format!("/v1/stages/{draft}/delete"), &())
        .await
        .ok::<Saved>();
    admin
        .post(&format!("/v1/stages/{used}/delete"), &())
        .await
        .ok::<Saved>();
    let s: Schedule = admin.get("/v1/schedule").await.ok();
    assert!(s.stages.is_empty());
    let teams: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM team")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(teams, 0);

    let (status, _) = admin
        .post(&format!("/v1/stages/{draft}/delete"), &())
        .await
        .error();
    assert_eq!(status, StatusCode::NOT_FOUND);

    let problems: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM check_invariants()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(problems, 0);
}

// ------------------------------------------------------- live and scans

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_scan_activity_runs_end_to_end(pool: PgPool) {
    let admin = admin(&pool).await;
    people(&admin, 5).await;
    let s1 = stage(&admin, "Etapa 1", Grouping::Individual, None).await;
    contest(&admin, s1, "Carrera", ContestKind::RankedScan, &[10, 9]).await;
    let activity = activity_of(&admin, "Carrera").await;

    // Nothing running yet: "not modified" when the phone already knows.
    let first = admin.get("/v1/activity/current").await;
    let etag = first.headers[header::ETAG].to_str().unwrap().to_owned();
    assert!(first.ok::<ActivityStatus>().current.is_none());
    let again = admin
        .send(
            "GET",
            "/v1/activity/current",
            None,
            &[("if-none-match", &etag)],
        )
        .await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
    assert!(again.body.is_empty(), "no body on a slow connection");

    let started: ControlResponse = admin
        .post(&format!("/v1/activities/{activity}/start"), &())
        .await
        .ok();
    assert_eq!(started.status, ControlStatus::Ok);
    let current = started.current.unwrap();
    assert_eq!((current.id, current.kind), (activity, ActivityKind::Scan));

    // The phone's cached tag has changed, so it gets a full answer.
    let changed = admin
        .send(
            "GET",
            "/v1/activity/current",
            None,
            &[("if-none-match", &etag)],
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK);

    let a = tap(code_of(&pool, 1).await);
    let b = tap(code_of(&pool, 2).await);
    let batch = ScanBatch {
        scans: vec![a.clone(), b],
    };
    let resp: ScanBatchResponse = admin.post("/v1/scans", &batch).await.ok();
    let got: Vec<_> = resp
        .results
        .iter()
        .map(|r| (r.status, r.points_awarded, r.position))
        .collect();
    assert_eq!(
        got,
        vec![
            (ScanStatus::Ok, Some(10), Some(1)),
            (ScanStatus::Ok, Some(9), Some(2))
        ]
    );
    assert_eq!(
        resp.results[0].participant_name.as_deref(),
        Some("Nombre1 Apellido1")
    );
    assert_eq!(resp.current.unwrap().id, activity);

    // A retry of a lost answer repeats it; a second shirt read adds nothing.
    let retry: ScanBatchResponse = admin
        .post(
            "/v1/scans",
            &ScanBatch {
                scans: vec![a.clone()],
            },
        )
        .await
        .ok();
    assert_eq!(retry.results[0].status, ScanStatus::AlreadyProcessed);
    assert_eq!(retry.results[0].points_awarded, Some(10));
    let second = ScanRequest {
        client_scan_id: new_client_scan_id(),
        ..a
    };
    let dup: ScanBatchResponse = admin
        .post(
            "/v1/scans",
            &ScanBatch {
                scans: vec![second],
            },
        )
        .await
        .ok();
    assert_eq!(dup.results[0].status, ScanStatus::Duplicate);

    let ended: ControlResponse = admin
        .post(&format!("/v1/activities/{activity}/end"), &())
        .await
        .ok();
    assert_eq!(ended.status, ControlStatus::Ok);
    assert!(ended.current.is_none());

    let late = tap(code_of(&pool, 3).await);
    let resp: ScanBatchResponse = admin
        .post("/v1/scans", &ScanBatch { scans: vec![late] })
        .await
        .ok();
    assert_eq!(resp.results[0].status, ScanStatus::NoActiveActivity);
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn staff_without_the_scan_permission_cannot_scan(pool: PgPool) {
    let admin = admin(&pool).await;
    let mut input = staff_input("sin_scan", vec![]);
    input.permissions = vec![];
    admin.post("/v1/users", &input).await.ok::<Saved>();
    let staff = Client::login(&pool, "sin_scan", "clave-staff-1").await;
    let reply = staff.post("/v1/scans", &ScanBatch { scans: vec![] }).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(
        staff.post("/v1/activities/1/start", &()).await.status,
        StatusCode::FORBIDDEN
    );
}

// ----------------------------------------------------------- team results

#[sqlx::test(migrator = "MIGRATIONS")]
async fn staff_enter_results_only_for_their_teams(pool: PgPool) {
    let admin = admin(&pool).await;
    people(&admin, 40).await;
    let s1 = stage(&admin, "Etapa 1", Grouping::Blocks, Some(20)).await;
    contest(&admin, s1, "Carrera", ContestKind::Team, &[50, 40]).await;
    let activity = activity_of(&admin, "Carrera").await;

    let s: Schedule = admin.get("/v1/schedule").await.ok();
    let (b0, b1) = (s.stages[0].teams[0].id, s.stages[0].teams[1].id);
    admin
        .post("/v1/users", &staff_input("ayudante", vec![b0]))
        .await
        .ok::<Saved>();
    let staff = Client::login(&pool, "ayudante", "clave-staff-1").await;

    // Before the activity starts there is nothing to show.
    let board: TeamBoard = staff.get("/v1/teams/board").await.ok();
    assert!(board.activity.is_none() && board.teams.is_empty());

    admin
        .post(&format!("/v1/activities/{activity}/start"), &())
        .await
        .ok::<ControlResponse>();

    let board: TeamBoard = staff.get("/v1/teams/board").await.ok();
    assert_eq!(board.teams.len(), 1, "only the assigned team");
    assert_eq!(
        (board.teams[0].name.as_str(), board.teams[0].members),
        ("1–20", 20)
    );
    assert_eq!(board.ladder.len(), 2);

    let award = |team_id, position| TeamAwardRequest {
        client_request_id: new_client_scan_id(),
        activity_id: activity,
        team_id,
        position: Some(position),
        points: None,
    };

    let first: TeamAwardResponse = staff.post("/v1/team-awards", &award(b0, 1)).await.ok();
    assert_eq!(first.status, AwardStatus::Ok);
    let info = first.award.unwrap();
    assert_eq!(
        (info.points, info.members, info.by.as_str()),
        (50, 20, "Samuel Staff")
    );

    let again: TeamAwardResponse = staff.post("/v1/team-awards", &award(b0, 2)).await.ok();
    assert_eq!(again.status, AwardStatus::AlreadyAwarded);
    let other: TeamAwardResponse = staff.post("/v1/team-awards", &award(b1, 2)).await.ok();
    assert_eq!(other.status, AwardStatus::NotAssigned);

    // The admin sees every team, including which already has a result.
    let board: TeamBoard = admin.get("/v1/teams/board").await.ok();
    assert_eq!(board.teams.len(), 2);
    assert_eq!(board.teams[0].award.as_ref().map(|a| a.points), Some(50));
    assert!(board.teams[1].award.is_none());

    let list: Vec<Participant> = admin.get("/v1/participants").await.ok();
    assert!(
        list.iter()
            .filter(|p| p.number <= 20)
            .all(|p| p.total == 50)
    );
    assert!(list.iter().filter(|p| p.number > 20).all(|p| p.total == 0));
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn neither_or_both_point_choices_are_refused(pool: PgPool) {
    let admin = admin(&pool).await;
    for (position, points) in [(None, None), (Some(1), Some(5))] {
        let (status, err) = admin
            .post(
                "/v1/team-awards",
                &TeamAwardRequest {
                    client_request_id: new_client_scan_id(),
                    activity_id: 1,
                    team_id: 1,
                    position,
                    points,
                },
            )
            .await
            .error();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(err.message.contains("puesto"));
    }
}

// ------------------------------------------------------ roster, leaderboard

#[sqlx::test(migrator = "MIGRATIONS")]
async fn the_roster_sends_only_what_changed(pool: PgPool) {
    let admin = admin(&pool).await;
    people(&admin, 3).await;

    // Pretend everyone was registered ten minutes ago, well outside the
    // one-minute overlap each sync re-sends. The trigger that stamps edits
    // is paused so the back-dating sticks.
    sqlx::query("ALTER TABLE participant DISABLE TRIGGER participant_touch")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE participant SET updated_at = now() - interval '10 minutes'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE participant ENABLE TRIGGER participant_touch")
        .execute(&pool)
        .await
        .unwrap();

    let full: RosterResponse = admin.get("/v1/roster").await.ok();
    assert_eq!(full.entries.len(), 3);
    assert_eq!(full.entries[0].code, code_of(&pool, 1).await);

    let nothing: RosterResponse = admin
        .get(&format!("/v1/roster?since={}", full.version))
        .await
        .ok();
    assert!(nothing.entries.is_empty(), "nothing changed recently");
    assert!(
        nothing.version >= full.version,
        "the version never goes backwards"
    );

    let list: Vec<Participant> = admin.get("/v1/participants").await.ok();
    let mut renamed = person("Renombrada", "Apellido2");
    renamed.number = Some(2);
    admin
        .post(&format!("/v1/participants/{}", list[1].id), &renamed)
        .await
        .ok::<Saved>();

    let delta: RosterResponse = admin
        .get(&format!("/v1/roster?since={}", full.version))
        .await
        .ok();
    assert_eq!(delta.entries.len(), 1);
    assert_eq!(delta.entries[0].name, "Renombrada Apellido2");
    assert!(delta.version >= full.version);
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn the_public_leaderboard_needs_no_login_and_hides_surnames(pool: PgPool) {
    let admin = admin(&pool).await;
    admin
        .post("/v1/participants", &person("Ana", "Gómez"))
        .await
        .ok::<Saved>();

    let public = Client::new(&pool);
    let first = public.get("/v1/leaderboard").await;
    let etag = first.headers[header::ETAG].to_str().unwrap().to_owned();
    let board: Leaderboard = first.ok();
    assert_eq!(board.participants, 1);
    assert_eq!(
        (board.rows[0].number, board.rows[0].name.as_str()),
        (1, "Ana G.")
    );

    let unchanged = public
        .send("GET", "/v1/leaderboard", None, &[("if-none-match", &etag)])
        .await;
    assert_eq!(unchanged.status, StatusCode::NOT_MODIFIED);

    let found: Leaderboard = public.get("/v1/leaderboard?search=an").await.ok();
    assert_eq!(found.rows.len(), 1);
    let none: Leaderboard = public.get("/v1/leaderboard?search=zzz").await.ok();
    assert!(none.rows.is_empty());
}

// ------------------------------------------------------------ live events

/// One open `/v1/events` stream, read event by event.
struct Events {
    body: Body,
    buf: String,
}

impl Events {
    async fn open(client: &Client, logged_in: bool) -> Self {
        let mut req = Request::builder()
            .uri("/v1/events")
            .header(wire::PROTOCOL_HEADER, wire::PROTOCOL_VERSION.to_string());
        if let (true, Some(t)) = (logged_in, &client.token) {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let resp = client
            .app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        Self {
            body: resp.into_body(),
            buf: String::new(),
        }
    }

    /// The next event's name and data, skipping keep-alive comments.
    async fn next(&mut self) -> (String, String) {
        loop {
            if let Some(end) = self.buf.find("\n\n") {
                let block: String = self.buf.drain(..end + 2).collect();
                let field = |name: &str| {
                    block
                        .lines()
                        .find_map(|l| l.strip_prefix(name))
                        .map(|v| v.trim().to_owned())
                };
                if let Some(event) = field("event:") {
                    return (event, field("data:").unwrap_or_default());
                }
                continue;
            }
            let frame = tokio::time::timeout(std::time::Duration::from_secs(5), self.body.frame())
                .await
                .expect("an event within 5 s")
                .expect("the stream stays open")
                .unwrap();
            if let Ok(bytes) = frame.into_data() {
                self.buf.push_str(std::str::from_utf8(&bytes).unwrap());
            }
        }
    }
}

/// Open screens hear about a change the moment it commits, so nobody has to
/// reload. An anonymous stream, the public leaderboard, hears only scores.
#[sqlx::test(migrator = "MIGRATIONS")]
async fn changes_reach_every_open_stream(pool: PgPool) {
    let admin = admin(&pool).await;
    let mut staff = Events::open(&admin, true).await;
    let mut public = Events::open(&admin, false).await;
    assert_eq!(staff.next().await.0, "ready");
    assert_eq!(public.next().await.0, "ready");

    admin
        .post(
            "/v1/churches",
            &ChurchInput {
                name: "Central".into(),
                address: None,
            },
        )
        .await
        .ok::<Saved>();
    let change = |topic: &str| ("change".to_owned(), topic.to_owned());
    assert_eq!(staff.next().await, change("churches"));
    assert_eq!(staff.next().await, change("participants"));

    admin
        .post("/v1/participants", &person("Ana", "Gómez"))
        .await
        .ok::<Saved>();
    assert_eq!(
        public.next().await,
        change("scores"),
        "churches and participants are not for anonymous eyes"
    );
}

// --------------------------------------------------------- points by hand

async fn id_of(pool: &PgPool, number: i32) -> i32 {
    sqlx::query_scalar("SELECT id FROM participant WHERE participant_number = $1")
        .bind(number)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn adjustment(delta: i32, reason: &str) -> PointsAdjustment {
    PointsAdjustment {
        client_request_id: new_client_scan_id(),
        delta,
        reason: reason.into(),
    }
}

/// Points by hand need a reason, stop at zero and say what was really
/// taken, and the same request sent twice counts once [decision 4].
#[sqlx::test(migrator = "MIGRATIONS")]
async fn points_by_hand_need_a_reason_stop_at_zero_and_count_once(pool: PgPool) {
    let admin = admin(&pool).await;
    people(&admin, 1).await;
    let id = id_of(&pool, 1).await;
    let path = format!("/v1/participants/{id}/points");

    let add = adjustment(5, "Ayudó a recoger");
    let first: PointsAdjusted = admin.post(&path, &add).await.ok();
    let again: PointsAdjusted = admin.post(&path, &add).await.ok();
    assert_eq!((first.applied, first.new_total), (5, 5));
    assert_eq!(again, first, "a double tap counts once");

    let removed: PointsAdjusted = admin
        .post(&path, &adjustment(-8, "Se salió de la fila"))
        .await
        .ok();
    assert_eq!(
        (removed.requested, removed.applied, removed.new_total),
        (8, 5, 0),
        "Tenía 5; se quitaron 5 y quedó en 0"
    );

    for refused in [adjustment(3, "   "), adjustment(0, "Nada")] {
        assert_eq!(
            admin.post(&path, &refused).await.status,
            StatusCode::BAD_REQUEST
        );
    }

    let history: PointHistory = admin
        .get(&format!("/v1/participants/{id}/history"))
        .await
        .ok();
    assert_eq!(history.total, 0);
    let rows: Vec<_> = history
        .entries
        .iter()
        .map(|e| (e.delta, e.requested, e.source, e.reason.as_deref()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                -5,
                Some(8),
                EntrySource::Manual,
                Some("Se salió de la fila")
            ),
            (5, None, EntrySource::Manual, Some("Ayudó a recoger")),
        ],
        "newest first, with the capped removal's request"
    );
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn only_the_manual_points_permission_changes_points_by_hand(pool: PgPool) {
    let admin = admin(&pool).await;
    people(&admin, 1).await;
    let id = id_of(&pool, 1).await;
    admin
        .post("/v1/users", &staff_input("sin_manual", vec![]))
        .await
        .ok::<Saved>();
    let staff = Client::login(&pool, "sin_manual", "clave-staff-1").await;

    let points = staff
        .post(
            &format!("/v1/participants/{id}/points"),
            &adjustment(5, "Intento"),
        )
        .await;
    assert_eq!(points.status, StatusCode::FORBIDDEN);
    let cancel = staff
        .post(
            "/v1/scans/cancel",
            &CancelScanRequest {
                client_scan_id: new_client_scan_id(),
                reason: "Intento".into(),
            },
        )
        .await;
    assert_eq!(cancel.status, StatusCode::FORBIDDEN);

    let history = staff.get(&format!("/v1/participants/{id}/history")).await;
    assert_eq!(history.status, StatusCode::OK, "anyone logged in may look");
}

/// A scan recorded by mistake can be cancelled: that person loses its
/// points, nobody else's place or points change, and the history shows
/// both the scan and its removal [decisions 5, 20].
#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_mistaken_scan_can_be_cancelled(pool: PgPool) {
    let admin = admin(&pool).await;
    people(&admin, 2).await;
    let s1 = stage(&admin, "Etapa 1", Grouping::Individual, None).await;
    contest(&admin, s1, "Carrera", ContestKind::RankedScan, &[10, 9]).await;
    let activity = activity_of(&admin, "Carrera").await;
    admin
        .post(&format!("/v1/activities/{activity}/start"), &())
        .await
        .ok::<ControlResponse>();

    let wrong = ScanRequest {
        source: Source::Typed,
        ..tap(code_of(&pool, 1).await)
    };
    let right = tap(code_of(&pool, 2).await);
    let answer: ScanBatchResponse = admin
        .post(
            "/v1/scans",
            &ScanBatch {
                scans: vec![wrong.clone(), right],
            },
        )
        .await
        .ok();
    // Who placed first depends on the tap times; read each one's points.
    let points = |i: usize| answer.results[i].points_awarded.unwrap();
    let (wrong_points, right_points) = (points(0), points(1));
    let (one, two) = (id_of(&pool, 1).await, id_of(&pool, 2).await);
    let history = |id: i32| format!("/v1/participants/{id}/history");

    let before: PointHistory = admin.get(&history(one)).await.ok();
    assert_eq!(before.entries[0].source, EntrySource::Typed);
    assert_eq!(before.entries[0].cancel_scan, Some(wrong.client_scan_id));

    let req = CancelScanRequest {
        client_scan_id: wrong.client_scan_id,
        reason: "Camiseta equivocada".into(),
    };
    let done: CancelScanResponse = admin.post("/v1/scans/cancel", &req).await.ok();
    assert_eq!(
        (done.status, done.removed, done.new_total),
        (CancelStatus::Ok, wrong_points, 0)
    );
    let again: CancelScanResponse = admin.post("/v1/scans/cancel", &req).await.ok();
    assert_eq!(again.status, CancelStatus::AlreadyCancelled);

    let other: PointHistory = admin.get(&history(two)).await.ok();
    assert_eq!(
        other.total, right_points,
        "the other person keeps their points"
    );

    let after: PointHistory = admin.get(&history(one)).await.ok();
    assert_eq!(after.entries[0].delta, -wrong_points);
    assert_eq!(
        after.entries[0].reason.as_deref(),
        Some("Registro anulado: Camiseta equivocada")
    );
    assert!(after.entries[1].cancelled);
    assert_eq!(after.entries[1].cancel_scan, None, "not offered twice");

    let unknown = CancelScanRequest {
        client_scan_id: new_client_scan_id(),
        reason: "Nada".into(),
    };
    assert_eq!(
        admin.post("/v1/scans/cancel", &unknown).await.status,
        StatusCode::BAD_REQUEST,
        "a scan still in a phone's queue"
    );
}

// ------------------------------------------------------ sessions and audit

/// A lost phone is cut off from afar: the admin sees where a person is
/// logged in and closes that one session; the phone's next request is
/// refused while the person's other device keeps working.
#[sqlx::test(migrator = "MIGRATIONS")]
async fn an_admin_can_log_out_a_lost_phone(pool: PgPool) {
    let admin = admin(&pool).await;
    admin
        .post("/v1/users", &staff_input("ana", vec![]))
        .await
        .ok::<Saved>();
    let laptop = Client::login(&pool, "ana", "clave-staff-1").await;
    let phone = Client::login(&pool, "ana", "clave-staff-1").await;
    let users: Vec<User> = admin.get("/v1/users").await.ok();
    let ana = users.iter().find(|u| u.username == "ana").unwrap().id;
    let sessions_of = format!("/v1/users/{ana}/sessions");

    // Most recently used first: the phone, which just asked something.
    phone.get("/v1/auth/me").await.ok::<Me>();
    let sessions: Vec<SessionInfo> = admin.get(&sessions_of).await.ok();
    assert_eq!(sessions.len(), 2);
    let lost = sessions[0].id;

    let done: Saved = admin
        .post(&format!("/v1/sessions/{lost}/revoke"), &())
        .await
        .ok();
    assert_eq!(done.id, ana);
    assert_eq!(
        phone.get("/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(laptop.get("/v1/auth/me").await.status, StatusCode::OK);
    let left: Vec<SessionInfo> = admin.get(&sessions_of).await.ok();
    assert_eq!(left.len(), 1);

    assert_eq!(
        laptop.get(&sessions_of).await.status,
        StatusCode::FORBIDDEN,
        "only the admin sees and closes sessions"
    );
    let log: Vec<AuditEntry> = admin.get("/v1/audit").await.ok();
    assert_eq!(log[0].what, "Cerró la sesión de ana en prueba");
}

/// The admin reads what happened in words, newest first and page by page,
/// and every change of points across everyone, filtered to those by hand.
#[sqlx::test(migrator = "MIGRATIONS")]
async fn the_admin_sees_what_happened_in_words(pool: PgPool) {
    let admin = admin(&pool).await;
    people(&admin, 1).await;
    let s1 = stage(&admin, "Etapa 1", Grouping::Individual, None).await;
    contest(&admin, s1, "Carrera", ContestKind::RankedScan, &[10]).await;
    let activity = activity_of(&admin, "Carrera").await;
    admin
        .post(&format!("/v1/activities/{activity}/start"), &())
        .await
        .ok::<ControlResponse>();
    let id = id_of(&pool, 1).await;
    admin
        .post(
            &format!("/v1/participants/{id}/points"),
            &adjustment(5, "Ayudó a recoger"),
        )
        .await
        .ok::<PointsAdjusted>();

    let log: Vec<AuditEntry> = admin.get("/v1/audit").await.ok();
    let words: Vec<&str> = log.iter().map(|e| e.what.as_str()).collect();
    assert_eq!(words[0], "Inició «Carrera»");
    assert!(
        words.contains(&"Registró al participante #1 Nombre1 Apellido1"),
        "got {words:?}"
    );
    assert_eq!(log[0].by.as_deref(), Some("Ada Admin"));

    let older: Vec<AuditEntry> = admin
        .get(&format!("/v1/audit?before={}", log[0].id))
        .await
        .ok();
    assert_eq!(older.len(), log.len() - 1, "the next page starts after it");

    let feed: Vec<PointFeedEntry> = admin.get("/v1/audit/points?manual=true").await.ok();
    assert_eq!(feed.len(), 1);
    assert_eq!(feed[0].participant, "#1 Nombre1 Apellido1");
    assert_eq!(
        (feed[0].entry.delta, feed[0].entry.reason.as_deref()),
        (5, Some("Ayudó a recoger"))
    );
}

// ----------------------------------------------------------------- reports

/// The organisers get the event in numbers with a church ranking, and the
/// whole event as one Excel workbook. Only the admin may.
#[sqlx::test(migrator = "MIGRATIONS")]
async fn the_admin_gets_the_event_in_numbers_and_in_excel(pool: PgPool) {
    use calamine::Reader as _;

    let admin = admin(&pool).await;
    let central: Saved = admin
        .post(
            "/v1/churches",
            &ChurchInput {
                name: "Central".into(),
                address: None,
            },
        )
        .await
        .ok();
    for (first, church) in [
        ("Ana", Some(central.id)),
        ("Luis", Some(central.id)),
        ("Eva", None),
    ] {
        let input = ParticipantInput {
            church_id: church,
            ..person(first, "Prueba")
        };
        admin.post("/v1/participants", &input).await.ok::<Saved>();
    }
    let s1 = stage(&admin, "Etapa 1", Grouping::Individual, None).await;
    contest(&admin, s1, "Carrera", ContestKind::RankedScan, &[10, 9]).await;
    let activity = activity_of(&admin, "Carrera").await;
    admin
        .post(&format!("/v1/activities/{activity}/start"), &())
        .await
        .ok::<ControlResponse>();
    admin
        .post(
            "/v1/scans",
            &ScanBatch {
                scans: vec![tap(code_of(&pool, 1).await)],
            },
        )
        .await
        .ok::<ScanBatchResponse>();
    let eva = id_of(&pool, 3).await;
    admin
        .post(
            &format!("/v1/participants/{eva}/points"),
            &adjustment(4, "Ayudó"),
        )
        .await
        .ok::<PointsAdjusted>();

    let summary: EventSummary = admin.get("/v1/reports/summary").await.ok();
    assert_eq!(
        (summary.participants, summary.points, summary.scans),
        (3, 14, 1)
    );
    let central = &summary.churches[0];
    assert_eq!(
        (central.name.as_str(), central.participants, central.total),
        ("Central", 2, 10)
    );
    assert_eq!(central.best.as_deref(), Some("#1 Ana Prueba"));
    assert_eq!(
        (summary.churches[1].name.as_str(), summary.churches[1].total),
        ("Sin iglesia", 4)
    );

    let reply = admin.get("/v1/reports/event.xlsx").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.headers[header::CONTENT_TYPE],
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    );
    let mut book: calamine::Xlsx<_> =
        calamine::open_workbook_from_rs(std::io::Cursor::new(reply.body)).unwrap();
    assert_eq!(
        book.sheet_names(),
        [
            "Clasificación",
            "Iglesias",
            "Actividades",
            "Resultados",
            "Movimientos"
        ]
    );
    let text = |range: &calamine::Range<calamine::Data>, row: usize, col: usize| {
        range
            .get((row, col))
            .map(ToString::to_string)
            .unwrap_or_default()
    };
    let standings = book.worksheet_range("Clasificación").unwrap();
    assert_eq!(
        (
            text(&standings, 1, 0),
            text(&standings, 1, 2),
            text(&standings, 1, 6)
        ),
        ("1".to_owned(), "Ana".to_owned(), "10".to_owned()),
        "first place, first name, total"
    );
    let results = book.worksheet_range("Resultados").unwrap();
    assert_eq!(text(&results, 1, 3), "Ana Prueba");
    assert_eq!(text(&results, 1, 6), "10");
    let ledger = book.worksheet_range("Movimientos").unwrap();
    assert_eq!(ledger.height(), 3, "a header and two changes of points");
    assert_eq!(text(&ledger, 2, 6), "A mano");

    admin
        .post("/v1/users", &staff_input("sin_admin", vec![]))
        .await
        .ok::<Saved>();
    let staff = Client::login(&pool, "sin_admin", "clave-staff-1").await;
    assert_eq!(
        staff.get("/v1/reports/event.xlsx").await.status,
        StatusCode::FORBIDDEN
    );
}

// -------------------------------------------------------- least privilege

/// On the server the API logs in as a restricted role [plan 4.15]. The whole
/// event still runs through it, while writing the points ledger directly is
/// refused: only the point functions can, and every change lands in it.
#[sqlx::test(migrator = "MIGRATIONS")]
async fn the_api_runs_the_event_on_a_role_that_cannot_touch_points(pool: PgPool) {
    let mut suffix = [0u8; 4];
    getrandom::fill(&mut suffix).unwrap();
    let role = format!("pm_api_test_{}", pm_core::ids::to_hex(&suffix));
    sqlx::query("SELECT grant_api_role($1, 'clave-de-prueba-larga')")
        .bind(&role)
        .execute(&pool)
        .await
        .unwrap();
    let options = (*pool.connect_options())
        .clone()
        .username(&role)
        .password("clave-de-prueba-larga");
    let restricted = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect_with(options)
        .await
        .unwrap();

    // Only the first admin is put in by the owner, as `create-admin` does.
    let hash = pm_core::secret::hash("clave-admin-1").unwrap();
    sqlx::query(
        "INSERT INTO app_user (first_name, last_name, username, password_hash, role)
         VALUES ('Ada', 'Admin', 'admin', $1, 'admin')",
    )
    .bind(hash)
    .execute(&pool)
    .await
    .unwrap();
    let admin = Client::login(&restricted, "admin", "clave-admin-1").await;

    people(&admin, 3).await;
    let s1 = stage(&admin, "Etapa 1", Grouping::Individual, None).await;
    contest(&admin, s1, "Carrera", ContestKind::RankedScan, &[10, 9]).await;
    let activity = activity_of(&admin, "Carrera").await;
    admin
        .post(&format!("/v1/activities/{activity}/start"), &())
        .await
        .ok::<ControlResponse>();
    let first = tap(code_of(&pool, 1).await);
    let scanned: ScanBatchResponse = admin
        .post(
            "/v1/scans",
            &ScanBatch {
                scans: vec![first.clone()],
            },
        )
        .await
        .ok();
    assert_eq!(scanned.results[0].status, ScanStatus::Ok);
    let second = id_of(&pool, 2).await;
    admin
        .post(
            &format!("/v1/participants/{second}/points"),
            &adjustment(3, "Ayudó"),
        )
        .await
        .ok::<PointsAdjusted>();
    admin
        .post(
            "/v1/scans/cancel",
            &CancelScanRequest {
                client_scan_id: first.client_scan_id,
                reason: "Prueba".into(),
            },
        )
        .await
        .ok::<CancelScanResponse>();
    admin
        .post(&format!("/v1/activities/{activity}/reset"), &())
        .await
        .ok::<Saved>();
    admin
        .post(&format!("/v1/stages/{s1}/delete"), &())
        .await
        .ok::<Saved>();
    assert_eq!(
        admin.get("/v1/reports/event.xlsx").await.status,
        StatusCode::OK
    );

    for sql in [
        "UPDATE participant_score SET total = 999",
        "UPDATE point_audit SET points = 999",
        "DELETE FROM point_audit",
        "DELETE FROM scan",
        "INSERT INTO manual_request (client_request_id, participant_id, user_id, delta)
         VALUES (gen_random_uuid(), 1, 1, 5)",
        "SELECT _apply_points(1, NULL, NULL, 1, 'add', 5, 'manual', NULL, NULL, NULL, 'x', now())",
    ] {
        let refused = sqlx::query(sql).execute(&restricted).await.unwrap_err();
        assert!(
            refused.to_string().contains("permission denied"),
            "{sql}\n-> {refused}"
        );
    }

    let problems: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM check_invariants()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(problems, 0, "the ledger and the totals agree");

    // Roles outlive the test database; this one must not.
    restricted.close().await;
    for sql in [format!("DROP OWNED BY {role}"), format!("DROP ROLE {role}")] {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&pool)
            .await
            .unwrap();
    }
}
