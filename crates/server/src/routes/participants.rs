//! Participants: list, register, edit, and the payload for their chip and QR
//! code.

use axum::extract::{Path, State};
use pm_core::chip::{self, qr_text};
use pm_core::ids::{from_hex16, to_hex};
use pm_core::wire::{Participant, ParticipantInput, Permission, Saved, TagResponse};
use sqlx::{Postgres, Row, Transaction};

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::msgpack::Msgpack;

/// Lists all participants.
/// GET /v1/participants -> [Participant { number: 17, .. }]
pub async fn list(
    State(state): State<AppState>,
    _user: AuthUser,
) -> ApiResult<Msgpack<Vec<Participant>>> {
    let rows = sqlx::query(
        "SELECT p.id, p.participant_number, p.first_name, p.last_name, p.age, p.church_id,
                p.is_active, ps.total
           FROM participant p JOIN participant_score ps ON ps.participant_id = p.id
          ORDER BY p.participant_number",
    )
    .fetch_all(&state.db)
    .await?;

    Ok(Msgpack(
        rows.into_iter()
            .map(|r| Participant {
                id: r.get("id"),
                number: r.get("participant_number"),
                first_name: r.get("first_name"),
                last_name: r.get("last_name"),
                age: r.get("age"),
                church_id: r.get("church_id"),
                active: r.get("is_active"),
                total: r.get("total"),
            })
            .collect(),
    ))
}

/// Creates a participant.
/// { first_name: "Ana", number: None } -> Saved { id: 42 }
pub async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(input): Msgpack<ParticipantInput>,
) -> ApiResult<Msgpack<Saved>> {
    user.require(Permission::RegisterParticipants)?;
    let clean = validate(&input)?;

    let mut tx = state.db.begin().await?;
    let id = insert(
        &mut tx,
        &clean,
        input.number,
        input.age,
        input.church_id,
        user.id,
    )
    .await?;
    audit(&mut tx, user.id, "create_participant", id).await?;
    tx.commit().await?;

    Ok(Msgpack(Saved { id }))
}

/// Updates a participant.
/// POST /v1/participants/42 { number: 18 } -> Saved { id: 42 }
pub async fn update(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
    Msgpack(input): Msgpack<ParticipantInput>,
) -> ApiResult<Msgpack<Saved>> {
    user.require(Permission::RegisterParticipants)?;
    let clean = validate(&input)?;
    if let Some(n) = input.number {
        check_number(n)?;
    }

    let mut tx = state.db.begin().await?;
    let done = sqlx::query(
        "UPDATE participant SET
            participant_number = COALESCE($2, participant_number),
            first_name = $3, last_name = $4, age = $5, church_id = $6, is_active = $7
          WHERE id = $1",
    )
    .bind(id)
    .bind(input.number)
    .bind(&clean.first_name)
    .bind(&clean.last_name)
    .bind(input.age)
    .bind(input.church_id)
    .bind(input.active)
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    audit(&mut tx, user.id, "update_participant", id).await?;
    tx.commit().await?;

    Ok(Msgpack(Saved { id }))
}

/// Returns chip tag.
/// GET /v1/participants/42/tag -> TagResponse { qr: "UAJ4..", .. }
pub async fn tag(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<TagResponse>> {
    user.require(Permission::RegisterParticipants)?;
    let row = sqlx::query(
        "SELECT participant_number, first_name || ' ' || last_name AS name, code
           FROM participant WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    build_tag(&state, row)
}

/// Returns tag by number.
/// GET /v1/participants/by-number/17/tag -> TagResponse
pub async fn tag_by_number(
    State(state): State<AppState>,
    user: AuthUser,
    Path(number): Path<i32>,
) -> ApiResult<Msgpack<TagResponse>> {
    user.require(Permission::RegisterParticipants)?;
    let row = sqlx::query(
        "SELECT participant_number, first_name || ' ' || last_name AS name, code
           FROM participant WHERE participant_number = $1",
    )
    .bind(number)
    .fetch_optional(&state.db)
    .await?;
    build_tag(&state, row)
}

/// Seals participant tag.
/// row with code "3fa2..." -> TagResponse { payload, qr }
fn build_tag(
    state: &AppState,
    row: Option<sqlx::postgres::PgRow>,
) -> ApiResult<Msgpack<TagResponse>> {
    let row = row.ok_or(ApiError::NotFound)?;
    let code = from_hex16(row.get("code"))?;
    let payload = state.chip_keys.seal(&code)?;

    Ok(Msgpack(TagResponse {
        number: row.get("participant_number"),
        name: row.get("name"),
        payload: payload.to_vec(),
        qr_text: qr_text(&payload),
    }))
}

// ------------------------------------------------------------- shared logic

/// Trimmed, checked fields of a participant.
pub struct Clean {
    pub first_name: String,
    pub last_name: String,
}

/// Validates participant input.
/// { first_name: " Ana " } -> Clean { first_name: "Ana", .. }
pub fn validate(input: &ParticipantInput) -> ApiResult<Clean> {
    let first_name = input.first_name.trim().to_owned();
    let last_name = input.last_name.trim().to_owned();
    if first_name.is_empty() || last_name.is_empty() {
        return Err(ApiError::BadRequest(
            "El nombre y el apellido son obligatorios".to_owned(),
        ));
    }
    if first_name.chars().count() > 100 || last_name.chars().count() > 100 {
        return Err(ApiError::BadRequest(
            "El nombre y el apellido admiten hasta 100 caracteres".to_owned(),
        ));
    }
    if input.age.is_some_and(|age| !(0..=120).contains(&age)) {
        return Err(ApiError::BadRequest("La edad no es válida".to_owned()));
    }
    Ok(Clean {
        first_name,
        last_name,
    })
}

/// Checks positive number.
/// 0 -> Err("...mayor que cero")
pub fn check_number(n: i32) -> ApiResult<()> {
    if n > 0 {
        Ok(())
    } else {
        Err(ApiError::BadRequest(
            "El número de participante debe ser mayor que cero".to_owned(),
        ))
    }
}

/// Inserts one participant.
/// { first_name: "Ana", number: None } -> id 42, number 18
pub async fn insert(
    tx: &mut Transaction<'static, Postgres>,
    clean: &Clean,
    input_number: Option<i32>,
    age: Option<i32>,
    church_id: Option<i32>,
    created_by: i32,
) -> ApiResult<i32> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('pm.participant_number'))")
        .execute(&mut **tx)
        .await?;

    let number = match input_number {
        Some(n) => {
            check_number(n)?;
            n
        }
        None => {
            sqlx::query_scalar::<_, i32>(
                "SELECT COALESCE(MAX(participant_number), 0) + 1 FROM participant",
            )
            .fetch_one(&mut **tx)
            .await?
        }
    };

    let code = to_hex(&chip::new_code()?);
    let id: i32 = sqlx::query_scalar(
        "INSERT INTO participant
                (participant_number, code, first_name, last_name, age, church_id, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(number)
    .bind(code)
    .bind(&clean.first_name)
    .bind(&clean.last_name)
    .bind(age)
    .bind(church_id)
    .bind(created_by)
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}

/// Writes audit entry.
/// (user 1, "create", 42) -> audit_log row
async fn audit(
    tx: &mut Transaction<'static, Postgres>,
    user_id: i32,
    action: &str,
    participant_id: i32,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO audit_log (user_id, action, entity, entity_id) VALUES ($1, $2, 'participant', $3)",
    )
    .bind(user_id)
    .bind(action)
    .bind(participant_id.to_string())
    .execute(&mut **tx)
    .await?;
    Ok(())
}
