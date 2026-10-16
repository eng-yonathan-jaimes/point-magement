//! Exports and reports [Phase 3]: the event in numbers for the panel, and
//! the whole event as one Excel workbook for the organisers to keep.
//!
//! Times are written in the event's clock, America/Bogotá, like everywhere
//! in the panel. Inactive participants are left out of the rankings, as on
//! the public leaderboard, but their points stay in the ledger sheet.

use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use pm_core::wire::{ChurchStanding, ContestKind, EntrySource, EventSummary, RunState};
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook, XlsxError};
use sqlx::{PgPool, Row};

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::msgpack::Msgpack;

const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

/// Every church with its active participants added up, best first.
const CHURCHES: &str = "
    SELECT COALESCE(c.name, 'Sin iglesia') AS name,
           COUNT(*)::INT AS participants,
           COALESCE(SUM(ps.total), 0)::INT AS total,
           (array_agg(participant_label(p.participant_number, p.first_name, p.last_name)
                      ORDER BY ps.total DESC, p.participant_number))[1] AS best,
           COALESCE(MAX(ps.total), 0)::INT AS best_total
      FROM participant p
      JOIN participant_score ps ON ps.participant_id = p.id
      LEFT JOIN church c        ON c.id = p.church_id
     WHERE p.is_active
     GROUP BY c.id, c.name
     ORDER BY total DESC, name";

/// Sums up the event.
/// GET /v1/reports/summary -> EventSummary { participants: 160, churches: [..], .. }
pub async fn summary(
    State(state): State<AppState>,
    user: AuthUser,
) -> ApiResult<Msgpack<EventSummary>> {
    user.require_admin()?;
    let totals = sqlx::query(
        "SELECT (SELECT COUNT(*) FROM participant WHERE is_active)::INT AS participants,
                (SELECT COALESCE(SUM(ps.total), 0) FROM participant_score ps
                   JOIN participant p ON p.id = ps.participant_id WHERE p.is_active)::INT AS points,
                (SELECT COUNT(*) FROM activity WHERE state = 'ended')::INT AS done,
                (SELECT COUNT(*) FROM activity)::INT AS activities,
                (SELECT COUNT(*) FROM scan WHERE cancelled_at IS NULL)::INT AS scans,
                (SELECT COUNT(*) FROM team_award)::INT AS team_results",
    )
    .fetch_one(&state.db)
    .await?;
    let churches = sqlx::query(CHURCHES)
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .map(|r| ChurchStanding {
            name: r.get("name"),
            participants: r.get("participants"),
            total: r.get("total"),
            best: r.get("best"),
            best_total: r.get("best_total"),
        })
        .collect();

    Ok(Msgpack(EventSummary {
        participants: totals.get("participants"),
        points: totals.get("points"),
        activities_done: totals.get("done"),
        activities_total: totals.get("activities"),
        scans: totals.get("scans"),
        team_results: totals.get("team_results"),
        churches,
    }))
}

/// One spreadsheet cell.
enum Cell {
    Text(String),
    Int(i32),
    /// One decimal, such as an average.
    Decimal(f64),
    /// Seconds since 1970 on the event's wall clock.
    Time(i64),
    Empty,
}

impl From<Option<String>> for Cell {
    /// Reads a text column that may be empty.
    /// Some("Central") -> Text, None -> Empty
    fn from(v: Option<String>) -> Self {
        v.map_or(Self::Empty, Self::Text)
    }
}

impl From<Option<i32>> for Cell {
    /// Reads a number column that may be empty.
    /// Some(12) -> Int(12), None -> Empty
    fn from(v: Option<i32>) -> Self {
        v.map_or(Self::Empty, Self::Int)
    }
}

impl From<Option<i64>> for Cell {
    /// Reads a time column that may be empty.
    /// Some(1795000000) -> Time, None -> Empty
    fn from(v: Option<i64>) -> Self {
        v.map_or(Self::Empty, Self::Time)
    }
}

/// One sheet: its name, its columns with their widths, and its rows.
struct Sheet {
    name: &'static str,
    columns: &'static [(&'static str, f64)],
    rows: Vec<Vec<Cell>>,
}

