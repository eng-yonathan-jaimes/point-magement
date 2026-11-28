//! What happened, for the admin [plan 4.17]: the general audit log put in
//! words, and every change of points across all participants. Both page
//! backwards from the newest with `before`.

use axum::extract::{Query, State};
use pm_core::wire::{AuditEntry, PointFeedEntry};
use serde::Deserialize;
use sqlx::Row;
use sqlx::postgres::PgRow;

use super::points::{ledger_entry, ledger_query};
use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::msgpack::Msgpack;

/// Entries per page.
const PAGE: i64 = 100;

#[derive(Debug, Deserialize)]
pub struct PageQuery {
    /// Only entries older than this id: the next page.
    before: Option<i64>,
    /// Points feed only: just changes by hand and automatic corrections.
    manual: Option<bool>,
}

/// Lists the audit log, newest first, each entry in words.
/// GET /v1/audit -> [AuditEntry { what: "Inició «Carrera»", .. }, ..]
pub async fn log(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<PageQuery>,
) -> ApiResult<Msgpack<Vec<AuditEntry>>> {
    user.require_admin()?;
    // Names are looked up now, so an entry reads well even after its
    // subject was renamed; something since deleted reads as such.
    let rows = sqlx::query(
        "SELECT l.id, epoch_ms(l.created_at) AS at_ms, l.action, l.entity, l.entity_id,
                full_name(u.first_name, u.last_name) AS by,
                participant_label(p.participant_number, p.first_name, p.last_name) AS participant,
                participant_label(sp.participant_number, sp.first_name, sp.last_name)
                    AS scan_participant,
                a.name::TEXT AS activity,
                tu.username AS target_user,
                l.detail->>'name' AS name,
                l.detail->>'file' AS file,
                l.detail->>'device' AS device,
                l.detail->>'reason' AS reason,
                l.detail->>'sheet' AS sheet,
                l.detail->>'moved' AS moved,
                (l.detail->>'rows')::INT AS rows,
                (l.detail->>'points')::INT AS points,
                (l.detail->>'participants')::INT AS people,
                (l.detail->>'removed')::INT AS removed
           FROM audit_log l
           LEFT JOIN app_user u     ON u.id = l.user_id
           LEFT JOIN participant p  ON p.id = (CASE WHEN l.entity = 'participant' THEN l.entity_id END)::INT
           LEFT JOIN activity a     ON a.id = (CASE WHEN l.entity = 'activity' THEN l.entity_id END)::INT
           LEFT JOIN app_user tu    ON tu.id = (CASE WHEN l.entity = 'user' THEN l.entity_id END)::INT
           LEFT JOIN scan s         ON s.id = (CASE WHEN l.entity = 'scan' THEN l.entity_id END)::BIGINT
           LEFT JOIN participant sp ON sp.id = s.participant_id
          WHERE $1::BIGINT IS NULL OR l.id < $1
          ORDER BY l.id DESC
          LIMIT $2",
    )
    .bind(q.before)
    .bind(PAGE)
    .fetch_all(&state.db)
    .await?;

    Ok(Msgpack(
        rows.iter()
            .map(|r| AuditEntry {
                id: r.get("id"),
                at_ms: r.get("at_ms"),
                by: r.get("by"),
                what: describe(r),
            })
            .collect(),
    ))
}

/// Lists changes of points across everyone, newest first.
/// GET /v1/audit/points?manual=true -> [PointFeedEntry { participant: "#12 Ana Gómez", .. }]
pub async fn points(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<PageQuery>,
) -> ApiResult<Msgpack<Vec<PointFeedEntry>>> {
    user.require_admin()?;
    let rows = sqlx::query(ledger_query!(
        "
          WHERE ($1::BIGINT IS NULL OR x.id < $1)
            AND (NOT $2 OR x.source IN ('manual', 'system'))
          ORDER BY x.id DESC
          LIMIT $3"
    ))
    .bind(q.before)
    .bind(q.manual.unwrap_or(false))
    .bind(PAGE)
    .fetch_all(&state.db)
    .await?;

    rows.iter()
        .map(|r| {
            Ok(PointFeedEntry {
                participant_id: r.get("participant_id"),
                participant: r.get("participant"),
                entry: ledger_entry(r)?,
            })
        })
        .collect::<ApiResult<Vec<_>>>()
        .map(Msgpack)
}

