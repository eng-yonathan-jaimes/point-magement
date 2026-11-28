//! Participants: list, register, edit, and the payload for their chip and QR
//! code.

use std::collections::HashSet;

use axum::extract::{Path, State};
use pm_core::chip::{self, qr_text};
use pm_core::ids::{from_hex16, to_hex};
use pm_core::wire::{
    Participant, ParticipantDeleted, ParticipantInput, Permission, Saved, TagResponse,
};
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
    let person = NewParticipant {
        clean: validate(&input)?,
        number: input.number,
        age: input.age,
        church_id: input.church_id,
    };

    let mut tx = state.db.begin().await?;
    // One person in, one id out.
    let id = insert_all(&mut tx, &[person], user.id).await?[0];
    super::audit::record(
        &mut *tx,
        user.id,
        "create_participant",
        "participant",
        Some(id.to_string()),
        None,
    )
    .await?;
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
    super::audit::record(
        &mut *tx,
        user.id,
        "update_participant",
        "participant",
        Some(id.to_string()),
        None,
    )
    .await?;
    tx.commit().await?;

    Ok(Msgpack(Saved { id }))
}

/// Deletes a participant with no points history. The one with the highest
/// number takes the deleted number (migrations/0011). Admins only.
/// POST /v1/participants/42/delete (#5) -> { number: 5, moved_name: "Daniela Chaparro", moved_from: 143 }
pub async fn delete(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<ParticipantDeleted>> {
    user.require_admin()?;
    let mut tx = state.db.begin().await?;
    let name: Option<String> = sqlx::query_scalar(
        "SELECT full_name(first_name, last_name) FROM participant WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let r = sqlx::query("SELECT * FROM delete_participant($1)")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    match r.get::<String, _>("status").as_str() {
        "ok" => {}
        "has_points" => {
            return Err(ApiError::BadRequest(
                "Tiene puntos o registros: no se puede eliminar. Márquelo como inactivo."
                    .to_owned(),
            ));
        }
        _ => return Err(ApiError::NotFound),
    }
    let number: i32 = r.get("deleted_number");
    let moved_from: Option<i32> = r.get("moved_from");
    let moved_name: Option<String> = match r.get::<Option<i32>, _>("moved_id") {
        Some(moved) => {
            sqlx::query_scalar(
                "SELECT full_name(first_name, last_name) FROM participant WHERE id = $1",
            )
            .bind(moved)
            .fetch_optional(&mut *tx)
            .await?
        }
        None => None,
    };
    super::audit::record(
        &mut *tx,
        user.id,
        "delete",
        "participant",
        Some(id.to_string()),
        Some(serde_json::json!({
            "name": format!("#{number} {}", name.unwrap_or_default()),
            "moved": moved_name.as_ref().map(|m| format!("{m} (#{} → #{number})", moved_from.unwrap_or_default())),
        })),
    )
    .await?;
    tx.commit().await?;
    Ok(Msgpack(ParticipantDeleted {
        number,
        moved_name,
        moved_from,
    }))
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
        "SELECT participant_number, full_name(first_name, last_name) AS name, code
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
        "SELECT participant_number, full_name(first_name, last_name) AS name, code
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

/// A participant to add, already checked.
pub struct NewParticipant {
    pub clean: Clean,
    /// `None` takes the next free number.
    pub number: Option<i32>,
    pub age: Option<i32>,
    pub church_id: Option<i32>,
}

/// Inserts participants in one statement, in order. Those without a number
/// get the next ones after the highest taken so far, as if added one by
/// one, skipping any number another of them asks for.
/// [Ana (none), Luis (#4)] with #1..#3 taken -> ids of Ana #5 and Luis #4
pub async fn insert_all(
    tx: &mut Transaction<'static, Postgres>,
    people: &[NewParticipant],
    created_by: i32,
) -> ApiResult<Vec<i32>> {
    let asked: HashSet<i32> = people.iter().filter_map(|p| p.number).collect();
    for &n in &asked {
        check_number(n)?;
    }

    // Two registrations at once must not both take the same next number.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('pm.participant_number'))")
        .execute(&mut **tx)
        .await?;
    let mut last: i32 =
        sqlx::query_scalar("SELECT COALESCE(MAX(participant_number), 0) FROM participant")
            .fetch_one(&mut **tx)
            .await?;
    let mut numbers = Vec::with_capacity(people.len());
    for p in people {
        let n = match p.number {
            Some(n) => n,
            None => next_free(last, &asked)?,
        };
        last = last.max(n);
        numbers.push(n);
    }

    let codes = people
        .iter()
        .map(|_| Ok(to_hex(&chip::new_code()?)))
        .collect::<ApiResult<Vec<_>>>()?;
    let ids = sqlx::query_scalar(
        "INSERT INTO participant
                (participant_number, code, first_name, last_name, age, church_id, created_by)
         SELECT p.number, p.code, p.first_name, p.last_name, p.age, p.church_id, $7
           FROM unnest($1::INT[], $2::TEXT[], $3::TEXT[], $4::TEXT[], $5::INT[], $6::INT[])
                    WITH ORDINALITY AS p (number, code, first_name, last_name, age, church_id, n)
          ORDER BY p.n
         RETURNING id",
    )
    .bind(&numbers)
    .bind(&codes)
    .bind(
        people
            .iter()
            .map(|p| p.clean.first_name.as_str())
            .collect::<Vec<_>>(),
    )
    .bind(
        people
            .iter()
            .map(|p| p.clean.last_name.as_str())
            .collect::<Vec<_>>(),
    )
    .bind(people.iter().map(|p| p.age).collect::<Vec<_>>())
    .bind(people.iter().map(|p| p.church_id).collect::<Vec<_>>())
    .bind(created_by)
    .fetch_all(&mut **tx)
    .await?;
    Ok(ids)
}

/// The first number after `last` that no one in the same batch asks for.
/// (3, {4}) -> 5
fn next_free(last: i32, asked: &HashSet<i32>) -> ApiResult<i32> {
    let none_left = || ApiError::BadRequest("No quedan números de participante libres".to_owned());
    let first = last.checked_add(1).ok_or_else(none_left)?;
    (first..=i32::MAX)
        .find(|n| !asked.contains(n))
        .ok_or_else(none_left)
}