/// Downloads the whole event as one Excel workbook.
/// GET /v1/reports/event.xlsx -> Clasificación, Iglesias, Actividades, Resultados, Movimientos
pub async fn workbook(State(state): State<AppState>, user: AuthUser) -> ApiResult<Response> {
    user.require_admin()?;
    let db = &state.db;
    let sheets = [
        standings(db).await?,
        churches(db).await?,
        activities(db).await?,
        results(db).await?,
        ledger(db).await?,
    ];

    let bytes = write_workbook(&sheets).map_err(|e| ApiError::Internal(e.into()))?;
    Ok((
        [
            (header::CONTENT_TYPE, XLSX),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"evento.xlsx\"",
            ),
        ],
        bytes,
    )
        .into_response())
}

/// The standings: everyone active, best first.
/// db -> Sheet "Clasificación" [[1, 27, "Ana", "Gómez", "Central", 12, 140, 145, 5], ..]
async fn standings(db: &PgPool) -> ApiResult<Sheet> {
    let rows = sqlx::query(
        "SELECT RANK() OVER (ORDER BY ps.total DESC)::INT AS rank, p.participant_number,
                p.first_name::TEXT AS first_name, p.last_name::TEXT AS last_name,
                c.name::TEXT AS church, p.age, ps.total, ps.total_added, ps.total_subtracted
           FROM participant p
           JOIN participant_score ps ON ps.participant_id = p.id
           LEFT JOIN church c        ON c.id = p.church_id
          WHERE p.is_active
          ORDER BY ps.total DESC, p.participant_number",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| {
        vec![
            Cell::Int(r.get("rank")),
            Cell::Int(r.get("participant_number")),
            Cell::Text(r.get("first_name")),
            Cell::Text(r.get("last_name")),
            r.get::<Option<String>, _>("church").into(),
            r.get::<Option<i32>, _>("age").into(),
            Cell::Int(r.get("total")),
            Cell::Int(r.get("total_added")),
            Cell::Int(r.get("total_subtracted")),
        ]
    })
    .collect();
    Ok(Sheet {
        name: "Clasificación",
        columns: &[
            ("Puesto", 9.0),
            ("Número", 9.0),
            ("Nombre", 18.0),
            ("Apellido", 18.0),
            ("Iglesia", 22.0),
            ("Edad", 7.0),
            ("Total", 9.0),
            ("Ganados", 10.0),
            ("Perdidos", 10.0),
        ],
        rows,
    })
}

/// The churches ranked, with the average that compares churches of
/// different sizes.
/// db -> Sheet "Iglesias" [[1, "Central", 40, 2100, 52.5, "#12 Ana Gómez", 140], ..]
async fn churches(db: &PgPool) -> ApiResult<Sheet> {
    let rows = sqlx::query(CHURCHES)
        .fetch_all(db)
        .await?
        .into_iter()
        .zip(1..)
        .map(|(r, place)| {
            let people: i32 = r.get("participants");
            let total: i32 = r.get("total");
            vec![
                Cell::Int(place),
                Cell::Text(r.get("name")),
                Cell::Int(people),
                Cell::Int(total),
                Cell::Decimal(f64::from(total) / f64::from(people.max(1))),
                r.get::<Option<String>, _>("best").into(),
                Cell::Int(r.get("best_total")),
            ]
        })
        .collect();
    Ok(Sheet {
        name: "Iglesias",
        columns: &[
            ("Puesto", 9.0),
            ("Iglesia", 26.0),
            ("Participantes", 13.0),
            ("Puntos", 10.0),
            ("Promedio por participante", 14.0),
            ("Mejor participante", 30.0),
            ("Sus puntos", 11.0),
        ],
        rows,
    })
}

