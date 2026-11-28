//! The sign-up workbook: registration forms, guardian permits, who
//! withdrew, the staff list and the shirt size replies (migrations/0010).
//!
//! An admin uploads the whole workbook once; every sheet it knows is read by
//! its name and column headings, and replaces what was there before, in one
//! transaction. After that each row is added, edited and deleted from the
//! panel. Admins only: the data holds health and contact details, minors'
//! included.
//!
//! | Sheet | Table | Endpoints under /v1/registrations |
//! | --- | --- | --- |
//! | `Respuestas de formulario 1` | `registration` (required) | `/forms` |
//! | `doc` | `guardian_permit` | `/permits` |
//! | `Names not going` | `withdrawn_person` | `/withdrawn` |
//! | `Games` | `staff_name` | `/staff` |
//! | `Sizes` | `size_reply`, `size_reply_item` | `/sizes` |
//!
//! Each has `POST /x` to add, `POST /x/{id}` to edit and `POST /x/{id}/delete`.
//!
//! On upload, form and permit rows are linked to a participant by first and
//! last name, ignoring case, accents and extra spaces, when exactly one
//! participant has that name. From the panel they are linked by participant
//! number.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use axum::extract::{Path, State};
use calamine::{Data, Reader, Xlsx};
use pm_core::wire::{
    GuardianPermit, ImportRequest, NamedRow, Registration, RegistrationBook,
    RegistrationImportResponse, Saved, SizeItem, SizeReply, StaffMember,
};
use sqlx::{PgExecutor, Row};

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::msgpack::Msgpack;

/// Most rows read from one sheet.
const MAX_ROWS: usize = 5_000;
/// Longest text kept from one cell or field.
const MAX_CELL: usize = 2_000;
/// Most sex/size pairs in one size reply.
const MAX_ITEMS: usize = 50;
/// What a staff member can be at the event, in the order a carnet prints
/// them. Mirrored by STAFF_ROLES in apps/web/src/lib/types.ts.
pub const STAFF_ROLES: [&str; 9] = [
    "Junta de zona",
    "Pastor",
    "Líder de zona",
    "Líder",
    "Departamento TI",
    "Ingeniería de Sonido",
    "Primeros Auxilios",
    "Acomodación",
    "Staff",
];

// ------------------------------------------------------------------ sheets

/// The five lists. Every statement that names a table is written out here,
/// so no SQL is ever assembled from text.
#[derive(Clone, Copy, Debug)]
enum Sheet {
    Forms,
    Permits,
    Withdrawn,
    Staff,
    Sizes,
}

impl Sheet {
    /// Deletes one row.
    /// Sheet::Staff -> "DELETE FROM staff_name WHERE id = $1"
    fn delete_one(self) -> &'static str {
        match self {
            Self::Forms => "DELETE FROM registration WHERE id = $1",
            Self::Permits => "DELETE FROM guardian_permit WHERE id = $1",
            Self::Withdrawn => "DELETE FROM withdrawn_person WHERE id = $1",
            Self::Staff => "DELETE FROM staff_name WHERE id = $1",
            // Its items go with it (ON DELETE CASCADE).
            Self::Sizes => "DELETE FROM size_reply WHERE id = $1",
        }
    }

    /// Names the sheet for the audit log.
    /// Sheet::Withdrawn -> "withdrawn"
    fn label(self) -> &'static str {
        match self {
            Self::Forms => "form",
            Self::Permits => "permit",
            Self::Withdrawn => "withdrawn",
            Self::Staff => "staff",
            Self::Sizes => "sizes",
        }
    }
}

/// Every table, children first, to empty them before an upload.
const CLEAR_ALL: [&str; 6] = [
    "DELETE FROM size_reply_item",
    "DELETE FROM size_reply",
    "DELETE FROM staff_name",
    "DELETE FROM withdrawn_person",
    "DELETE FROM guardian_permit",
    "DELETE FROM registration",
];

// ------------------------------------------------------------------- read

/// Everything loaded, for the admin's page.
/// GET /v1/registrations -> RegistrationBook { registrations: [143], .. }
// One query and one mapping per list; splitting it would only scatter them.
#[allow(clippy::too_many_lines)]
pub async fn book(
    State(state): State<AppState>,
    user: AuthUser,
) -> ApiResult<Msgpack<RegistrationBook>> {
    user.require_admin()?;

    let registrations = sqlx::query(
        "SELECT r.*, p.participant_number,
                to_char(r.submitted_at, 'YYYY-MM-DD HH24:MI') AS submitted,
                to_char(r.birth_date, 'YYYY-MM-DD') AS born
           FROM registration r
           LEFT JOIN participant p ON p.id = r.participant_id
          ORDER BY p.participant_number NULLS LAST, r.first_name, r.last_name",
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| Registration {
        id: r.get("id"),
        participant_id: r.get("participant_id"),
        number: r.get("participant_number"),
        submitted_at: r.get("submitted"),
        email: r.get("email"),
        filled_by: r.get("filled_by"),
        first_name: r.get("first_name"),
        last_name: r.get("last_name"),
        sex: r.get("sex"),
        doc_type: r.get("doc_type"),
        doc_number: r.get("doc_number"),
        birthplace: r.get("birthplace"),
        birth_date: r.get("born"),
        age: r.get("age"),
        address: r.get("address"),
        phone: r.get("phone"),
        shirt_size: r.get("shirt_size"),
        health_insurance: r.get("health_insurance"),
        blood_type: r.get("blood_type"),
        allergies: r.get("allergies"),
        medication: r.get("medication"),
        church: r.get("church"),
        pastor: r.get("pastor"),
        youth_leader: r.get("youth_leader"),
        accepts_rules: r.get("accepts_rules"),
        guardian_name: r.get("guardian_name"),
        guardian_doc_type: r.get("guardian_doc_type"),
        guardian_doc_number: r.get("guardian_doc_number"),
        guardian_authorizes: r.get("guardian_authorizes"),
        guardian_doc_photo: r.get("guardian_doc_photo"),
    })
    .collect();

    let permits = sqlx::query(
        "SELECT g.*, p.participant_number
           FROM guardian_permit g
           LEFT JOIN participant p ON p.id = g.participant_id
          ORDER BY g.id",
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| GuardianPermit {
        id: r.get("id"),
        participant_id: r.get("participant_id"),
        number: r.get("participant_number"),
        first_name: r.get("first_name"),
        last_name: r.get("last_name"),
        age: r.get("age"),
        church: r.get("church"),
        pastor: r.get("pastor"),
        leader: r.get("leader"),
        conditions: r.get("conditions"),
        guardian_name: r.get("guardian_name"),
        guardian_doc_type: r.get("guardian_doc_type"),
        guardian_doc_number: r.get("guardian_doc_number"),
        authorizes: r.get("authorizes"),
        status: r.get("status"),
    })
    .collect();

    let named = |rows: Vec<sqlx::postgres::PgRow>| -> Vec<NamedRow> {
        rows.into_iter()
            .map(|r| NamedRow {
                id: r.get("id"),
                name: r.get("name"),
            })
            .collect()
    };
    let withdrawn = named(
        sqlx::query("SELECT id, name FROM withdrawn_person ORDER BY id")
            .fetch_all(&state.db)
            .await?,
    );
    let staff = sqlx::query("SELECT id, name, roles, zone FROM staff_name ORDER BY id")
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .map(|r| StaffMember {
            id: r.get("id"),
            name: r.get("name"),
            roles: r.get("roles"),
            zone: r.get("zone"),
        })
        .collect();

    let mut items: HashMap<i32, Vec<SizeItem>> = HashMap::new();
    for r in
        sqlx::query("SELECT reply_id, sex, size FROM size_reply_item ORDER BY reply_id, position")
            .fetch_all(&state.db)
            .await?
    {
        items.entry(r.get("reply_id")).or_default().push(SizeItem {
            sex: r.get("sex"),
            size: r.get("size"),
        });
    }
    let size_replies = sqlx::query(
        "SELECT id, email, filled_by, to_char(submitted_at, 'YYYY-MM-DD HH24:MI') AS submitted
           FROM size_reply ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| {
        let id: i32 = r.get("id");
        SizeReply {
            id,
            submitted_at: r.get("submitted"),
            email: r.get("email"),
            filled_by: r.get("filled_by"),
            items: items.remove(&id).unwrap_or_default(),
        }
    })
    .collect();

    Ok(Msgpack(RegistrationBook {
        registrations,
        permits,
        withdrawn,
        staff,
        size_replies,
    }))
}

