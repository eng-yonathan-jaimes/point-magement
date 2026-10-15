//! Load test: many staff phones scanning one ranked activity at once
//! [plan section 6, "Load"].
//!
//! Plays `--phones` phones against a running server over real HTTP, each
//! logged in as its own staff user and sending what phones send on the day:
//! new taps, the same shirt tapped again, retries that reuse a scan id
//! (an answer lost on a weak signal), late uploads whose tap time is earlier
//! than scans already recorded (a phone back from an outage), and the
//! "what is running" check every five seconds. Then it ends the activity
//! and reports how fast the server answered and whether every rule held.
//!
//! **Run it against a server and database of its own, never the event's.**
//! It imports participants, creates a stage, a contest and staff users, and
//! starts an activity. See docs/development.md, "Load test".
//!
//! ```text
//! cargo run --release --features loadtest --bin loadtest -- \
//!     --server http://localhost:8081 --password <admin password> \
//!     --phones 20 --seconds 60 --database-url postgres://…/pm_load
//! ```

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use pm_core::ids::new_client_scan_id;
use pm_core::wire::{
    self, ContestInput, ContestKind, ControlResponse, ControlStatus, Grouping, ImportRequest,
    ImportResponse, LoginRequest, LoginResponse, PROTOCOL_HEADER, PROTOCOL_VERSION, Permission,
    Role, RosterResponse, Saved, ScanBatch, ScanBatchResponse, ScanRequest, ScanStatus, Schedule,
    Source, StageInput, UserInput,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Password of every staff user the test creates.
const STAFF_PASSWORD: &str = "clave-carga-1";
/// How often each phone asks what is running, as the app does.
const POLL_EVERY: Duration = Duration::from_secs(5);

struct Options {
    server: String,
    user: String,
    password: String,
    phones: usize,
    seconds: u64,
    participants: usize,
    database_url: Option<String>,
    p95_ms: u64,
}

/// Reads the command line.
/// `--phones 20` -> `Options { phones: 20, .. }`
fn options() -> Result<Options> {
    let mut o = Options {
        server: String::new(),
        user: "admin".to_owned(),
        password: std::env::var("PM_ADMIN_PASSWORD").unwrap_or_default(),
        phones: 20,
        seconds: 60,
        participants: 300,
        database_url: None,
        p95_ms: 300,
    };
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        if flag == "--help" || flag == "-h" {
            println!(
                "loadtest --server URL [--user admin] [--password P | PM_ADMIN_PASSWORD]\n\
                 \x20        [--phones 20] [--seconds 60] [--participants 300]\n\
                 \x20        [--database-url URL] [--p95-ms 300]\n\
                 Run it against a server and database of its own, never the event's."
            );
            std::process::exit(0);
        }
        let value = args
            .next()
            .with_context(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--server" => value.trim_end_matches('/').clone_into(&mut o.server),
            "--user" => o.user = value,
            "--password" => o.password = value,
            "--phones" => o.phones = value.parse().context("--phones")?,
            "--seconds" => o.seconds = value.parse().context("--seconds")?,
            "--participants" => o.participants = value.parse().context("--participants")?,
            "--database-url" => o.database_url = Some(value),
            "--p95-ms" => o.p95_ms = value.parse().context("--p95-ms")?,
            other => bail!("unknown option {other}; try --help"),
        }
    }
    if o.server.is_empty() {
        bail!("--server is required; try --help");
    }
    if o.password.is_empty() {
        bail!("give the admin password with --password or PM_ADMIN_PASSWORD");
    }
    Ok(o)
}

// ---------------------------------------------------------------- client

/// One logged-in client speaking the API's MessagePack.
#[derive(Clone)]
struct Api {
    http: reqwest::Client,
    base: String,
    token: Option<String>,
}