/// Puts one audit row in words.
/// row { action: "start_activity", activity: "Carrera" } -> "Inició «Carrera»"
fn describe(r: &PgRow) -> String {
    let text = |key: &str| r.get::<Option<String>, _>(key);
    let number = |key: &str| r.get::<Option<i32>, _>(key).unwrap_or(0);
    let gone = || "(ya no existe)".to_owned();
    let quoted = |key: &str| text(key).map_or_else(gone, |s| format!("«{s}»"));
    let entity: String = r.get("entity");
    let action: String = r.get("action");

    match action.as_str() {
        "create_participant" => format!(
            "Registró al participante {}",
            text("participant").unwrap_or_else(gone)
        ),
        "update_participant" => format!(
            "Editó al participante {}",
            text("participant").unwrap_or_else(gone)
        ),
        "import_participants" => format!(
            "Importó {} participantes desde «{}»",
            number("rows"),
            text("file").unwrap_or_default()
        ),
        "import_registrations" => format!(
            "Cargó las inscripciones ({} formularios) desde «{}»",
            number("rows"),
            text("file").unwrap_or_default()
        ),
        "save_registration_row" | "delete_registration_row" => {
            let list = match text("sheet").as_deref() {
                Some("form") => "un formulario de inscripción",
                Some("permit") => "un permiso de acudiente",
                Some("withdrawn") => "un nombre de la lista de retirados",
                Some("staff") => "un nombre de la lista de staff",
                Some("sizes") => "una respuesta de tallas",
                _ => "una fila de inscripciones",
            };
            let verb = if action == "save_registration_row" {
                "Guardó"
            } else {
                "Eliminó"
            };
            match text("name").filter(|n| !n.is_empty()) {
                Some(name) => format!("{verb} {list}: {name}"),
                None => format!("{verb} {list}"),
            }
        }
        "create_user" => format!(
            "Creó el usuario {}",
            text("target_user").unwrap_or_else(gone)
        ),
        "update_user" => format!(
            "Editó el usuario {}",
            text("target_user").unwrap_or_else(gone)
        ),
        "revoke_session" => format!(
            "Cerró la sesión de {} en {}",
            text("target_user").unwrap_or_else(gone),
            text("device")
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| "un dispositivo".to_owned())
        ),
        "start_activity" => format!("Inició {}", quoted("activity")),
        "end_activity" => format!("Terminó {}", quoted("activity")),
        "reset_activity" => format!(
            "Reinició {}: se quitaron {} puntos a {} participantes",
            quoted("activity"),
            number("points"),
            number("people")
        ),
        "delete_activity" => format!(
            "Eliminó una actividad que ya se había jugado: se quitaron {} puntos a {} participantes",
            number("points"),
            number("people")
        ),
        "delete" => match entity.as_str() {
            "stage" => format!("Eliminó la etapa {}", quoted("name")),
            "contest" => format!("Eliminó el concurso {}", quoted("name")),
            "participant" => match text("moved") {
                Some(moved) => format!(
                    "Eliminó al participante {}; {moved} tomó su número",
                    quoted("name")
                ),
                None => format!("Eliminó al participante {}", quoted("name")),
            },
            other => format!("Eliminó {other} {}", quoted("name")),
        },
        "cancel_scan" => format!(
            "Anuló un registro de {}: se quitaron {} puntos. Motivo: {}",
            text("scan_participant").unwrap_or_else(gone),
            number("removed"),
            text("reason").unwrap_or_default()
        ),
        other => format!(
            "{other} ({entity} {})",
            r.get::<Option<String>, _>("entity_id").unwrap_or_default()
        ),
    }
}

/// Writes one entry of the general audit log, inside the transaction of the
/// change it records so the two commit or fail together. `describe` above
/// puts each action in words; a new action needs a line there too.
/// (tx, admin 1, "update_user", "user", Some("3"), None) -> one row
pub async fn record<'e>(
    db: impl sqlx::PgExecutor<'e>,
    by: i32,
    action: &str,
    entity: &str,
    entity_id: Option<String>,
    detail: Option<serde_json::Value>,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO audit_log (user_id, action, entity, entity_id, detail)
         VALUES ($1, $2, $3, $4, COALESCE($5::TEXT::JSONB, '{}'))",
    )
    .bind(by)
    .bind(action)
    .bind(entity)
    .bind(entity_id)
    .bind(detail.map(|d| d.to_string()))
    .execute(db)
    .await?;
    Ok(())
}