// ------------------------------------------------------------- one by one

/// Adds a form. `number` links it to that participant; `id` and
/// `participant_id` are ignored.
/// POST /v1/registrations/forms { first_name: "Ana", number: 17 } -> Saved { id }
pub async fn create_form(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(input): Msgpack<Registration>,
) -> ApiResult<Msgpack<Saved>> {
    save_form_checked(&state, &user, None, input).await
}

/// Edits a form.
/// POST /v1/registrations/forms/4 { .. } -> Saved { id: 4 }
pub async fn update_form(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
    Msgpack(input): Msgpack<Registration>,
) -> ApiResult<Msgpack<Saved>> {
    save_form_checked(&state, &user, Some(id), input).await
}

/// Checks and saves a form from the panel.
/// (None, { first_name: "Ana", number: 17 }) -> Saved { id: 150 }
async fn save_form_checked(
    state: &AppState,
    user: &AuthUser,
    id: Option<i32>,
    input: Registration,
) -> ApiResult<Msgpack<Saved>> {
    user.require_admin()?;
    let form = clean_form(&input)?;
    let mut tx = state.db.begin().await?;
    let participant = participant_by_number(&mut *tx, form.number).await?;
    if let Some(p) = participant {
        let taken: Option<i32> = sqlx::query_scalar(
            "SELECT id FROM registration WHERE participant_id = $1 AND id <> COALESCE($2, 0)",
        )
        .bind(p)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        if taken.is_some() {
            return Err(ApiError::BadRequest(format!(
                "El participante #{} ya tiene un formulario",
                form.number.unwrap_or_default()
            )));
        }
    }
    let saved = save_form(&mut *tx, id, &form, participant).await?;
    audit_row(
        &mut tx,
        user,
        "save_registration_row",
        Sheet::Forms,
        saved,
        &form.first_name,
    )
    .await?;
    tx.commit().await?;
    Ok(Msgpack(Saved { id: saved }))
}

/// Adds a guardian permit.
/// POST /v1/registrations/permits { first_name: "Ana", status: "asked" } -> Saved { id }
pub async fn create_permit(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(input): Msgpack<GuardianPermit>,
) -> ApiResult<Msgpack<Saved>> {
    save_permit_checked(&state, &user, None, input).await
}

/// Edits a guardian permit.
/// POST /v1/registrations/permits/3 { status: "done", .. } -> Saved { id: 3 }
pub async fn update_permit(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
    Msgpack(input): Msgpack<GuardianPermit>,
) -> ApiResult<Msgpack<Saved>> {
    save_permit_checked(&state, &user, Some(id), input).await
}

/// Checks and saves a permit from the panel.
/// (Some(3), { status: "done" }) -> Saved { id: 3 }
async fn save_permit_checked(
    state: &AppState,
    user: &AuthUser,
    id: Option<i32>,
    input: GuardianPermit,
) -> ApiResult<Msgpack<Saved>> {
    user.require_admin()?;
    let permit = clean_permit(&input)?;
    let mut tx = state.db.begin().await?;
    let participant = participant_by_number(&mut *tx, permit.number).await?;
    let saved = save_permit(&mut *tx, id, &permit, participant).await?;
    audit_row(
        &mut tx,
        user,
        "save_registration_row",
        Sheet::Permits,
        saved,
        &permit.first_name,
    )
    .await?;
    tx.commit().await?;
    Ok(Msgpack(Saved { id: saved }))
}

/// Adds a name to the withdrawn list.
/// POST /v1/registrations/withdrawn { name: "Ana Gómez" } -> Saved { id }
pub async fn create_withdrawn(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(input): Msgpack<NamedRow>,
) -> ApiResult<Msgpack<Saved>> {
    save_withdrawn(&state, &user, None, &input).await
}

/// Edits a name on the withdrawn list.
/// POST /v1/registrations/withdrawn/2 { name: "Ana Gómez" } -> Saved { id: 2 }
pub async fn update_withdrawn(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
    Msgpack(input): Msgpack<NamedRow>,
) -> ApiResult<Msgpack<Saved>> {
    save_withdrawn(&state, &user, Some(id), &input).await
}

/// Adds a staff member.
/// `POST /v1/registrations/staff { name: "Mario", roles: ["Pastor"] }` -> `Saved { id }`
pub async fn create_staff(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(input): Msgpack<StaffMember>,
) -> ApiResult<Msgpack<Saved>> {
    save_staff(&state, &user, None, &input).await
}

/// Edits a staff member.
/// `POST /v1/registrations/staff/2 { name: "Mario", roles: ["Líder de zona"] }` -> `Saved { id: 2 }`
pub async fn update_staff(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
    Msgpack(input): Msgpack<StaffMember>,
) -> ApiResult<Msgpack<Saved>> {
    save_staff(&state, &user, Some(id), &input).await
}

/// Checks and saves a staff member: a name, and roles from STAFF_ROLES,
/// kept in that order and each once.
/// `(None, { name: " Mario ", roles: ["Líder", "Pastor"] })` -> roles `["Pastor", "Líder"]`
async fn save_staff(
    state: &AppState,
    user: &AuthUser,
    id: Option<i32>,
    input: &StaffMember,
) -> ApiResult<Msgpack<Saved>> {
    user.require_admin()?;
    let name = super::input::required_name(&input.name, 200, "El nombre")?;
    let roles = staff_roles(&input.roles)?;
    if input.zone.is_some_and(|z| !(1..=99).contains(&z)) {
        return Err(ApiError::BadRequest(
            "La zona debe ser un número de 1 a 99".to_owned(),
        ));
    }
    let sql = if id.is_some() {
        "UPDATE staff_name SET name = $2, roles = $3, zone = $4 WHERE id = $1 RETURNING id"
    } else {
        "INSERT INTO staff_name (name, roles, zone) SELECT $2, $3, $4 WHERE $1::INT IS NULL
         RETURNING id"
    };
    let mut tx = state.db.begin().await?;
    let saved: i32 = sqlx::query_scalar(sql)
        .bind(id)
        .bind(&name)
        .bind(&roles)
        .bind(input.zone)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::NotFound)?;
    audit_row(
        &mut tx,
        user,
        "save_registration_row",
        Sheet::Staff,
        saved,
        &name,
    )
    .await?;
    tx.commit().await?;
    Ok(Msgpack(Saved { id: saved }))
}