impl Api {
    /// Sends a request and decodes the answer.
    /// ("POST", "/v1/scans", batch) -> ScanBatchResponse
    async fn call<T: Serialize, R: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&T>,
    ) -> Result<R> {
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base))
            .header(PROTOCOL_HEADER, PROTOCOL_VERSION.to_string());
        if let Some(t) = &self.token {
            req = req.bearer_auth(t);
        }
        if let Some(b) = body {
            req = req
                .header("content-type", wire::CONTENT_TYPE)
                .body(wire::encode("request", b)?);
        }
        let resp = req.send().await?;
        let status = resp.status();
        let bytes = resp.bytes().await?;
        if !status.is_success() {
            let message = wire::decode::<wire::ErrorBody>("ErrorBody", &bytes)
                .map_or_else(|_| String::new(), |e| e.message);
            bail!("{path}: {status} {message}");
        }
        Ok(wire::decode("reply", &bytes)?)
    }

    async fn get<R: DeserializeOwned>(&self, path: &str) -> Result<R> {
        self.call::<(), R>(reqwest::Method::GET, path, None).await
    }

    async fn post<T: Serialize, R: DeserializeOwned>(&self, path: &str, body: &T) -> Result<R> {
        self.call(reqwest::Method::POST, path, Some(body)).await
    }

    /// Logs in as `user`.
    /// ("carga01", "…") -> Api with a token
    async fn login(&self, user: &str, password: &str) -> Result<Self> {
        let resp: LoginResponse = self
            .post(
                "/v1/auth/login",
                &LoginRequest {
                    username: user.to_owned(),
                    password: password.to_owned(),
                    device_label: "prueba de carga".to_owned(),
                },
            )
            .await?;
        Ok(Self {
            token: Some(resp.token),
            ..self.clone()
        })
    }
}

/// Milliseconds since 1970.
fn now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(i64::MAX)
}

/// A small, fast random source; the test needs variety, not secrecy.
struct Dice(u64);

impl Dice {
    /// Seeds from the system.
    /// () -> Dice(random)
    fn new() -> Self {
        let mut seed = [0u8; 8];
        let _ = getrandom::fill(&mut seed);
        Self(u64::from_le_bytes(seed) | 1)
    }

    /// Rolls 0..n.
    /// 100 -> 0..=99
    fn below(&mut self, n: u64) -> u64 {
        // xorshift64
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }
}

// ------------------------------------------------------------------ setup

/// Creates what the test scans: participants, a stage and a ranked contest,
/// and one staff user per phone. Returns the activity id and every code.
/// (admin, options) -> (activity 12, [code; 300])
async fn setup(admin: &Api, o: &Options) -> Result<(i32, Vec<[u8; 16]>)> {
    let tag = now_ms() % 1_000_000;
    let mut csv = String::from("nombre;apellido\n");
    for i in 0..o.participants {
        let _ = writeln!(csv, "Carga{i};Prueba{tag}");
    }
    let imported: ImportResponse = admin
        .post(
            "/v1/participants/import",
            &ImportRequest {
                file_name: "carga.csv".to_owned(),
                bytes: csv.into_bytes(),
            },
        )
        .await?;
    if !imported.errors.is_empty() {
        bail!("import refused: {:?}", imported.errors);
    }

    let stage: Saved = admin
        .post(
            "/v1/stages",
            &StageInput {
                name: format!("Prueba de carga {tag}"),
                sort_order: 999,
                grouping: Grouping::Individual,
                block_size: None,
            },
        )
        .await?;
    let contest_name = format!("Carrera de carga {tag}");
    admin
        .post::<_, Saved>(
            "/v1/contests",
            &ContestInput {
                stage_id: stage.id,
                name: contest_name.clone(),
                description: None,
                sort_order: 0,
                kind: ContestKind::RankedScan,
                ladder: (1..=20).rev().map(|p| p * 5).collect(),
                fixed_points: None,
                default_points: 1,
                planned_start_ms: None,
            },
        )
        .await?;
    let schedule: Schedule = admin.get("/v1/schedule").await?;
    let activity = schedule
        .stages
        .iter()
        .flat_map(|s| &s.contests)
        .find(|c| c.name == contest_name)
        .map(|c| c.activity_id)
        .context("the contest just created is not on the schedule")?;

    for i in 1..=o.phones {
        let created = admin
            .post::<_, Saved>(
                "/v1/users",
                &UserInput {
                    username: format!("carga{i:02}"),
                    first_name: "Teléfono".to_owned(),
                    last_name: format!("{i:02}"),
                    role: Role::Staff,
                    active: true,
                    permissions: vec![Permission::Scan],
                    password: Some(STAFF_PASSWORD.to_owned()),
                    access_code: None,
                    team_ids: vec![],
                },
            )
            .await;
        // A rerun finds them already there, with the same password.
        if let Err(e) = created
            && !e.to_string().contains("409")
        {
            return Err(e);
        }
    }

    let roster: RosterResponse = admin.get("/v1/roster").await?;
    let codes = roster
        .entries
        .iter()
        .filter(|e| e.active)
        .map(|e| e.code)
        .collect::<Vec<_>>();
    if codes.is_empty() {
        bail!("no participants to scan");
    }
    Ok((activity, codes))
}