/// Every activity in programme order, with what it gave.
/// db -> Sheet "Actividades" [["Mañana", "Carrera", "Escaneo por orden de llegada", ..], ..]
async fn activities(db: &PgPool) -> ApiResult<Sheet> {
    let rows = sqlx::query(
        "SELECT s.name::TEXT AS stage, a.name::TEXT AS activity, a.scoring_mode::TEXT AS mode,
                a.state::TEXT AS state,
                event_local_epoch(a.start_at) AS started,
                event_local_epoch(a.end_at) AS ended,
                (SELECT COUNT(DISTINCT x.participant_id) FROM point_audit x
                  WHERE x.activity_id = a.id)::INT AS people,
                (SELECT COALESCE(SUM(signed_points(x.type, x.points)), 0)
                   FROM point_audit x WHERE x.activity_id = a.id)::INT AS points
           FROM activity a
           JOIN contest c ON c.id = a.contest_id
           JOIN stage s   ON s.id = c.stage_id
          ORDER BY s.sort_order, s.id, c.sort_order, c.id",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| {
        Ok(vec![
            Cell::Text(r.get("stage")),
            Cell::Text(r.get("activity")),
            Cell::Text(kind_label(ContestKind::from_sql(r.get("mode"))?).to_owned()),
            Cell::Text(state_label(RunState::from_sql(r.get("state"))?).to_owned()),
            r.get::<Option<i64>, _>("started").into(),
            r.get::<Option<i64>, _>("ended").into(),
            Cell::Int(r.get("people")),
            Cell::Int(r.get("points")),
        ])
    })
    .collect::<ApiResult<_>>()?;
    Ok(Sheet {
        name: "Actividades",
        columns: &[
            ("Etapa", 18.0),
            ("Actividad", 26.0),
            ("Tipo", 28.0),
            ("Estado", 12.0),
            ("Inicio", 17.0),
            ("Fin", 17.0),
            ("Participantes con puntos", 14.0),
            ("Puntos entregados", 12.0),
        ],
        rows,
    })
}

/// Net points per person per activity: a cancelled scan or a correction
/// nets out, and a person left with nothing is not listed.
/// db -> Sheet "Resultados" [["Mañana", "Carrera", 27, "Ana Gómez", "1–20", 1, 50], ..]
async fn results(db: &PgPool) -> ApiResult<Sheet> {
    let rows = sqlx::query(
        "SELECT s.name::TEXT AS stage, a.name::TEXT AS activity, p.participant_number,
                full_name(p.first_name, p.last_name) AS name,
                MAX(t.name)::TEXT AS team,
                MAX(COALESCE(sc.position, ta.position)) AS position,
                SUM(signed_points(x.type, x.points))::INT AS points
           FROM point_audit x
           JOIN activity a         ON a.id = x.activity_id
           JOIN contest c          ON c.id = a.contest_id
           JOIN stage s            ON s.id = c.stage_id
           JOIN participant p      ON p.id = x.participant_id
           LEFT JOIN team t        ON t.id = x.team_id
           LEFT JOIN scan sc       ON sc.activity_id = a.id AND sc.participant_id = p.id
                                  AND sc.cancelled_at IS NULL
           LEFT JOIN team_award ta ON ta.activity_id = a.id AND ta.team_id = x.team_id
          GROUP BY s.sort_order, s.id, s.name, c.sort_order, c.id, a.id, a.name,
                   p.id, p.participant_number, p.first_name, p.last_name
         HAVING SUM(signed_points(x.type, x.points)) <> 0
          ORDER BY s.sort_order, s.id, c.sort_order, c.id, points DESC, p.participant_number",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| {
        vec![
            Cell::Text(r.get("stage")),
            Cell::Text(r.get("activity")),
            Cell::Int(r.get("participant_number")),
            Cell::Text(r.get("name")),
            r.get::<Option<String>, _>("team").into(),
            r.get::<Option<i32>, _>("position").into(),
            Cell::Int(r.get("points")),
        ]
    })
    .collect();
    Ok(Sheet {
        name: "Resultados",
        columns: &[
            ("Etapa", 18.0),
            ("Actividad", 26.0),
            ("Número", 9.0),
            ("Participante", 28.0),
            ("Equipo", 14.0),
            ("Puesto", 9.0),
            ("Puntos", 9.0),
        ],
        rows,
    })
}