/// Checks roles against STAFF_ROLES and puts them in its order.
/// `["Líder", " pastor "]` -> `Ok(["Pastor", "Líder"])`; `["Jefe"]` -> `Err`
fn staff_roles(roles: &[String]) -> ApiResult<Vec<String>> {
    let wanted: Vec<String> = roles.iter().map(|r| normalize(r)).collect();
    if let Some(unknown) = roles.iter().find(|r| {
        !STAFF_ROLES
            .iter()
            .any(|known| normalize(known) == normalize(r))
    }) {
        return Err(ApiError::BadRequest(format!(
            "Rol desconocido: «{unknown}». Use: {}",
            STAFF_ROLES.join(", ")
        )));
    }
    Ok(STAFF_ROLES
        .iter()
        .filter(|known| wanted.contains(&normalize(known)))
        .map(|known| (*known).to_owned())
        .collect())
}

/// Saves a name on the withdrawn list.
/// (None, { name: " Ana Gómez " }) -> Saved { id: 7 }
async fn save_withdrawn(
    state: &AppState,
    user: &AuthUser,
    id: Option<i32>,
    input: &NamedRow,
) -> ApiResult<Msgpack<Saved>> {
    user.require_admin()?;
    let name = super::input::required_name(&input.name, 200, "El nombre")?;
    let sql = if id.is_some() {
        "UPDATE withdrawn_person SET name = $2 WHERE id = $1 RETURNING id"
    } else {
        // `$1 IS NULL` only gives the unused id a type.
        "INSERT INTO withdrawn_person (name) SELECT $2 WHERE $1::INT IS NULL RETURNING id"
    };
    let mut tx = state.db.begin().await?;
    let saved: i32 = sqlx::query_scalar(sql)
        .bind(id)
        .bind(&name)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::NotFound)?;
    audit_row(
        &mut tx,
        user,
        "save_registration_row",
        Sheet::Withdrawn,
        saved,
        &name,
    )
    .await?;
    tx.commit().await?;
    Ok(Msgpack(Saved { id: saved }))
}

/// Adds a size reply with its pairs.
/// POST /v1/registrations/sizes { items: [F XS] } -> Saved { id }
pub async fn create_sizes(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(input): Msgpack<SizeReply>,
) -> ApiResult<Msgpack<Saved>> {
    save_sizes_checked(&state, &user, None, input).await
}

/// Edits a size reply; its pairs are replaced by the ones sent.
/// POST /v1/registrations/sizes/9 { items: [M L] } -> Saved { id: 9 }
pub async fn update_sizes(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
    Msgpack(input): Msgpack<SizeReply>,
) -> ApiResult<Msgpack<Saved>> {
    save_sizes_checked(&state, &user, Some(id), input).await
}

/// Checks and saves a size reply from the panel.
/// (None, { email: "a@b.co", items: [F XS] }) -> Saved { id: 140 }
async fn save_sizes_checked(
    state: &AppState,
    user: &AuthUser,
    id: Option<i32>,
    input: SizeReply,
) -> ApiResult<Msgpack<Saved>> {
    user.require_admin()?;
    let reply = clean_sizes(&input)?;
    let mut tx = state.db.begin().await?;
    let saved = save_sizes(&mut tx, id, &reply).await?;
    let label = reply.email.clone().unwrap_or_default();
    audit_row(
        &mut tx,
        user,
        "save_registration_row",
        Sheet::Sizes,
        saved,
        &label,
    )
    .await?;
    tx.commit().await?;
    Ok(Msgpack(Saved { id: saved }))
}