// ------------------------------------------------------------------ phones

#[derive(Default)]
struct PhoneStats {
    scan_ms: Vec<u64>,
    poll_ms: Vec<u64>,
    statuses: BTreeMap<String, usize>,
    failures: Vec<String>,
}

/// One phone: taps until the deadline, the way staff do.
/// (phone 3, codes, 60 s) -> PhoneStats { scan_ms: [..], .. }
async fn phone(
    api: Api,
    codes: Arc<Vec<[u8; 16]>>,
    started_ms: i64,
    deadline: Instant,
) -> PhoneStats {
    let mut dice = Dice::new();
    let mut stats = PhoneStats::default();
    let mut sent: Vec<ScanRequest> = Vec::new();
    let mut next_poll = Instant::now();

    while Instant::now() < deadline {
        if Instant::now() >= next_poll {
            let t = Instant::now();
            match api
                .get::<wire::ActivityStatus>("/v1/activity/current")
                .await
            {
                Ok(_) => stats.poll_ms.push(elapsed_ms(t)),
                Err(e) => stats.failures.push(e.to_string()),
            }
            next_poll += POLL_EVERY;
        }

        let mut scans = Vec::new();
        for _ in 0..=dice.below(3) {
            let roll = dice.below(100);
            let scan = if roll < 10 && !sent.is_empty() {
                // The answer was lost: the same scan, same id, again.
                let i = usize::try_from(dice.below(sent.len() as u64)).unwrap_or(0);
                sent[i].clone()
            } else {
                // Mostly now; one in ten a late upload from up to 25 s ago,
                // but never before the activity began.
                let back = if roll < 20 {
                    15_000 + dice.below(10_000)
                } else {
                    dice.below(500)
                };
                let tapped = (now_ms() - i64::try_from(back).unwrap_or(0)).max(started_ms + 100);
                let code = codes[usize::try_from(dice.below(codes.len() as u64)).unwrap_or(0)];
                ScanRequest {
                    client_scan_id: new_client_scan_id(),
                    code,
                    source: Source::Nfc,
                    tapped_at_ms: tapped,
                }
            };
            scans.push(scan);
        }

        let t = Instant::now();
        match api
            .post::<_, ScanBatchResponse>(
                "/v1/scans",
                &ScanBatch {
                    scans: scans.clone(),
                },
            )
            .await
        {
            Ok(resp) => {
                stats.scan_ms.push(elapsed_ms(t));
                for r in &resp.results {
                    *stats.statuses.entry(format!("{:?}", r.status)).or_default() += 1;
                    if r.status == ScanStatus::NoActiveActivity
                        || r.status == ScanStatus::UnknownCode
                    {
                        stats.failures.push(format!("unexpected {:?}", r.status));
                    }
                }
                sent.extend(scans);
            }
            Err(e) => stats.failures.push(e.to_string()),
        }

        // A person walks up every half second or so.
        tokio::time::sleep(Duration::from_millis(200 + dice.below(600))).await;
    }
    stats
}

