//! The point rules, tested against a real PostgreSQL.
//!
//! Every test gets a fresh database with `migrations/` applied, courtesy of
//! `#[sqlx::test]`. DATABASE_URL must point at a server where the user can
//! create databases.
//!
//! Each test ends by asserting `check_invariants()` returns nothing, so any
//! test that leaves the ledger, the cached totals or a ranking inconsistent
//! fails even if its own assertions pass.

// Test arithmetic turns small loop counters into seconds and ids; none of
// these values come near the limits the cast lints guard against.
#![allow(clippy::cast_precision_loss, clippy::cast_sign_loss)]

use sqlx::{PgPool, Row};

const MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

// ------------------------------------------------------------------ setup

struct World {
    admin: i32,
    staff: i32,
    stage: i32,
    contest: i32,
}

/// Two users, `participants` people numbered 1..=n, and one stage in blocks
/// of 20 with one contest.
async fn world(pool: &PgPool, participants: i32) -> World {
    let admin: i32 = sqlx::query_scalar(
        "INSERT INTO app_user (first_name, last_name, username, password_hash, role)
         VALUES ('Admin', 'Uno', 'admin', 'x', 'admin') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();

    let staff: i32 = sqlx::query_scalar(
        "INSERT INTO app_user (first_name, last_name, username, password_hash, role)
         VALUES ('Staff', 'Dos', 'staff', 'x', 'staff') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO participant (participant_number, code, first_name, last_name)
         SELECT n, lpad(to_hex(n), 32, '0'), 'Nombre' || n, 'Apellido' || n
           FROM generate_series(1, $1) n",
    )
    .bind(participants)
    .execute(pool)
    .await
    .unwrap();

    let stage: i32 = sqlx::query_scalar(
        "INSERT INTO stage (name, grouping_mode, block_size)
         VALUES ('Etapa 1', 'blocks', 20) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();

    let contest: i32 = sqlx::query_scalar(
        "INSERT INTO contest (stage_id, name) VALUES ($1, 'Carrera') RETURNING id",
    )
    .bind(stage)
    .fetch_one(pool)
    .await
    .unwrap();

    World {
        admin,
        staff,
        stage,
        contest,
    }
}

/// A pending activity in `contest`. `ladder` fills the scan ladder for
/// ranked activities or the contest ladder for team ones.
async fn activity(pool: &PgPool, contest: i32, mode: &str, ladder: &[i32]) -> i32 {
    let id: i32 = sqlx::query_scalar(
        "INSERT INTO activity (contest_id, name, scoring_mode, fixed_points, default_points)
         VALUES ($1, 'Actividad', $2::scoring_mode,
                 CASE WHEN $2 = 'fixed_scan' THEN 5 END, 1)
         RETURNING id",
    )
    .bind(contest)
    .bind(mode)
    .fetch_one(pool)
    .await
    .unwrap();

    for (i, pts) in ladder.iter().enumerate() {
        let position = i32::try_from(i).unwrap() + 1;
        let sql = if mode == "manual" {
            "INSERT INTO contest_points (contest_id, position, points) VALUES ($1, $2, $3)"
        } else {
            "INSERT INTO activity_scan_points (activity_id, position, points) VALUES ($1, $2, $3)"
        };
        let owner = if mode == "manual" { contest } else { id };
        sqlx::query(sql)
            .bind(owner)
            .bind(position)
            .bind(pts)
            .execute(pool)
            .await
            .unwrap();
    }
    id
}

/// Mark an activity as running since `secs_ago`, bypassing start_activity so
/// tests can place taps in the past.
async fn running_since(pool: &PgPool, activity: i32, secs_ago: f64) {
    sqlx::query(
        "UPDATE activity SET state = 'running',
                start_at = now() - make_interval(secs => $2), end_at = NULL
          WHERE id = $1",
    )
    .bind(activity)
    .bind(secs_ago)
    .execute(pool)
    .await
    .unwrap();
}

/// Mark an activity as ended `secs_ago`.
async fn ended_ago(pool: &PgPool, activity: i32, secs_ago: f64) {
    sqlx::query(
        "UPDATE activity SET state = 'ended', end_at = now() - make_interval(secs => $2)
          WHERE id = $1",
    )
    .bind(activity)
    .bind(secs_ago)
    .execute(pool)
    .await
    .unwrap();
}

fn code(number: i32) -> String {
    format!("{number:032x}")
}

fn uuid(k: u64) -> String {
    format!("00000000-0000-0000-0000-{k:012x}")
}

#[derive(Debug)]
struct Scan {
    status: String,
    previous_total: Option<i32>,
    points: Option<i32>,
    new_total: Option<i32>,
    position: Option<i32>,
}

/// Scan participant `number`, tapped `secs_ago` seconds before now.
async fn scan(pool: &PgPool, number: i32, user: i32, id: u64, secs_ago: f64) -> Scan {
    let row = sqlx::query(
        "SELECT * FROM record_scan($1, $2, 'nfc', $3::uuid,
                                   now() - make_interval(secs => $4))",
    )
    .bind(code(number))
    .bind(user)
    .bind(uuid(id))
    .bind(secs_ago)
    .fetch_one(pool)
    .await
    .unwrap();

    Scan {
        status: row.get("status"),
        previous_total: row.get("previous_total"),
        points: row.get("points_awarded"),
        new_total: row.get("new_total"),
        position: row.get("scan_position"),
    }
}

async fn total(pool: &PgPool, number: i32) -> i32 {
    sqlx::query_scalar(
        "SELECT ps.total FROM participant_score ps
           JOIN participant p ON p.id = ps.participant_id
          WHERE p.participant_number = $1",
    )
    .bind(number)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn team(pool: &PgPool, stage: i32, key: &str) -> i32 {
    sqlx::query_scalar("SELECT id FROM team WHERE stage_id = $1 AND team_key = $2")
        .bind(stage)
        .bind(key)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn award(
    pool: &PgPool,
    activity: i32,
    team: i32,
    user: i32,
    position: Option<i32>,
    points: Option<i32>,
) -> (String, Option<i32>, Option<i32>) {
    let row = sqlx::query(
        "SELECT status, points, members
           FROM award_team_points($1, $2, $3, $4, $5, NULL, NULL)",
    )
    .bind(activity)
    .bind(team)
    .bind(user)
    .bind(position)
    .bind(points)
    .fetch_one(pool)
    .await
    .unwrap();
    (row.get("status"), row.get("points"), row.get("members"))
}

async fn assert_invariants(pool: &PgPool) {
    let problems: Vec<(String, String)> =
        sqlx::query_as("SELECT problem, detail FROM check_invariants()")
            .fetch_all(pool)
            .await
            .unwrap();
    assert!(problems.is_empty(), "invariants broken: {problems:#?}");
}

// ------------------------------------------------------------------ teams

#[sqlx::test(migrator = "MIGRATIONS")]
async fn teams_follow_each_stage_rule(pool: PgPool) {
    let w = world(&pool, 50).await;

    let blocks: Vec<String> =
        sqlx::query_scalar("SELECT name FROM team WHERE stage_id = $1 ORDER BY team_key")
            .bind(w.stage)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(blocks, vec!["1–20", "21–40", "41–50"]);

    // 50 numbers leave 10 past 40: a block of their own. With only 45, the
    // 5 past 40 join 21–40, as the carnets print it.
    let key = |n: i32| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT team_key_for($1, 'blocks', 20)")
                .bind(n)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(key(41).await, "B2", "10 left over form their own block");
    sqlx::query("DELETE FROM participant_score WHERE participant_id IN (SELECT id FROM participant WHERE participant_number > 45)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM participant WHERE participant_number > 45")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(key(41).await, "B1", "5 left over join the block before");
    assert_eq!(key(45).await, "B1");
    assert_eq!(key(40).await, "B1");

    for (mode, expected) in [("last_digit", 10_i64), ("even_odd", 2)] {
        let stage: i32 = sqlx::query_scalar(
            "INSERT INTO stage (name, grouping_mode) VALUES ('x', $1::grouping_mode) RETURNING id",
        )
        .bind(mode)
        .fetch_one(&pool)
        .await
        .unwrap();
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM team WHERE stage_id = $1")
            .bind(stage)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(n, expected, "{mode}");
    }

    // #21 is in 21–40, ends in 1, and is odd.
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT team_name FROM v_team_member WHERE participant_number = 21 ORDER BY stage_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(names, vec!["21–40", "Terminan en 1", "Impares"]);
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_participant_registered_late_gets_a_block_team(pool: PgPool) {
    let w = world(&pool, 40).await;
    sqlx::query(
        "INSERT INTO participant (participant_number, code, first_name, last_name)
         VALUES (61, $1, 'Tarde', 'Llegó')",
    )
    .bind(code(61))
    .execute(&pool)
    .await
    .unwrap();

    // One number past 60 is too few for a block of its own: it joins the
    // last one, which now reaches it, as the carnets would print it.
    let t = team(&pool, w.stage, "B2").await;
    let members: Vec<i32> =
        sqlx::query_scalar("SELECT participant_number FROM v_team_member WHERE team_id = $1")
            .bind(t)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(members, vec![61]);
    let name: String = sqlx::query_scalar("SELECT name FROM team WHERE id = $1")
        .bind(t)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(name, "41–61");
}

// -------------------------------------------------------- ranked scanning

#[sqlx::test(migrator = "MIGRATIONS")]
async fn ranked_scans_follow_the_ladder_then_the_default(pool: PgPool) {
    let w = world(&pool, 10).await;
    let a = activity(&pool, w.contest, "ranked_scan", &[10, 9, 8]).await;
    running_since(&pool, a, 120.0).await;

    let mut got = Vec::new();
    for (k, number) in [1, 2, 3, 4].into_iter().enumerate() {
        let secs_ago = 60.0 - 10.0 * k as f64;
        let s = scan(&pool, number, w.staff, k as u64 + 1, secs_ago).await;
        assert_eq!(s.status, "ok");
        got.push((s.position, s.points));
    }
    assert_eq!(
        got,
        vec![
            (Some(1), Some(10)),
            (Some(2), Some(9)),
            (Some(3), Some(8)),
            (Some(4), Some(1))
        ]
    );
    assert_invariants(&pool).await;
}

/// The scenario from the plan: Luis is scanned on a fast phone and shown
/// 1st. Ana was tapped earlier on a slow phone; when her scan arrives she
/// takes 1st and Luis moves to 2nd, with a visible correction.
#[sqlx::test(migrator = "MIGRATIONS")]
async fn an_earlier_tap_arriving_late_moves_later_ones_down(pool: PgPool) {
    let w = world(&pool, 10).await;
    let a = activity(&pool, w.contest, "ranked_scan", &[10, 9, 8]).await;
    running_since(&pool, a, 120.0).await;

    let luis = scan(&pool, 2, w.staff, 1, 20.0).await;
    let sara = scan(&pool, 3, w.staff, 2, 10.0).await;
    assert_eq!((luis.position, luis.points), (Some(1), Some(10)));
    assert_eq!((sara.position, sara.points), (Some(2), Some(9)));

    let ana = scan(&pool, 1, w.staff, 3, 30.0).await;
    assert_eq!((ana.position, ana.points), (Some(1), Some(10)));

    assert_eq!(total(&pool, 1).await, 10);
    assert_eq!(total(&pool, 2).await, 9, "Luis corrected from 10 to 9");
    assert_eq!(total(&pool, 3).await, 8, "Sara corrected from 9 to 8");

    let corrections: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM point_audit WHERE source = 'system'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(corrections, 2, "one visible correction per person moved");
    assert_invariants(&pool).await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn after_the_grace_period_the_ranking_is_frozen(pool: PgPool) {
    let w = world(&pool, 10).await;
    let a = activity(&pool, w.contest, "ranked_scan", &[10, 9]).await;
    running_since(&pool, a, 3600.0).await;
    ended_ago(&pool, a, 60.0).await;

    // Within the grace period: ranked normally.
    let first = scan(&pool, 1, w.staff, 1, 2400.0).await;
    assert_eq!((first.position, first.points), (Some(1), Some(10)));

    // Now push the end past the 30-minute grace period.
    ended_ago(&pool, a, 31.0 * 60.0).await;

    // Tapped EARLIER than the first scan, but arrives too late to rank.
    let late = scan(&pool, 2, w.staff, 2, 3000.0).await;
    assert_eq!(late.status, "ok");
    assert_eq!(
        (late.position, late.points),
        (Some(2), Some(1)),
        "appended with default points"
    );
    assert_eq!(total(&pool, 1).await, 10, "the frozen ranking is untouched");
    assert_invariants(&pool).await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn fixed_scans_give_everyone_the_same(pool: PgPool) {
    let w = world(&pool, 5).await;
    let a = activity(&pool, w.contest, "fixed_scan", &[]).await;
    running_since(&pool, a, 60.0).await;

    for n in 1..=3 {
        let s = scan(&pool, n, w.staff, n as u64, 10.0).await;
        assert_eq!(
            (s.status.as_str(), s.points, s.position),
            ("ok", Some(5), None)
        );
    }
    assert_invariants(&pool).await;
}

// ------------------------------------------------ duplicates and retries

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_second_read_of_the_same_shirt_changes_nothing(pool: PgPool) {
    let w = world(&pool, 5).await;
    let a = activity(&pool, w.contest, "ranked_scan", &[10]).await;
    running_since(&pool, a, 60.0).await;

    scan(&pool, 1, w.staff, 1, 30.0).await;
    // Same phone, then a different staff member on another phone.
    for (id, user) in [(2, w.staff), (3, w.admin)] {
        let again = scan(&pool, 1, user, id, 20.0).await;
        assert_eq!(again.status, "duplicate");
        assert_eq!(again.points, Some(0));
        assert_eq!(again.new_total, Some(10));
    }
    assert_eq!(total(&pool, 1).await, 10);
    assert_invariants(&pool).await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_retry_gets_the_original_answer(pool: PgPool) {
    let w = world(&pool, 5).await;
    let a = activity(&pool, w.contest, "ranked_scan", &[10, 9]).await;
    running_since(&pool, a, 60.0).await;

    scan(&pool, 2, w.staff, 1, 40.0).await;
    let first = scan(&pool, 1, w.staff, 2, 30.0).await;
    let retry = scan(&pool, 1, w.staff, 2, 30.0).await;

    assert_eq!(retry.status, "already_processed");
    assert_eq!(
        (
            retry.previous_total,
            retry.points,
            retry.new_total,
            retry.position
        ),
        (
            first.previous_total,
            first.points,
            first.new_total,
            first.position
        ),
        "a phone that lost the first answer must see the same numbers"
    );
    assert_invariants(&pool).await;
}

/// A number typed by staff counts like a chip read, is kept as 'typed' for
/// the audit, and a retry of it is answered with the same numbers.
#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_typed_number_counts_like_a_read_and_is_marked_typed(pool: PgPool) {
    let w = world(&pool, 5).await;
    let a = activity(&pool, w.contest, "ranked_scan", &[10, 9]).await;
    running_since(&pool, a, 60.0).await;

    let typed = |id: u64| {
        sqlx::query(
            "SELECT * FROM record_scan($1, $2, 'typed', $3::uuid, now() - interval '10 seconds')",
        )
        .bind(code(3))
        .bind(w.staff)
        .bind(uuid(id))
    };
    let first = typed(1).fetch_one(&pool).await.unwrap();
    let retry = typed(1).fetch_one(&pool).await.unwrap();

    assert_eq!(first.get::<String, _>("status"), "ok");
    assert_eq!(first.get::<Option<i32>, _>("points_awarded"), Some(10));
    assert_eq!(retry.get::<String, _>("status"), "already_processed");
    assert_eq!(retry.get::<Option<i32>, _>("points_awarded"), Some(10));

    let (scan_source, ledger_source): (String, String) = sqlx::query_as(
        "SELECT s.source::TEXT, x.source::TEXT
           FROM scan s JOIN point_audit x ON x.scan_id = s.id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (scan_source.as_str(), ledger_source.as_str()),
        ("typed", "typed")
    );
    assert_invariants(&pool).await;
}

/// Plan 4.9: copies of the same retry racing each other must never produce
/// a "duplicate" for staff's own scan, and must count once.
#[sqlx::test(migrator = "MIGRATIONS")]
async fn concurrent_copies_of_one_scan_count_once(pool: PgPool) {
    let w = world(&pool, 5).await;
    let a = activity(&pool, w.contest, "ranked_scan", &[10]).await;
    running_since(&pool, a, 60.0).await;

    let mut set = tokio::task::JoinSet::new();
    for _ in 0..12 {
        let pool = pool.clone();
        let staff = w.staff;
        set.spawn(async move { scan(&pool, 1, staff, 77, 5.0).await.status });
    }
    let mut statuses = Vec::new();
    while let Some(s) = set.join_next().await {
        statuses.push(s.unwrap());
    }
    statuses.sort();

    assert_eq!(statuses.iter().filter(|s| *s == "ok").count(), 1);
    assert!(
        statuses
            .iter()
            .all(|s| s == "ok" || s == "already_processed"),
        "got {statuses:?}"
    );
    assert_eq!(total(&pool, 1).await, 10);
    assert_invariants(&pool).await;
}

/// The same change by hand sent many times at once, as a double tap and a
/// retry can, adds its points once and every copy gets the same answer.
#[sqlx::test(migrator = "MIGRATIONS")]
async fn concurrent_copies_of_one_change_by_hand_count_once(pool: PgPool) {
    let w = world(&pool, 1).await;

    let mut set = tokio::task::JoinSet::new();
    for _ in 0..12 {
        let pool = pool.clone();
        let admin = w.admin;
        set.spawn(async move {
            sqlx::query_as::<_, (i32, i32)>(
                "SELECT applied, new_total FROM adjust_points_once(
                     $1::uuid,
                     (SELECT id FROM participant WHERE participant_number = 1),
                     $2, 7, 'Ayudó a recoger')",
            )
            .bind(uuid(5))
            .bind(admin)
            .fetch_one(&pool)
            .await
            .unwrap()
        });
    }
    while let Some(answer) = set.join_next().await {
        assert_eq!(answer.unwrap(), (7, 7), "every copy sees the one result");
    }
    assert_eq!(total(&pool, 1).await, 7);
    assert_invariants(&pool).await;
}

// ------------------------------------------------------- when taps count

#[sqlx::test(migrator = "MIGRATIONS")]
async fn taps_outside_a_scan_activity_earn_nothing(pool: PgPool) {
    let w = world(&pool, 5).await;
    let scan_act = activity(&pool, w.contest, "ranked_scan", &[10]).await;
    let team_act = activity(&pool, w.contest, "manual", &[50]).await;

    assert_eq!(
        scan(&pool, 1, w.staff, 1, 0.0).await.status,
        "no_active_activity",
        "nothing running"
    );

    running_since(&pool, scan_act, 60.0).await;
    assert_eq!(
        scan(&pool, 1, w.staff, 2, 120.0).await.status,
        "no_active_activity",
        "before start"
    );
    ended_ago(&pool, scan_act, 30.0).await;
    assert_eq!(
        scan(&pool, 1, w.staff, 3, 10.0).await.status,
        "no_active_activity",
        "after end"
    );

    running_since(&pool, team_act, 5.0).await;
    assert_eq!(
        scan(&pool, 1, w.staff, 4, 1.0).await.status,
        "no_active_activity",
        "team activity"
    );

    let unknown = sqlx::query_scalar::<_, String>(
        "SELECT status FROM record_scan('ffffffffffffffffffffffffffffffff', $1, 'qr',
                                        $2::uuid, now())",
    )
    .bind(w.staff)
    .bind(uuid(9))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(unknown, "unknown_code");
    assert_invariants(&pool).await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_tap_time_in_the_future_is_bounded_not_rejected(pool: PgPool) {
    let w = world(&pool, 5).await;
    let a = activity(&pool, w.contest, "ranked_scan", &[10]).await;
    running_since(&pool, a, 60.0).await;

    let s = scan(&pool, 1, w.staff, 1, -3600.0).await; // an hour in the future
    assert_eq!(s.status, "ok", "the scan is kept");

    let bounded: bool = sqlx::query_scalar(
        "SELECT tapped_at <= received_at AND tapped_at_reported > received_at FROM scan",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        bounded,
        "stored tap time is clamped; the reported one is kept for audit"
    );
    assert_invariants(&pool).await;
}

// ------------------------------------------------------------ team results

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_team_result_credits_every_member_the_full_amount(pool: PgPool) {
    let w = world(&pool, 50).await;
    let a = activity(&pool, w.contest, "manual", &[50, 40]).await;
    running_since(&pool, a, 60.0).await;

    let t21_40 = team(&pool, w.stage, "B1").await;
    let t1_20 = team(&pool, w.stage, "B0").await;

    assert_eq!(
        award(&pool, a, t21_40, w.admin, Some(1), None).await,
        ("ok".into(), Some(50), Some(20))
    );
    assert_eq!(
        award(&pool, a, t1_20, w.admin, Some(2), None).await,
        ("ok".into(), Some(40), Some(20))
    );

    assert_eq!(total(&pool, 21).await, 50);
    assert_eq!(total(&pool, 40).await, 50);
    assert_eq!(total(&pool, 1).await, 40);
    assert_eq!(total(&pool, 41).await, 0, "41–50 has no result yet");

    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM point_audit WHERE team_award_id IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rows, 40, "one ledger row per member, never one per team");
    assert_invariants(&pool).await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn typed_points_and_ties_work(pool: PgPool) {
    let w = world(&pool, 60).await;
    let a = activity(&pool, w.contest, "manual", &[50, 40]).await;
    running_since(&pool, a, 60.0).await;

    let (b0, b1, b2) = (
        team(&pool, w.stage, "B0").await,
        team(&pool, w.stage, "B1").await,
        team(&pool, w.stage, "B2").await,
    );
    // Two teams tie for 1st, a third gets a typed value.
    assert_eq!(
        award(&pool, a, b0, w.admin, Some(1), None).await.1,
        Some(50)
    );
    assert_eq!(
        award(&pool, a, b1, w.admin, Some(1), None).await.1,
        Some(50)
    );
    assert_eq!(
        award(&pool, a, b2, w.admin, None, Some(33)).await.1,
        Some(33)
    );
    assert_eq!(total(&pool, 45).await, 33);
    assert_invariants(&pool).await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_team_is_awarded_only_once_per_activity(pool: PgPool) {
    let w = world(&pool, 40).await;
    let a = activity(&pool, w.contest, "manual", &[50, 40]).await;
    running_since(&pool, a, 60.0).await;
    let t = team(&pool, w.stage, "B0").await;
    sqlx::query("INSERT INTO staff_team (user_id, team_id) VALUES ($1, $2)")
        .bind(w.staff)
        .bind(t)
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(award(&pool, a, t, w.staff, Some(1), None).await.0, "ok");
    assert_eq!(
        award(&pool, a, t, w.staff, Some(2), None).await.0,
        "already_awarded"
    );
    assert_eq!(
        award(&pool, a, t, w.admin, Some(2), None).await.0,
        "already_awarded"
    );
    assert_eq!(total(&pool, 1).await, 50);
    assert_invariants(&pool).await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn staff_can_only_award_their_assigned_teams(pool: PgPool) {
    let w = world(&pool, 40).await;
    let a = activity(&pool, w.contest, "manual", &[50]).await;
    running_since(&pool, a, 60.0).await;
    let mine = team(&pool, w.stage, "B0").await;
    let theirs = team(&pool, w.stage, "B1").await;
    sqlx::query("INSERT INTO staff_team (user_id, team_id) VALUES ($1, $2)")
        .bind(w.staff)
        .bind(mine)
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(
        award(&pool, a, theirs, w.staff, Some(1), None).await.0,
        "not_assigned"
    );
    assert_eq!(award(&pool, a, mine, w.staff, Some(1), None).await.0, "ok");
    assert_eq!(
        award(&pool, a, theirs, w.admin, Some(1), None).await.0,
        "ok",
        "admins award any team"
    );
    assert_invariants(&pool).await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn after_the_end_only_the_admin_can_award(pool: PgPool) {
    let w = world(&pool, 40).await;
    let a = activity(&pool, w.contest, "manual", &[50]).await;
    let t = team(&pool, w.stage, "B0").await;
    sqlx::query("INSERT INTO staff_team (user_id, team_id) VALUES ($1, $2)")
        .bind(w.staff)
        .bind(t)
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(
        award(&pool, a, t, w.admin, Some(1), None).await.0,
        "not_running",
        "pending"
    );

    running_since(&pool, a, 60.0).await;
    ended_ago(&pool, a, 10.0).await;
    assert_eq!(
        award(&pool, a, t, w.staff, Some(1), None).await.0,
        "not_running"
    );
    assert_eq!(award(&pool, a, t, w.admin, Some(1), None).await.0, "ok");
    assert_invariants(&pool).await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_team_from_another_stage_or_a_scan_activity_is_refused(pool: PgPool) {
    let w = world(&pool, 40).await;
    let team_act = activity(&pool, w.contest, "manual", &[50]).await;
    let scan_act = activity(&pool, w.contest, "ranked_scan", &[10]).await;
    running_since(&pool, team_act, 60.0).await;

    let other_stage: i32 = sqlx::query_scalar(
        "INSERT INTO stage (name, grouping_mode) VALUES ('Etapa 3', 'even_odd') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let even = team(&pool, other_stage, "EVEN").await;
    let b0 = team(&pool, w.stage, "B0").await;

    assert_eq!(
        award(&pool, team_act, even, w.admin, Some(1), None).await.0,
        "wrong_stage"
    );
    assert_eq!(
        award(&pool, scan_act, b0, w.admin, Some(1), None).await.0,
        "not_team_activity"
    );
    assert_invariants(&pool).await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_retried_team_award_is_answered_not_repeated(pool: PgPool) {
    let w = world(&pool, 20).await;
    let a = activity(&pool, w.contest, "manual", &[50]).await;
    running_since(&pool, a, 60.0).await;
    let t = team(&pool, w.stage, "B0").await;

    let q = "SELECT status FROM award_team_points($1, $2, $3, 1, NULL, NULL, $4::uuid)";
    for expected in ["ok", "already_processed"] {
        let status: String = sqlx::query_scalar(q)
            .bind(a)
            .bind(t)
            .bind(w.admin)
            .bind(uuid(5))
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(status, expected);
    }
    assert_eq!(total(&pool, 1).await, 50);
    assert_invariants(&pool).await;
}

// --------------------------------------------------- manual corrections

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_removal_larger_than_the_total_stops_at_zero(pool: PgPool) {
    let w = world(&pool, 3).await;
    let pid: i32 = sqlx::query_scalar("SELECT id FROM participant WHERE participant_number = 1")
        .fetch_one(&pool)
        .await
        .unwrap();

    let add: (i32, i32, i32) = sqlx::query_as("SELECT * FROM adjust_points($1, $2, 5, 'premio')")
        .bind(pid)
        .bind(w.admin)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(add, (5, 5, 5));

    let remove: (i32, i32, i32) =
        sqlx::query_as("SELECT * FROM adjust_points($1, $2, -20, 'sanción')")
            .bind(pid)
            .bind(w.admin)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(remove, (20, 5, 0), "asked 20, removed 5, left at 0");

    let recorded: (i32, Option<i32>) =
        sqlx::query_as("SELECT points, requested_points FROM point_audit WHERE type = 'remove'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(recorded, (5, Some(20)));

    for bad in [
        "SELECT * FROM adjust_points($1, $2, 0, 'x')",
        "SELECT * FROM adjust_points($1, $2, 5, '  ')",
    ] {
        assert!(
            sqlx::query(bad)
                .bind(pid)
                .bind(w.admin)
                .execute(&pool)
                .await
                .is_err()
        );
    }
    assert_invariants(&pool).await;
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn a_total_can_never_be_negative(pool: PgPool) {
    world(&pool, 1).await;
    let err = sqlx::query("UPDATE participant_score SET total = -1, total_subtracted = 1")
        .execute(&pool)
        .await;
    assert!(err.is_err(), "the database itself refuses a negative total");
}

#[sqlx::test(migrator = "MIGRATIONS")]
async fn cancelling_a_scan_affects_only_that_person(pool: PgPool) {
    let w = world(&pool, 5).await;
    let a = activity(&pool, w.contest, "ranked_scan", &[10, 9, 8]).await;
    running_since(&pool, a, 60.0).await;
    scan(&pool, 1, w.staff, 1, 30.0).await;
    scan(&pool, 2, w.staff, 2, 20.0).await;
    scan(&pool, 3, w.staff, 3, 10.0).await;

    let ana_scan: i64 = sqlx::query_scalar(
        "SELECT s.id FROM scan s JOIN participant p ON p.id = s.participant_id
          WHERE p.participant_number = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let (status, removed, left): (String, i32, i32) =
        sqlx::query_as("SELECT * FROM cancel_scan($1, $2, 'camiseta equivocada')")
            .bind(ana_scan)
            .bind(w.admin)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((status.as_str(), removed, left), ("ok", 10, 0));
    assert_eq!(
        total(&pool, 2).await,
        9,
        "Luis keeps 2nd place and its points"
    );
    assert_eq!(total(&pool, 3).await, 8);

    assert_eq!(
        scan(&pool, 1, w.staff, 4, 5.0).await.status,
        "duplicate",
        "still one scan per activity"
    );

    let again: String = sqlx::query_scalar("SELECT status FROM cancel_scan($1, $2, 'otra vez')")
        .bind(ana_scan)
        .bind(w.admin)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(again, "already_cancelled");
    assert_invariants(&pool).await;
}

// ------------------------------------------------------ live control

#[sqlx::test(migrator = "MIGRATIONS")]
async fn only_one_activity_runs_at_a_time(pool: PgPool) {
    let w = world(&pool, 1).await;
    let first = activity(&pool, w.contest, "manual", &[]).await;
    let second = activity(&pool, w.contest, "ranked_scan", &[]).await;

    let start = |id: i32| {
        let pool = pool.clone();
        let admin = w.admin;
        async move {
            sqlx::query_scalar::<_, String>("SELECT status FROM start_activity($1, $2)")
                .bind(id)
                .bind(admin)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let end = |id: i32| {
        let pool = pool.clone();
        let admin = w.admin;
        async move {
            sqlx::query_scalar::<_, String>("SELECT status FROM end_activity($1, $2)")
                .bind(id)
                .bind(admin)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };

    assert_eq!(start(first).await, "ok");
    assert_eq!(start(first).await, "already_running");
    assert_eq!(start(second).await, "other_running");
    assert_eq!(end(first).await, "ok");
    assert_eq!(end(first).await, "not_running");
    assert_eq!(start(first).await, "already_ended");
    assert_eq!(start(second).await, "ok");

    // Even bypassing the functions, the database refuses two running.
    let forced = sqlx::query(
        "UPDATE activity SET state = 'running', start_at = now() + interval '1 day', end_at = NULL
          WHERE id = $1",
    )
    .bind(first)
    .execute(&pool)
    .await;
    assert!(forced.is_err());

    let logged: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM audit_log WHERE entity = 'activity'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(logged, 3, "two starts and one end, each with who and when");
    assert_invariants(&pool).await;
}

// --------------------------------------------------------------- privacy

#[sqlx::test(migrator = "MIGRATIONS")]
async fn the_leaderboard_shows_only_first_name_and_initial(pool: PgPool) {
    world(&pool, 0).await;
    sqlx::query(
        "INSERT INTO participant (participant_number, code, first_name, last_name)
         VALUES (27, $1, 'Ana', 'Gómez')",
    )
    .bind(code(27))
    .execute(&pool)
    .await
    .unwrap();

    let (number, name): (i32, String) =
        sqlx::query_as("SELECT participant_number, display_name FROM v_leaderboard")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((number, name.as_str()), (27, "Ana G."));
}

// ------------------------------------------------------------------- load

/// Ten phones scanning the same 30 people at once, with repeat reads across
/// phones and retries of the same scan. Nothing may be lost or counted twice.
#[sqlx::test(migrator = "MIGRATIONS")]
async fn ten_phones_at_once_keep_every_rule(pool: PgPool) {
    let w = world(&pool, 30).await;
    let a = activity(
        &pool,
        w.contest,
        "ranked_scan",
        &[10, 9, 8, 7, 6, 5, 4, 3, 2, 1],
    )
    .await;
    running_since(&pool, a, 600.0).await;

    let mut set = tokio::task::JoinSet::new();
    for phone in 0..10_u64 {
        let pool = pool.clone();
        let staff = w.staff;
        set.spawn(async move {
            for k in 0..30_u64 {
                // Each phone scans everyone, in a different order and with
                // different tap times, and retries every third scan.
                let number = i32::try_from((k * 7 + phone * 3) % 30 + 1).unwrap();
                let id = phone * 1_000 + k;
                let secs_ago = 500.0 - (k as f64) * 10.0 - (phone as f64) * 0.37;
                let first = scan(&pool, number, staff, id, secs_ago).await;
                if k % 3 == 0 {
                    // A stored scan is answered from the record; a duplicate
                    // was never stored, so its retry is a duplicate again.
                    let retry = scan(&pool, number, staff, id, secs_ago).await;
                    let expected = if first.status == "ok" {
                        "already_processed"
                    } else {
                        "duplicate"
                    };
                    assert_eq!(retry.status, expected, "first answer was {}", first.status);
                }
            }
        });
    }
    while let Some(r) = set.join_next().await {
        r.unwrap();
    }

    let scans: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM scan WHERE activity_id = $1")
        .bind(a)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(scans, 30, "exactly one scan per person");

    let awarded: i64 = sqlx::query_scalar("SELECT SUM(total)::BIGINT FROM participant_score")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        awarded,
        55 + 20,
        "ladder 10..1 for the first ten, 1 each for the other 20"
    );
    assert_invariants(&pool).await;
}

// -------------------------------------------------------------- wiping

#[sqlx::test(migrator = "MIGRATIONS")]
async fn wiping_an_activity_replays_what_remains_as_if_it_never_ran(pool: PgPool) {
    let w = world(&pool, 50).await;
    let pid: i32 = sqlx::query_scalar("SELECT id FROM participant WHERE participant_number = 1")
        .fetch_one(&pool)
        .await
        .unwrap();

    // A team race: 1–20 win 50 each.
    let race = activity(&pool, w.contest, "manual", &[50]).await;
    running_since(&pool, race, 900.0).await;
    let t1_20 = team(&pool, w.stage, "B0").await;
    award(&pool, race, t1_20, w.admin, Some(1), None).await;
    ended_ago(&pool, race, 800.0).await;

    // Then a scan race: 1 is first (10), 21 second (9). A penalty of 30
    // taken during it leans on the team points: 60 - 30 = 30.
    let scans = activity(&pool, w.contest, "ranked_scan", &[10, 9]).await;
    running_since(&pool, scans, 60.0).await;
    scan(&pool, 1, w.staff, 1, 50.0).await;
    scan(&pool, 21, w.staff, 2, 40.0).await;
    sqlx::query("SELECT * FROM adjust_points($1, $2, -30, 'sanción')")
        .bind(pid)
        .bind(w.admin)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(total(&pool, 1).await, 30);

    // The team race was a mistake. Without its 50, the penalty can only
    // take the 10 that remain, as if the race never happened.
    let wiped: (i32, i32) =
        sqlx::query_as("SELECT * FROM wipe_activity($1, $2, 'delete_activity')")
            .bind(race)
            .bind(w.admin)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(wiped, (20, 1000), "20 people lost 50 each");
    assert_eq!(total(&pool, 1).await, 0);
    assert_eq!(total(&pool, 2).await, 0);
    assert_eq!(total(&pool, 21).await, 9, "the scan race is untouched");
    let penalty: (i32, Option<i32>) =
        sqlx::query_as("SELECT points, requested_points FROM point_audit WHERE type = 'remove'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(penalty, (10, Some(30)), "asked 30, could take 10");
    assert_invariants(&pool).await;

    // Resetting the scan race takes its points back too, including the
    // penalty given while it ran, and leaves it ready to start again.
    sqlx::query("SELECT * FROM reset_activity($1, $2)")
        .bind(scans)
        .bind(w.admin)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(total(&pool, 1).await, 0);
    assert_eq!(total(&pool, 21).await, 0);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM point_audit")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
    let state: String = sqlx::query_scalar("SELECT state::TEXT FROM activity WHERE id = $1")
        .bind(scans)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(state, "pending");
    let logged: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_log WHERE action IN ('delete_activity', 'reset_activity')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(logged, 2, "what was taken back is kept in the log");
    assert_invariants(&pool).await;
}