/// Deletes a form.
/// POST /v1/registrations/forms/4/delete -> Saved { id: 4 }
pub async fn delete_form(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<Saved>> {
    remove(&state, &user, Sheet::Forms, id).await
}

/// Deletes a permit.
/// POST /v1/registrations/permits/3/delete -> Saved { id: 3 }
pub async fn delete_permit(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<Saved>> {
    remove(&state, &user, Sheet::Permits, id).await
}

/// Deletes a withdrawn name.
/// POST /v1/registrations/withdrawn/2/delete -> Saved { id: 2 }
pub async fn delete_withdrawn(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<Saved>> {
    remove(&state, &user, Sheet::Withdrawn, id).await
}

/// Deletes a staff name.
/// POST /v1/registrations/staff/2/delete -> Saved { id: 2 }
pub async fn delete_staff(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<Saved>> {
    remove(&state, &user, Sheet::Staff, id).await
}

/// Deletes a size reply and its pairs.
/// POST /v1/registrations/sizes/9/delete -> Saved { id: 9 }
pub async fn delete_sizes(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i32>,
) -> ApiResult<Msgpack<Saved>> {
    remove(&state, &user, Sheet::Sizes, id).await
}

/// Deletes one row of a sheet.
/// (Staff, 2) -> row gone, Saved { id: 2 }
async fn remove(
    state: &AppState,
    user: &AuthUser,
    sheet: Sheet,
    id: i32,
) -> ApiResult<Msgpack<Saved>> {
    user.require_admin()?;
    let mut tx = state.db.begin().await?;
    let done = sqlx::query(sheet.delete_one())
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    audit_row(&mut tx, user, "delete_registration_row", sheet, id, "").await?;
    tx.commit().await?;
    Ok(Msgpack(Saved { id }))
}

/// Notes a change of one row in the audit log.
/// (admin, "delete_registration_row", Staff, 2, "") -> one audit row
async fn audit_row(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    user: &AuthUser,
    action: &str,
    sheet: Sheet,
    id: i32,
    name: &str,
) -> ApiResult<()> {
    super::audit::record(
        &mut **tx,
        user.id,
        action,
        "registration",
        Some(id.to_string()),
        Some(serde_json::json!({ "sheet": sheet.label(), "name": name })),
    )
    .await
}

/// Finds the participant a panel row is linked to by number.
/// Some(17) -> Some(42), None -> None, Some(999) -> Err("no existe")
async fn participant_by_number<'e>(
    db: impl PgExecutor<'e>,
    number: Option<i32>,
) -> ApiResult<Option<i32>> {
    let Some(number) = number else {
        return Ok(None);
    };
    let id: Option<i32> =
        sqlx::query_scalar("SELECT id FROM participant WHERE participant_number = $1")
            .bind(number)
            .fetch_optional(db)
            .await?;
    id.map(Some)
        .ok_or_else(|| ApiError::BadRequest(format!("No existe el participante #{number}")))
}

// ------------------------------------------------------------------ saving

/// Inserts a form, or updates it when `id` is given.
/// (None, form, Some(17)) -> new id
async fn save_form<'e>(
    db: impl PgExecutor<'e>,
    id: Option<i32>,
    f: &Registration,
    participant: Option<i32>,
) -> ApiResult<i32> {
    let sql = if id.is_some() {
        "UPDATE registration SET participant_id = $2, submitted_at = $3::TIMESTAMP, email = $4,
             filled_by = $5, first_name = $6, last_name = $7, sex = $8, doc_type = $9,
             doc_number = $10, birthplace = $11, birth_date = $12::DATE, age = $13,
             address = $14, phone = $15, shirt_size = $16, health_insurance = $17,
             blood_type = $18, allergies = $19, medication = $20, church = $21, pastor = $22,
             youth_leader = $23, accepts_rules = $24, guardian_name = $25,
             guardian_doc_type = $26, guardian_doc_number = $27, guardian_authorizes = $28,
             guardian_doc_photo = $29
         WHERE id = $1 RETURNING id"
    } else {
        "INSERT INTO registration (participant_id, submitted_at, email, filled_by, first_name,
             last_name, sex, doc_type, doc_number, birthplace, birth_date, age, address, phone,
             shirt_size, health_insurance, blood_type, allergies, medication, church, pastor,
             youth_leader, accepts_rules, guardian_name, guardian_doc_type, guardian_doc_number,
             guardian_authorizes, guardian_doc_photo)
         SELECT $2, $3::TIMESTAMP, $4, $5, $6, $7, $8, $9, $10, $11, $12::DATE, $13, $14, $15,
                $16, $17, $18, $19, $20, $21, $22, $23, $24, $25, $26, $27, $28, $29
          WHERE $1::INT IS NULL
         RETURNING id"
    };
    sqlx::query_scalar(sql)
        .bind(id)
        .bind(participant)
        .bind(&f.submitted_at)
        .bind(&f.email)
        .bind(&f.filled_by)
        .bind(&f.first_name)
        .bind(&f.last_name)
        .bind(&f.sex)
        .bind(&f.doc_type)
        .bind(&f.doc_number)
        .bind(&f.birthplace)
        .bind(&f.birth_date)
        .bind(f.age)
        .bind(&f.address)
        .bind(&f.phone)
        .bind(&f.shirt_size)
        .bind(&f.health_insurance)
        .bind(&f.blood_type)
        .bind(&f.allergies)
        .bind(&f.medication)
        .bind(&f.church)
        .bind(&f.pastor)
        .bind(&f.youth_leader)
        .bind(&f.accepts_rules)
        .bind(&f.guardian_name)
        .bind(&f.guardian_doc_type)
        .bind(&f.guardian_doc_number)
        .bind(&f.guardian_authorizes)
        .bind(&f.guardian_doc_photo)
        .fetch_optional(db)
        .await?
        .ok_or(ApiError::NotFound)
}

/// Inserts a permit, or updates it when `id` is given.
/// (Some(3), permit, None) -> 3
async fn save_permit<'e>(
    db: impl PgExecutor<'e>,
    id: Option<i32>,
    p: &GuardianPermit,
    participant: Option<i32>,
) -> ApiResult<i32> {
    let sql = if id.is_some() {
        "UPDATE guardian_permit SET participant_id = $2, first_name = $3, last_name = $4,
             age = $5, church = $6, pastor = $7, leader = $8, conditions = $9,
             guardian_name = $10, guardian_doc_type = $11, guardian_doc_number = $12,
             authorizes = $13, status = $14
         WHERE id = $1 RETURNING id"
    } else {
        "INSERT INTO guardian_permit (participant_id, first_name, last_name, age, church, pastor,
             leader, conditions, guardian_name, guardian_doc_type, guardian_doc_number,
             authorizes, status)
         SELECT $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14
          WHERE $1::INT IS NULL
         RETURNING id"
    };
    sqlx::query_scalar(sql)
        .bind(id)
        .bind(participant)
        .bind(&p.first_name)
        .bind(&p.last_name)
        .bind(p.age)
        .bind(&p.church)
        .bind(&p.pastor)
        .bind(&p.leader)
        .bind(&p.conditions)
        .bind(&p.guardian_name)
        .bind(&p.guardian_doc_type)
        .bind(&p.guardian_doc_number)
        .bind(&p.authorizes)
        .bind(&p.status)
        .fetch_optional(db)
        .await?
        .ok_or(ApiError::NotFound)
}

/// Inserts a size reply, or updates it when `id` is given; its pairs are
/// replaced.
/// (None, { items: [F XS, M S] }) -> new id, two items
async fn save_sizes(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    id: Option<i32>,
    s: &SizeReply,
) -> ApiResult<i32> {
    let sql = if id.is_some() {
        "UPDATE size_reply SET submitted_at = $2::TIMESTAMP, email = $3, filled_by = $4
          WHERE id = $1 RETURNING id"
    } else {
        "INSERT INTO size_reply (submitted_at, email, filled_by)
         SELECT $2::TIMESTAMP, $3, $4 WHERE $1::INT IS NULL RETURNING id"
    };
    let saved: i32 = sqlx::query_scalar(sql)
        .bind(id)
        .bind(&s.submitted_at)
        .bind(&s.email)
        .bind(&s.filled_by)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(ApiError::NotFound)?;
    sqlx::query("DELETE FROM size_reply_item WHERE reply_id = $1")
        .bind(saved)
        .execute(&mut **tx)
        .await?;
    let sexes: Vec<Option<String>> = s.items.iter().map(|i| i.sex.clone()).collect();
    let sizes: Vec<Option<String>> = s.items.iter().map(|i| i.size.clone()).collect();
    sqlx::query(
        "INSERT INTO size_reply_item (reply_id, position, sex, size)
         SELECT $1, i.n, i.sex, i.size
           FROM unnest($2::TEXT[], $3::TEXT[]) WITH ORDINALITY AS i (sex, size, n)",
    )
    .bind(saved)
    .bind(&sexes)
    .bind(&sizes)
    .execute(&mut **tx)
    .await?;
    Ok(saved)
}

// ---------------------------------------------------------------- cleaning

/// Trims a field and caps its length; blank is none.
/// Some("  O+ ") -> Some("O+")
fn tidy(text: Option<&str>) -> Option<String> {
    super::input::optional_text(text).map(|t| t.chars().take(MAX_CELL).collect())
}