/// Milliseconds since `t`.
fn elapsed_ms(t: Instant) -> u64 {
    u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The value below which `p` percent of `values` fall.
/// ([10, 20, 30, 40], 50) -> 20
fn percentile(sorted: &[u64], p: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let i = (sorted.len() * p).div_ceil(100).saturating_sub(1);
    sorted[i.min(sorted.len() - 1)]
}

// ------------------------------------------------------------------- main

#[tokio::main]
async fn main() -> Result<()> {
    let o = options()?;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;
    let anonymous = Api {
        http,
        base: o.server.clone(),
        token: None,
    };
    let admin = anonymous
        .login(&o.user, &o.password)
        .await
        .context("admin login")?;

    println!(
        "Preparando: {} participantes y {} teléfonos…",
        o.participants, o.phones
    );
    let (activity, codes) = setup(&admin, &o).await?;
    let started: ControlResponse = admin
        .post(&format!("/v1/activities/{activity}/start"), &())
        .await?;
    if started.status != ControlStatus::Ok {
        bail!(
            "could not start the test activity ({:?}); is another one running?",
            started.status
        );
    }
    let started_ms = started.current.map_or_else(now_ms, |c| c.started_at_ms);

    let mut phones = Vec::new();
    for i in 1..=o.phones {
        phones.push(
            anonymous
                .login(&format!("carga{i:02}"), STAFF_PASSWORD)
                .await?,
        );
    }

    println!("Registrando durante {} s…", o.seconds);
    let codes = Arc::new(codes);
    let deadline = Instant::now() + Duration::from_secs(o.seconds);
    let mut set = tokio::task::JoinSet::new();
    for api in phones {
        set.spawn(phone(api, Arc::clone(&codes), started_ms, deadline));
    }
    let mut all = PhoneStats::default();
    while let Some(done) = set.join_next().await {
        let s = done?;
        all.scan_ms.extend(s.scan_ms);
        all.poll_ms.extend(s.poll_ms);
        all.failures.extend(s.failures);
        for (k, v) in s.statuses {
            *all.statuses.entry(k).or_default() += v;
        }
    }

    admin
        .post::<_, ControlResponse>(&format!("/v1/activities/{activity}/end"), &())
        .await?;

    let mut ok = report(&mut all, o.p95_ms);
    if let Some(url) = &o.database_url {
        ok &= rules_hold(url, activity).await?;
    } else {
        println!("Sin --database-url no se comprueban las reglas de puntos.");
    }

    println!();
    if ok {
        println!("RESULTADO: APROBADO");
        Ok(())
    } else {
        println!("RESULTADO: FALLIDO");
        std::process::exit(1);
    }
}

/// Prints how fast the server answered and what came back; false if any
/// request failed or the p95 is over the limit.
/// (stats, 300) -> true when p95 25 ms and no failures
fn report(all: &mut PhoneStats, p95_limit_ms: u64) -> bool {
    all.scan_ms.sort_unstable();
    all.poll_ms.sort_unstable();
    let p95 = percentile(&all.scan_ms, 95);
    println!();
    println!("Envíos de registros: {}", all.scan_ms.len());
    println!(
        "  tiempo de respuesta: p50 {} ms · p95 {} ms · p99 {} ms · máx {} ms",
        percentile(&all.scan_ms, 50),
        p95,
        percentile(&all.scan_ms, 99),
        all.scan_ms.last().copied().unwrap_or(0)
    );
    println!(
        "Consultas de actividad: {} · p95 {} ms",
        all.poll_ms.len(),
        percentile(&all.poll_ms, 95)
    );
    for (status, n) in &all.statuses {
        println!("  {status}: {n}");
    }

    let mut ok = true;
    if !all.failures.is_empty() {
        ok = false;
        println!("Fallos: {}", all.failures.len());
        for f in all.failures.iter().take(10) {
            println!("  {f}");
        }
    }
    if p95 > p95_limit_ms {
        ok = false;
        println!("p95 de {p95} ms supera el límite de {p95_limit_ms} ms");
    }
    ok
}

/// Checks every rule in the database once the activity has ended: each
/// participant counted once, places without gaps, `check_invariants()` empty.
/// (url, activity 12) -> true when all hold
async fn rules_hold(url: &str, activity: i32) -> Result<bool> {
    let db = sqlx::PgPool::connect(url).await.context("--database-url")?;
    let problems: Vec<(String, String)> =
        sqlx::query_as("SELECT problem, detail FROM check_invariants()")
            .fetch_all(&db)
            .await?;
    let (scans, top): (i64, Option<i32>) =
        sqlx::query_as("SELECT COUNT(*), MAX(position) FROM scan WHERE activity_id = $1")
            .bind(activity)
            .fetch_one(&db)
            .await?;

    let mut ok = true;
    println!(
        "Registros guardados: {scans}; puestos del 1 al {}",
        top.unwrap_or(0)
    );
    if i64::from(top.unwrap_or(0)) != scans {
        ok = false;
        println!("Los puestos no van seguidos del 1 al {scans}");
    }
    if problems.is_empty() {
        println!("Reglas de puntos: todas se cumplen");
    } else {
        ok = false;
        println!("Reglas de puntos incumplidas: {}", problems.len());
        for (p, d) in problems.iter().take(10) {
            println!("  {p}: {d}");
        }
    }
    Ok(ok)
}