/// Every change of points, oldest first, with who and why.
/// db -> Sheet "Movimientos" [[2026-11-27 10:02, 27, "Ana Gómez", "Carrera", 50, ..], ..]
async fn ledger(db: &PgPool) -> ApiResult<Sheet> {
    let rows = sqlx::query(
        "SELECT event_local_epoch(x.occurred_at) AS at,
                p.participant_number, full_name(p.first_name, p.last_name) AS name,
                a.name::TEXT AS activity,
                signed_points(x.type, x.points) AS delta,
                x.total_after, x.source::TEXT AS source,
                full_name(u.first_name, u.last_name) AS by, x.reason
           FROM point_audit x
           JOIN participant p   ON p.id = x.participant_id
           JOIN app_user u      ON u.id = x.user_id
           LEFT JOIN activity a ON a.id = x.activity_id
          ORDER BY x.id",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| {
        Ok(vec![
            Cell::Time(r.get("at")),
            Cell::Int(r.get("participant_number")),
            Cell::Text(r.get("name")),
            r.get::<Option<String>, _>("activity").into(),
            Cell::Int(r.get("delta")),
            Cell::Int(r.get("total_after")),
            Cell::Text(source_label(EntrySource::from_sql(r.get("source"))?).to_owned()),
            Cell::Text(r.get("by")),
            r.get::<Option<String>, _>("reason").into(),
        ])
    })
    .collect::<ApiResult<_>>()?;
    Ok(Sheet {
        name: "Movimientos",
        columns: &[
            ("Fecha", 17.0),
            ("Número", 9.0),
            ("Participante", 28.0),
            ("Actividad", 26.0),
            ("Puntos", 9.0),
            ("Total después", 12.0),
            ("Origen", 16.0),
            ("Quién", 22.0),
            ("Motivo", 40.0),
        ],
        rows,
    })
}
/// Writes the sheets as one workbook, each with a bold header row that
/// stays in view and a filter on every column.
/// five sheets of rows -> the bytes of one .xlsx file
fn write_workbook(sheets: &[Sheet]) -> Result<Vec<u8>, XlsxError> {
    let header = Format::new().set_bold().set_background_color("#F5C542");
    let time = Format::new().set_num_format("yyyy-mm-dd hh:mm");
    let decimal = Format::new().set_num_format("0.0");
    let mut workbook = Workbook::new();

    for sheet in sheets {
        let ws = workbook.add_worksheet();
        ws.set_name(sheet.name)?;
        for (col, (title, width)) in (0u16..).zip(sheet.columns) {
            ws.write_string_with_format(0, col, *title, &header)?;
            ws.set_column_width(col, *width)?;
        }
        for (row, cells) in (1u32..).zip(&sheet.rows) {
            for (col, cell) in (0u16..).zip(cells) {
                match cell {
                    Cell::Text(s) => {
                        ws.write_string(row, col, s)?;
                    }
                    Cell::Int(n) => {
                        ws.write_number(row, col, f64::from(*n))?;
                    }
                    Cell::Decimal(n) => {
                        ws.write_number_with_format(row, col, *n, &decimal)?;
                    }
                    Cell::Time(t) => {
                        ws.write_datetime_with_format(
                            row,
                            col,
                            ExcelDateTime::from_timestamp(*t)?,
                            &time,
                        )?;
                    }
                    Cell::Empty => {}
                }
            }
        }
        ws.set_freeze_panes(1, 0)?;
        let last_row = u32::try_from(sheet.rows.len()).unwrap_or(u32::MAX);
        let last_col = u16::try_from(sheet.columns.len().saturating_sub(1)).unwrap_or(0);
        ws.autofilter(0, 0, last_row, last_col)?;
    }
    workbook.save_to_buffer()
}

/// Names a scoring mode, in the panel's words.
/// ContestKind::RankedScan -> "Escaneo por orden de llegada"
fn kind_label(kind: ContestKind) -> &'static str {
    match kind {
        ContestKind::RankedScan => "Escaneo por orden de llegada",
        ContestKind::FixedScan => "Escaneo con puntos fijos",
        ContestKind::Team => "Resultado por equipos",
    }
}

/// Names an activity state.
/// RunState::Ended -> "Terminada"
fn state_label(state: RunState) -> &'static str {
    match state {
        RunState::Pending => "Pendiente",
        RunState::Running => "En curso",
        RunState::Ended => "Terminada",
    }
}

/// Names where a ledger row came from, in the panel's words.
/// EntrySource::Typed -> "Número escrito"
fn source_label(source: EntrySource) -> &'static str {
    match source {
        EntrySource::Nfc => "Chip",
        EntrySource::Qr => "Código QR",
        EntrySource::Typed => "Número escrito",
        EntrySource::Manual => "A mano",
        EntrySource::System => "Reclasificación automática",
    }
}