/// Checks a "YYYY-MM-DD" date, or "YYYY-MM-DD HH:MM" when `with_time`.
/// ("2010-02-12", false) -> Ok, ("12/02/2010", false) -> Err
fn check_date(text: Option<&str>, with_time: bool, what: &str) -> ApiResult<Option<String>> {
    let Some(t) = tidy(text) else {
        return Ok(None);
    };
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let (date, time) = match t.split_once(' ') {
        Some((d, tm)) if with_time => (d, Some(tm)),
        Some(_) => ("", None),
        None => (t.as_str(), None),
    };
    let parts: Vec<&str> = date.split('-').collect();
    let date_ok = parts.len() == 3
        && digits(parts[0], 4)
        && digits(parts[1], 2)
        && digits(parts[2], 2)
        && matches!(parts[1].parse::<u8>(), Ok(1..=12))
        && matches!(parts[2].parse::<u8>(), Ok(1..=31));
    let time_ok = time.is_none_or(|tm| {
        tm.split_once(':')
            .is_some_and(|(h, m)| digits(h, 2) && digits(m, 2) && h < "24" && m < "60")
    });
    if date_ok && time_ok {
        Ok(Some(t))
    } else {
        Err(ApiError::BadRequest(format!(
            "{what}: use el formato AAAA-MM-DD{}",
            if with_time { " HH:MM" } else { "" }
        )))
    }
}

/// Trims every field of a form from the panel and checks the name and dates.
/// { first_name: " Ana ", birth_date: "2010-02-12" } -> Ok({ first_name: "Ana", .. })
fn clean_form(r: &Registration) -> ApiResult<Registration> {
    let t = |v: &Option<String>| tidy(v.as_deref());
    Ok(Registration {
        id: r.id,
        participant_id: None,
        number: r.number,
        submitted_at: check_date(r.submitted_at.as_deref(), true, "La fecha del formulario")?,
        email: t(&r.email),
        filled_by: t(&r.filled_by),
        first_name: super::input::required_name(&r.first_name, 200, "El nombre")?,
        last_name: t(&r.last_name),
        sex: t(&r.sex),
        doc_type: t(&r.doc_type),
        doc_number: t(&r.doc_number),
        birthplace: t(&r.birthplace),
        birth_date: check_date(r.birth_date.as_deref(), false, "La fecha de nacimiento")?,
        age: check_age(r.age)?,
        address: t(&r.address),
        phone: t(&r.phone),
        shirt_size: t(&r.shirt_size),
        health_insurance: t(&r.health_insurance),
        blood_type: t(&r.blood_type),
        allergies: t(&r.allergies),
        medication: t(&r.medication),
        church: t(&r.church),
        pastor: t(&r.pastor),
        youth_leader: t(&r.youth_leader),
        accepts_rules: t(&r.accepts_rules),
        guardian_name: t(&r.guardian_name),
        guardian_doc_type: t(&r.guardian_doc_type),
        guardian_doc_number: t(&r.guardian_doc_number),
        guardian_authorizes: t(&r.guardian_authorizes),
        guardian_doc_photo: t(&r.guardian_doc_photo),
    })
}

/// Trims every field of a permit from the panel and checks the name.
/// { first_name: " Ana ", status: " done " } -> Ok({ first_name: "Ana", status: "done" })
fn clean_permit(p: &GuardianPermit) -> ApiResult<GuardianPermit> {
    let t = |v: &Option<String>| tidy(v.as_deref());
    Ok(GuardianPermit {
        id: p.id,
        participant_id: None,
        number: p.number,
        first_name: super::input::required_name(&p.first_name, 200, "El nombre")?,
        last_name: t(&p.last_name),
        age: check_age(p.age)?,
        church: t(&p.church),
        pastor: t(&p.pastor),
        leader: t(&p.leader),
        conditions: t(&p.conditions),
        guardian_name: t(&p.guardian_name),
        guardian_doc_type: t(&p.guardian_doc_type),
        guardian_doc_number: t(&p.guardian_doc_number),
        authorizes: t(&p.authorizes),
        status: t(&p.status),
    })
}

/// Trims a size reply from the panel; blank pairs are dropped.
/// { items: [F XS, (blank)] } -> Ok({ items: [F XS] })
fn clean_sizes(s: &SizeReply) -> ApiResult<SizeReply> {
    let items: Vec<SizeItem> = s
        .items
        .iter()
        .map(|i| SizeItem {
            sex: tidy(i.sex.as_deref()),
            size: tidy(i.size.as_deref()),
        })
        .filter(|i| i.sex.is_some() || i.size.is_some())
        .collect();
    if items.len() > MAX_ITEMS {
        return Err(ApiError::BadRequest(format!(
            "Una respuesta admite hasta {MAX_ITEMS} tallas"
        )));
    }
    Ok(SizeReply {
        id: s.id,
        submitted_at: check_date(s.submitted_at.as_deref(), true, "La fecha")?,
        email: tidy(s.email.as_deref()),
        filled_by: tidy(s.filled_by.as_deref()),
        items,
    })
}

/// Checks an age.
/// Some(15) -> Ok(Some(15)), Some(-1) -> Err
fn check_age(age: Option<i32>) -> ApiResult<Option<i32>> {
    match age {
        Some(a) if !(0..=120).contains(&a) => {
            Err(ApiError::BadRequest("La edad no es válida".to_owned()))
        }
        other => Ok(other),
    }
}

// ----------------------------------------------------------------- upload

/// Replaces everything with the uploaded workbook.
/// POST /v1/registrations/import "LAST V ….xlsx" -> { registrations: 143, linked: 143, .. }
// Read every sheet, then write them all in one transaction, in order.
#[allow(clippy::too_many_lines)]
pub async fn import(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(req): Msgpack<ImportRequest>,
) -> ApiResult<Msgpack<RegistrationImportResponse>> {
    user.require_admin()?;
    let workbook = Workbook::read(&req.bytes).map_err(ApiError::BadRequest)?;
    let mut notes = Vec::new();

    let forms = workbook
        .sheet("respuestas de formulario 1")
        .ok_or_else(|| {
            ApiError::BadRequest(format!(
                "El archivo no tiene la hoja «Respuestas de formulario 1». Hojas: {}",
                workbook.names.join(", ")
            ))
        })
        .and_then(|t| read_forms(t).map_err(ApiError::BadRequest))?;
    let mut missing = |label: &str| {
        notes.push(format!("No se encontró la hoja «{label}»; queda vacía"));
    };
    let permits = workbook
        .sheet("doc")
        .map(read_permits)
        .transpose()
        .map_err(ApiError::BadRequest)?;
    if permits.is_none() {
        missing("doc");
    }
    let permits = permits.unwrap_or_default();
    let withdrawn = workbook.sheet("names not going").map(read_names);
    let staff = workbook.sheet("games").map(read_names);
    let sizes = workbook.sheet("sizes").map(read_sizes);
    if withdrawn.is_none() {
        missing("Names not going");
    }
    if staff.is_none() {
        missing("Games");
    }
    if sizes.is_none() {
        missing("Sizes");
    }
    let (withdrawn, staff, sizes) = (
        withdrawn.unwrap_or_default(),
        staff.unwrap_or_default(),
        sizes.unwrap_or_default(),
    );

    let people = People::load(&state.db).await?;
    let mut tx = state.db.begin().await?;
    // The «Games» sheet has names only: roles and zones set on the page stay
    // with whoever is still on the list.
    let staff_before: HashMap<String, (Vec<String>, Option<i32>)> =
        sqlx::query("SELECT name, roles, zone FROM staff_name")
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .map(|r| (normalize(r.get("name")), (r.get("roles"), r.get("zone"))))
            .collect();
    for sql in CLEAR_ALL {
        sqlx::query(sql).execute(&mut *tx).await?;
    }

    let mut linked = 0;
    let mut linked_ids = HashSet::new();
    for f in &forms {
        let name = format!(
            "{} {}",
            f.first_name,
            f.last_name.as_deref().unwrap_or_default()
        );
        let mut participant = people.find(&f.first_name, f.last_name.as_deref());
        if let Some(id) = participant
            && !linked_ids.insert(id)
        {
            notes.push(format!(
                "{name} aparece más de una vez en el formulario; solo la primera queda vinculada"
            ));
            participant = None;
        }
        if participant.is_some() {
            linked += 1;
        } else {
            notes.push(format!("Formulario sin participante: {name}"));
        }
        save_form(&mut *tx, None, f, participant).await?;
    }
    for p in &permits {
        let participant = people.find(&p.first_name, p.last_name.as_deref());
        if participant.is_none() {
            notes.push(format!(
                "Permiso sin participante: {} {}",
                p.first_name,
                p.last_name.as_deref().unwrap_or_default()
            ));
        }
        save_permit(&mut *tx, None, p, participant).await?;
    }
    sqlx::query("INSERT INTO withdrawn_person (name) SELECT unnest($1::TEXT[])")
        .bind(&withdrawn)
        .execute(&mut *tx)
        .await?;
    for name in &staff {
        let (roles, zone) = staff_before
            .get(&normalize(name))
            .cloned()
            .unwrap_or_default();
        sqlx::query("INSERT INTO staff_name (name, roles, zone) VALUES ($1, $2, $3)")
            .bind(name)
            .bind(roles)
            .bind(zone)
            .execute(&mut *tx)
            .await?;
    }
    for s in &sizes {
        save_sizes(&mut tx, None, s).await?;
    }

    let count = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
    super::audit::record(
        &mut *tx,
        user.id,
        "import_registrations",
        "registration",
        None,
        Some(serde_json::json!({ "file": req.file_name, "rows": count(forms.len()) })),
    )
    .await?;
    tx.commit().await?;

    Ok(Msgpack(RegistrationImportResponse {
        registrations: count(forms.len()),
        linked,
        permits: count(permits.len()),
        withdrawn: count(withdrawn.len()),
        staff: count(staff.len()),
        size_replies: count(sizes.len()),
        notes,
    }))
}

// ---------------------------------------------------------------- matching

/// Participants by normalized name, for linking uploaded rows.
struct People {
    by_name: HashMap<String, Option<i32>>,
    by_first: HashMap<String, Option<i32>>,
}

impl People {
    /// Loads participant names.
    /// () -> People { "ana|gomez": Some(4), .. }
    async fn load(db: &sqlx::PgPool) -> ApiResult<Self> {
        let rows = sqlx::query("SELECT id, first_name, last_name FROM participant")
            .fetch_all(db)
            .await?;
        let mut by_name = HashMap::new();
        let mut by_first = HashMap::new();
        for r in rows {
            let id: i32 = r.get("id");
            let first = normalize(r.get("first_name"));
            let key = format!("{first}|{}", normalize(r.get("last_name")));
            // Two people with one name link neither: `None` marks the clash.
            by_name
                .entry(key)
                .and_modify(|e| *e = None)
                .or_insert(Some(id));
            by_first
                .entry(first)
                .and_modify(|e| *e = None)
                .or_insert(Some(id));
        }
        Ok(Self { by_name, by_first })
    }

    /// Finds the one participant with this name. A row with no surname
    /// matches by first name alone, if only one participant has it.
    /// ("ANA ", Some("Gómez")) -> Some(4)
    fn find(&self, first: &str, last: Option<&str>) -> Option<i32> {
        let first = normalize(first);
        if first.is_empty() {
            return None;
        }
        match last.map(normalize).filter(|l| !l.is_empty()) {
            Some(last) => self
                .by_name
                .get(&format!("{first}|{last}"))
                .copied()
                .flatten(),
            None => self.by_first.get(&first).copied().flatten(),
        }
    }
}

/// Normalizes for comparing: lower case, no accents, single spaces, no
/// leading "¿".
/// "  ¿Número  de Documento " -> "numero de documento"
fn normalize(text: &str) -> String {
    text.trim_start_matches(['¿', ' '])
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' => 'a',
            'é' | 'è' | 'ë' => 'e',
            'í' | 'ì' | 'ï' => 'i',
            'ó' | 'ò' | 'ö' => 'o',
            'ú' | 'ù' | 'ü' => 'u',
            'ñ' => 'n',
            other => other,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// ----------------------------------------------------------------- parsing

/// The workbook's sheets, by normalized name.
struct Workbook {
    names: Vec<String>,
    sheets: HashMap<String, Vec<Vec<Data>>>,
}

impl Workbook {
    /// Reads every sheet.
    /// [xlsx bytes] -> Workbook { "doc": [[..], ..], .. }
    fn read(bytes: &[u8]) -> Result<Self, String> {
        let mut book: Xlsx<_> = Xlsx::new(Cursor::new(bytes.to_vec()))
            .map_err(|_| "El archivo de Excel no se pudo abrir".to_owned())?;
        let names = book.sheet_names();
        let mut sheets = HashMap::new();
        for name in &names {
            let range = book
                .worksheet_range(name)
                .map_err(|_| format!("La hoja «{name}» no se pudo leer"))?;
            let rows: Vec<Vec<Data>> = range.rows().map(<[Data]>::to_vec).collect();
            if rows.len() > MAX_ROWS {
                return Err(format!("La hoja «{name}» tiene más de {MAX_ROWS} filas"));
            }
            sheets.insert(normalize(name), rows);
        }
        Ok(Self { names, sheets })
    }

    /// Finds a sheet by its normalized name.
    /// "doc" -> Some([[..], ..])
    fn sheet(&self, name: &str) -> Option<&[Vec<Data>]> {
        self.sheets.get(name).map(Vec::as_slice)
    }
}

/// Column positions found from the heading row.
struct Columns<'a> {
    heads: Vec<String>,
    row: &'a [Data],
}

impl Columns<'_> {
    /// Normalizes headings.
    /// `["Nombres", "Edad"]` -> `Columns { heads: ["nombres", "edad"] }`
    fn new(header: &[Data]) -> Columns<'static> {
        Columns {
            heads: header
                .iter()
                .map(|c| normalize(&cell_text(c).unwrap_or_default()))
                .collect(),
            row: &[],
        }
    }

    /// Points at a data row.
    /// row 2 -> Columns over row 2
    fn at<'r>(&self, row: &'r [Data]) -> Columns<'r> {
        Columns {
            heads: self.heads.clone(),
            row,
        }
    }

    /// Position of the `skip`-th heading that starts with `prefix` as whole
    /// words. "talla de camisa" finds "talla de camisa:", "num" finds nothing
    /// in "numero".
    /// ("numero de documento", 1) -> the second one
    fn find(&self, prefix: &str, skip: usize) -> Option<usize> {
        self.heads
            .iter()
            .enumerate()
            .filter(|(_, h)| {
                h.strip_prefix(prefix)
                    .is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphanumeric()))
            })
            .nth(skip)
            .map(|(i, _)| i)
    }

    /// The cell under the `skip`-th heading starting with `prefix`.
    /// ("numero de documento", 1) -> the guardian's number
    fn cell(&self, prefix: &str, skip: usize) -> Option<&Data> {
        self.find(prefix, skip).and_then(|i| self.row.get(i))
    }

    /// The cell under a heading, as text.
    /// "nombres" -> Some("Ana")
    fn text(&self, prefix: &str) -> Option<String> {
        self.cell(prefix, 0).and_then(cell_text)
    }

    /// The cell under a heading, as "YYYY-MM-DD" or "YYYY-MM-DD HH:MM".
    /// ("fecha de nacimiento", false) -> Some("2010-02-12")
    fn date(&self, prefix: &str, with_time: bool) -> Option<String> {
        self.cell(prefix, 0)
            .and_then(cell_serial)
            .map(|s| serial_to_text(s, with_time))
    }

    /// The cell under a heading, as a whole number.
    /// "edad" -> Some(15)
    fn int(&self, prefix: &str) -> Option<i32> {
        self.text(prefix)
            .and_then(|t| t.split('.').next().and_then(|w| w.trim().parse().ok()))
    }
}

/// Reads the registration form sheet.
/// `[["Marca temporal", "Nombres", ..], [.., "Ana", ..]]` -> `[Registration { first_name: "Ana" }]`
fn read_forms(table: &[Vec<Data>]) -> Result<Vec<Registration>, String> {
    let Some((header, rows)) = table.split_first() else {
        return Ok(Vec::new());
    };
    let cols = Columns::new(header);
    if cols.find("nombres", 0).is_none() {
        return Err(
            "La hoja «Respuestas de formulario 1» debe tener la columna «Nombres»".to_owned(),
        );
    }
    Ok(rows
        .iter()
        .map(|row| {
            let c = cols.at(row);
            Registration {
                submitted_at: c.date("marca temporal", true),
                email: c.text("direccion de correo"),
                filled_by: c.text("quien esta diligenciado"),
                first_name: c.text("nombres").unwrap_or_default(),
                last_name: c.text("apellidos"),
                sex: c.text("sexo"),
                doc_type: c.text("tipo de documento"),
                doc_number: c.cell("numero de documento", 0).and_then(cell_text),
                birthplace: c.text("lugar de nacimiento"),
                birth_date: c.date("fecha de nacimiento", false),
                age: c.int("edad").filter(|a| (0..=120).contains(a)),
                address: c
                    .text("direccion de recidencia")
                    .or_else(|| c.text("direccion de residencia")),
                phone: c.text("telefono"),
                shirt_size: c.text("talla de camisa"),
                health_insurance: c.text("eps o ars"),
                blood_type: c.text("tipo de sangre"),
                allergies: c.text("es alergico"),
                medication: c.text("consume algun medicamento"),
                church: c.text("iglesia donde se congrega"),
                pastor: c.text("nombre del pastor"),
                youth_leader: c.text("nombre del lider de jovenes"),
                accepts_rules: c.text("el asistente se hace responsable"),
                guardian_name: c.text("nombre del representante legal"),
                guardian_doc_type: c.text("tipo documento"),
                guardian_doc_number: c.cell("numero de documento", 1).and_then(cell_text),
                guardian_authorizes: c.text("yo, identificado"),
                guardian_doc_photo: c.text("porfavor toma una foto"),
                ..Registration::default()
            }
        })
        .filter(|f| !f.first_name.is_empty())
        .collect())
}

/// Reads the guardian permit sheet. The status column has no heading in
/// the workbook: it is the one right after «Autoriza?», unless a column is
/// headed «Estado».
/// `[["Nombre", .., "Autoriza?", ""], ["Ana", .., "Autorizo", "done"]]` -> `[GuardianPermit { status: "done" }]`
fn read_permits(table: &[Vec<Data>]) -> Result<Vec<GuardianPermit>, String> {
    let Some((header, rows)) = table.split_first() else {
        return Ok(Vec::new());
    };
    let cols = Columns::new(header);
    if cols.find("nombre", 0).is_none() {
        return Err("La hoja «doc» debe tener la columna «Nombre»".to_owned());
    }
    let status_col = cols
        .find("estado", 0)
        .or_else(|| cols.find("autoriza?", 0).map(|i| i + 1));
    Ok(rows
        .iter()
        .map(|row| {
            let c = cols.at(row);
            GuardianPermit {
                first_name: c.text("nombre").unwrap_or_default(),
                last_name: c.text("apellido"),
                age: c.int("edad").filter(|a| (0..=120).contains(a)),
                church: c.text("iglesia"),
                pastor: c.text("pastor"),
                leader: c.text("lider"),
                conditions: c.text("condiciones"),
                guardian_name: c.text("acudiente"),
                guardian_doc_type: c.text("tipo de doc"),
                guardian_doc_number: c.text("doc"),
                authorizes: c.text("autoriza?"),
                status: status_col.and_then(|i| row.get(i)).and_then(cell_text),
                ..GuardianPermit::default()
            }
        })
        .filter(|p| !p.first_name.is_empty())
        .collect())
}

/// Reads a one-column list of names. A first cell that is a heading
/// («ELIMINADOS», «Nombre», «Staff») is skipped.
/// `[["ELIMINADOS"], ["Ana Gómez"]]` -> `["Ana Gómez"]`
fn read_names(table: &[Vec<Data>]) -> Vec<String> {
    const HEADINGS: [&str; 5] = ["eliminados", "nombre", "nombres", "staff", "games"];
    table
        .iter()
        .enumerate()
        .filter_map(|(i, row)| {
            let name = row.first().and_then(cell_text)?;
            (i > 0 || !HEADINGS.contains(&normalize(&name).as_str())).then_some(name)
        })
        .collect()
}

/// Reads the size sheet: the time stamp, e-mail and who filled it in, then
/// sex/size pairs from the «Sexo» column on.
/// `[[.., "Sexo", "Talla", ..], [.., "Femenino", "XS", "Masculino", "S"]]` -> `[SizeReply { items: [F XS, M S] }]`
fn read_sizes(table: &[Vec<Data>]) -> Vec<SizeReply> {
    let Some((header, rows)) = table.split_first() else {
        return Vec::new();
    };
    let cols = Columns::new(header);
    let first_pair = cols.find("sexo", 0).unwrap_or(3);
    rows.iter()
        .map(|row| {
            let c = cols.at(row);
            let items = row
                .get(first_pair..)
                .unwrap_or_default()
                .chunks(2)
                .map(|pair| SizeItem {
                    sex: pair.first().and_then(cell_text),
                    size: pair.get(1).and_then(cell_text),
                })
                .filter(|i| i.sex.is_some() || i.size.is_some())
                .take(MAX_ITEMS)
                .collect();
            SizeReply {
                id: 0,
                submitted_at: c.date("marca temporal", true),
                email: c.text("direccion de correo"),
                filled_by: c.text("quien esta diligenciado"),
                items,
            }
        })
        .filter(|s| s.submitted_at.is_some() || s.email.is_some() || !s.items.is_empty())
        .collect()
}

/// A cell as trimmed text; blank is none. Whole numbers lose their ".0",
/// so a document number reads as it was typed.
/// Float(1092354768.0) -> Some("1092354768")
fn cell_text(cell: &Data) -> Option<String> {
    let text = match cell {
        Data::Empty | Data::Error(_) => return None,
        Data::String(s) => s.trim().to_owned(),
        #[allow(clippy::cast_possible_truncation)]
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", *f as i64),
        Data::DateTime(d) => serial_to_text(d.as_f64(), true),
        other => other.to_string().trim().to_owned(),
    };
    (!text.is_empty()).then(|| text.chars().take(MAX_CELL).collect())
}

/// A cell as an Excel day number: a real date, or a plain number typed in
/// a date column. Text is not guessed at.
/// DateTime(40850.0) -> Some(40850.0)
fn cell_serial(cell: &Data) -> Option<f64> {
    let serial = match cell {
        Data::DateTime(d) => d.as_f64(),
        Data::Float(f) => *f,
        #[allow(clippy::cast_precision_loss)]
        Data::Int(i) => *i as f64,
        _ => return None,
    };
    // 1900-01-01 to 2099-12-31.
    (1.0..73_051.0).contains(&serial).then_some(serial)
}

/// Turns an Excel day number into "YYYY-MM-DD", or "YYYY-MM-DD HH:MM".
/// Days are counted from 1899-12-30, as Excel does past February 1900.
/// (40850.5, true) -> "2011-11-03 12:00"
fn serial_to_text(serial: f64, with_time: bool) -> String {
    #[allow(clippy::cast_possible_truncation)]
    let mut days = serial.floor() as i64;
    #[allow(clippy::cast_possible_truncation)]
    let mut minutes = ((serial - serial.floor()) * 1440.0).round() as i64;
    if minutes >= 1440 {
        days += 1;
        minutes = 0;
    }
    // Days from 1970-01-01, then Howard Hinnant's civil-from-days.
    let z = days - 25_569 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    if with_time {
        format!(
            "{year:04}-{month:02}-{day:02} {:02}:{:02}",
            minutes / 60,
            minutes % 60
        )
    } else {
        format!("{year:04}-{month:02}-{day:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_row(cells: &[&str]) -> Vec<Data> {
        cells.iter().map(|c| Data::String((*c).into())).collect()
    }

    #[test]
    fn excel_day_numbers_become_dates() {
        assert_eq!(serial_to_text(40850.0, false), "2011-11-03");
        assert_eq!(serial_to_text(25569.0, false), "1970-01-01");
        assert_eq!(serial_to_text(46317.5, true), "2026-10-22 12:00");
        assert_eq!(serial_to_text(36586.0, false), "2000-03-01");
    }

    #[test]
    fn headings_match_whole_words_ignoring_case_accents_and_the_question_mark() {
        assert_eq!(
            normalize("  ¿Quien está  diligenciado"),
            "quien esta diligenciado"
        );
        let cols = Columns::new(&text_row(&["Número de documento", "Número de documento 2"]));
        assert_eq!(cols.find("numero de documento", 0), Some(0));
        assert_eq!(cols.find("numero de documento", 1), Some(1));
        assert_eq!(cols.find("num", 0), None, "whole words, not part of one");
        let sizes = Columns::new(&text_row(&["Talla de camisa:"]));
        assert_eq!(
            sizes.find("talla de camisa", 0),
            Some(0),
            "punctuation ends a word"
        );
    }

    #[test]
    fn a_heading_row_on_a_name_list_is_skipped() {
        let rows = vec![
            text_row(&["ELIMINADOS"]),
            text_row(&[" Ana Gómez "]),
            vec![Data::Empty],
        ];
        assert_eq!(read_names(&rows), vec!["Ana Gómez"]);
        assert_eq!(
            read_names(&[text_row(&["Juan David"])]),
            vec!["Juan David"],
            "no heading to skip"
        );
    }

    #[test]
    fn the_permit_status_is_the_unheaded_column_after_autoriza() {
        let rows = vec![
            text_row(&["Nombre", "Apellido", "Autoriza?", ""]),
            text_row(&["Ana", "Gómez", "Autorizo", "done"]),
        ];
        let permits = read_permits(&rows).unwrap();
        assert_eq!(permits[0].status.as_deref(), Some("done"));
        assert_eq!(permits[0].authorizes.as_deref(), Some("Autorizo"));
    }

    #[test]
    fn size_pairs_are_read_from_the_sex_column_on() {
        let header = text_row(&[
            "Marca temporal",
            "Dirección de correo electrónico",
            "¿Quien está diligenciado?",
            "Sexo",
            "Talla de camisa:",
            "Column1",
            "Column2",
            "Column3",
        ]);
        let row = vec![
            Data::Float(46317.5),
            Data::String("a@b.co".into()),
            Data::String("El pastor".into()),
            Data::String("Femenino".into()),
            Data::String("XS".into()),
            Data::String("Masculino".into()),
            Data::String("S".into()),
            Data::Empty,
        ];
        let replies = read_sizes(&[header, row]);
        assert_eq!(replies[0].items.len(), 2);
        assert_eq!(replies[0].items[1].size.as_deref(), Some("S"));
        assert_eq!(replies[0].submitted_at.as_deref(), Some("2026-10-22 12:00"));
    }

    #[test]
    fn staff_roles_are_known_ordered_and_once() {
        let roles =
            |r: &[&str]| staff_roles(&r.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        assert_eq!(
            roles(&["Líder", " pastor ", "Líder"]).unwrap(),
            vec!["Pastor", "Líder"],
            "STAFF_ROLES order, each once, any case or accents"
        );
        assert!(roles(&["Jefe"]).is_err());
        assert_eq!(
            roles(&["Staff", "ingenieria de sonido", "Departamento TI"]).unwrap(),
            vec!["Departamento TI", "Ingeniería de Sonido", "Staff"],
            "written without the accent still matches"
        );
        assert!(roles(&[]).unwrap().is_empty());
    }

    #[test]
    fn dates_from_the_panel_are_checked() {
        assert_eq!(
            check_date(Some(" 2010-02-12 "), false, "x")
                .unwrap()
                .as_deref(),
            Some("2010-02-12")
        );
        assert!(check_date(Some("12/02/2010"), false, "x").is_err());
        assert!(check_date(Some("2010-13-01"), false, "x").is_err());
        assert!(check_date(Some("2026-10-22 08:31"), true, "x").is_ok());
        assert!(check_date(Some("2026-10-22 25:00"), true, "x").is_err());
        assert!(check_date(Some("2026-10-22 08:31"), false, "x").is_err());
        assert_eq!(check_date(Some("  "), false, "x").unwrap(), None);
    }
}
