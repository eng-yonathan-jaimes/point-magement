//! Importing participants from a CSV or Excel (.xlsx) file.
//!
//! The first row holds the column names, in Spanish, in any order and with or
//! without accents:
//!
//! | Column | Required |
//! | --- | --- |
//! | `número` | no; the next free number is given when empty |
//! | `nombre` | yes |
//! | `apellido` | yes |
//! | `edad` | no |
//! | `iglesia` | no; created if it does not exist yet |
//!
//! An import is all or nothing. If any row is wrong, nothing is saved and
//! every problem comes back with its row number, so the organiser fixes the
//! file once and imports again.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use axum::extract::State;
use calamine::{Data, Reader, Xlsx};
use pm_core::wire::{ImportRequest, ImportResponse, ParticipantInput, Permission};

use super::participants::{Clean, insert, validate};
use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::msgpack::Msgpack;

/// Most rows accepted in one file.
const MAX_ROWS: usize = 5_000;

/// One data row, as read.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Row {
    /// Spreadsheet row number, counting the header as row 1.
    line: usize,
    number: String,
    first_name: String,
    last_name: String,
    age: String,
    church: String,
}

/// Imports participant file.
/// participants.xlsx (120 rows) -> ImportResponse { imported: 120 }
pub async fn import(
    State(state): State<AppState>,
    user: AuthUser,
    Msgpack(req): Msgpack<ImportRequest>,
) -> ApiResult<Msgpack<ImportResponse>> {
    user.require(Permission::RegisterParticipants)?;

    let rows = parse(&req.file_name, &req.bytes).map_err(ApiError::BadRequest)?;
    let existing: HashSet<i32> = sqlx::query_scalar("SELECT participant_number FROM participant")
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .collect();

    let checked = check(&rows, &existing);
    let errors: Vec<String> = checked
        .iter()
        .filter_map(|r| r.as_ref().err().cloned())
        .collect();
    if !errors.is_empty() {
        return Ok(Msgpack(ImportResponse {
            imported: 0,
            errors,
        }));
    }

    let mut tx = state.db.begin().await?;
    let mut churches: HashMap<String, i32> = HashMap::new();
    let mut imported = 0;

    for good in checked.into_iter().flatten() {
        let church_id = match &good.church {
            None => None,
            Some(name) => Some(church_id(&mut tx, &mut churches, name).await?),
        };
        insert(
            &mut tx,
            &good.clean,
            good.number,
            good.age,
            church_id,
            user.id,
        )
        .await?;
        imported += 1;
    }

    sqlx::query(
        "INSERT INTO audit_log (user_id, action, entity, detail)
         VALUES ($1, 'import_participants', 'participant',
                 jsonb_build_object('file', $2::TEXT, 'rows', $3::INT))",
    )
    .bind(user.id)
    .bind(&req.file_name)
    .bind(imported)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(Msgpack(ImportResponse {
        imported,
        errors: Vec::new(),
    }))
}

/// A row that passed every check.
struct Good {
    clean: Clean,
    number: Option<i32>,
    age: Option<i32>,
    church: Option<String>,
}

/// Validates all rows.
/// [row 2 number 17, row 3 number 17] -> [Ok, Err("Fila 3: ...")]
fn check(rows: &[Row], existing: &HashSet<i32>) -> Vec<Result<Good, String>> {
    let mut seen: HashMap<i32, usize> = HashMap::new();
    rows.iter()
        .map(|r| {
            let at = |msg: &str| format!("Fila {}: {msg}", r.line);

            let number = match r.number.trim() {
                "" => None,
                text => match parse_int(text) {
                    Some(n) if n > 0 => Some(n),
                    _ => return Err(at(&format!("el número {text:?} no es válido"))),
                },
            };
            if let Some(n) = number {
                if existing.contains(&n) {
                    return Err(at(&format!("el número {n} ya está registrado")));
                }
                if let Some(first) = seen.insert(n, r.line) {
                    return Err(at(&format!(
                        "el número {n} se repite (también en la fila {first})"
                    )));
                }
            }

            let age = match r.age.trim() {
                "" => None,
                text => match parse_int(text) {
                    Some(a) => Some(a),
                    None => return Err(at(&format!("la edad {text:?} no es válida"))),
                },
            };

            let input = ParticipantInput {
                number,
                first_name: r.first_name.clone(),
                last_name: r.last_name.clone(),
                age,
                church_id: None,
                active: true,
            };
            let clean = validate(&input).map_err(|e| at(&lowercase_first(&e.to_string())))?;

            let church = Some(r.church.trim().to_owned()).filter(|c| !c.is_empty());
            Ok(Good {
                clean,
                number,
                age,
                church,
            })
        })
        .collect()
}

/// Finds or creates church.
/// "central" -> 5 (existing "Central")
async fn church_id(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    cache: &mut HashMap<String, i32>,
    name: &str,
) -> ApiResult<i32> {
    let key = normalize(name);
    if let Some(&id) = cache.get(&key) {
        return Ok(id);
    }
    let found: Option<i32> = sqlx::query_scalar(
        "SELECT id FROM church WHERE lower(name) = lower($1) ORDER BY id LIMIT 1",
    )
    .bind(name)
    .fetch_optional(&mut **tx)
    .await?;
    let id = match found {
        Some(id) => id,
        None => {
            sqlx::query_scalar("INSERT INTO church (name) VALUES ($1) RETURNING id")
                .bind(name)
                .fetch_one(&mut **tx)
                .await?
        }
    };
    cache.insert(key, id);
    Ok(id)
}

// ----------------------------------------------------------------- parsing

/// Parses uploaded file.
/// ("list.csv", [bytes]) -> [Row { number: 17, .. }]
fn parse(file_name: &str, bytes: &[u8]) -> Result<Vec<Row>, String> {
    let extension = std::path::Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let table = match extension.as_deref() {
        Some("xlsx") => read_xlsx(bytes)?,
        Some("csv" | "txt") => read_csv(bytes)?,
        _ => return Err("El archivo debe ser .csv o .xlsx".to_owned()),
    };
    rows_from_table(&table)
}

/// Reads CSV table.
/// `"a,b\n1,2"` -> `[["a","b"], ["1","2"]]`
fn read_csv(bytes: &[u8]) -> Result<Vec<Vec<String>>, String> {
    // Excel on Spanish-language Windows saves CSV as Windows-1252 with
    // semicolons. Accept that as well as UTF-8 with commas.
    let text = match std::str::from_utf8(bytes) {
        Ok(t) => t.trim_start_matches('\u{feff}').to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    };
    let first_line = text.lines().next().unwrap_or_default();
    let delimiter = if first_line.matches(';').count() > first_line.matches(',').count() {
        b';'
    } else {
        b','
    };

    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());

    let mut table = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|e| format!("El CSV no se pudo leer: {e}"))?;
        table.push(record.iter().map(str::to_owned).collect());
    }
    Ok(table)
}

/// Reads XLSX table.
/// [xlsx bytes] -> [["Nombre", ..], ["Ana", ..]]
fn read_xlsx(bytes: &[u8]) -> Result<Vec<Vec<String>>, String> {
    let mut book: Xlsx<_> = Xlsx::new(Cursor::new(bytes.to_vec()))
        .map_err(|_| "El archivo de Excel no se pudo abrir".to_owned())?;
    let range = book
        .worksheet_range_at(0)
        .ok_or_else(|| "El archivo de Excel no tiene hojas".to_owned())?
        .map_err(|_| "La primera hoja no se pudo leer".to_owned())?;

    Ok(range
        .rows()
        .map(|row| {
            row.iter()
                .map(|cell| match cell {
                    Data::Empty => String::new(),
                    // Whole numbers come back as floats from Excel.
                    #[allow(clippy::cast_possible_truncation)]
                    Data::Float(f) if f.fract() == 0.0 => format!("{}", *f as i64),
                    other => other.to_string(),
                })
                .collect()
        })
        .collect())
}

/// Maps header columns.
/// `[["Nombre"], ["Ana"]]` -> `[Row { first_name: "Ana", .. }]`
fn rows_from_table(table: &[Vec<String>]) -> Result<Vec<Row>, String> {
    let Some((header, data)) = table.split_first() else {
        return Err("El archivo está vacío".to_owned());
    };

    let find = |names: &[&str]| {
        header
            .iter()
            .position(|h| names.contains(&normalize(h).as_str()))
    };
    let number = find(&["numero", "no", "nro", "#", "n°", "no."]);
    let first = find(&["nombre", "nombres"]);
    let last = find(&["apellido", "apellidos"]);
    let age = find(&["edad"]);
    let church = find(&["iglesia"]);

    let (Some(first), Some(last)) = (first, last) else {
        return Err("La primera fila debe tener las columnas \"nombre\" y \"apellido\"".to_owned());
    };

    let rows: Vec<Row> = data
        .iter()
        .enumerate()
        .filter(|(_, cells)| cells.iter().any(|c| !c.trim().is_empty()))
        .map(|(i, cells)| {
            let get = |col: Option<usize>| {
                col.and_then(|c| cells.get(c))
                    .map(|s| s.trim().to_owned())
                    .unwrap_or_default()
            };
            Row {
                line: i + 2,
                number: get(number),
                first_name: get(Some(first)),
                last_name: get(Some(last)),
                age: get(age),
                church: get(church),
            }
        })
        .collect();

    if rows.is_empty() {
        return Err("El archivo no tiene participantes".to_owned());
    }
    if rows.len() > MAX_ROWS {
        return Err(format!("Máximo {MAX_ROWS} participantes por archivo"));
    }
    Ok(rows)
}

/// Normalizes header text.
/// "  Número " -> "numero"
fn normalize(text: &str) -> String {
    text.trim()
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
        .collect()
}

/// Parses whole number.
/// "12.0" -> Some(12)
fn parse_int(text: &str) -> Option<i32> {
    let t = text.trim();
    t.parse::<i32>().ok().or_else(|| {
        t.strip_suffix(".0")
            .or_else(|| t.strip_suffix(",0"))
            .and_then(|w| w.parse().ok())
    })
}

/// Lowercases first letter.
/// "Fila 3" -> "fila 3"
fn lowercase_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |c| {
        c.to_lowercase().collect::<String>() + chars.as_str()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spanish_excel_csv_is_read() {
        let file = "Número;Nombre;Apellido;Edad;Iglesia\n1;Ana;Gómez;12;Central\n;Luis;Pérez;;\n";
        let rows = parse("lista.csv", file.as_bytes()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].first_name, "Ana");
        assert_eq!(rows[0].church, "Central");
        assert_eq!(rows[1].number, "", "empty number means assign the next one");
        assert_eq!(rows[1].line, 3);
    }

    #[test]
    fn windows_1252_text_survives() {
        // "Pérez" in Windows-1252: é is the single byte 0xE9.
        let mut file = b"nombre,apellido\nAna,P".to_vec();
        file.push(0xE9);
        file.extend_from_slice(b"rez\n");
        let rows = parse("x.csv", &file).unwrap();
        assert_eq!(rows[0].last_name, "Pérez");
    }

    #[test]
    fn missing_name_columns_are_explained() {
        let err = parse("x.csv", b"numero,edad\n1,10\n").unwrap_err();
        assert!(err.contains("nombre"));
    }

    #[test]
    fn every_bad_row_is_reported_by_line() {
        let rows = parse(
            "x.csv",
            b"numero,nombre,apellido,edad\n5,Ana,G,10\n5,Luis,P,11\n7,,Q,12\nx,Sara,R,\n9,Eva,S,abc\n3,Old,T,\n",
        )
        .unwrap();
        let existing: HashSet<i32> = [3].into_iter().collect();
        let errors: Vec<String> = check(&rows, &existing)
            .into_iter()
            .filter_map(Result::err)
            .collect();

        assert_eq!(errors.len(), 5, "{errors:#?}");
        assert!(errors[0].starts_with("Fila 3") && errors[0].contains("se repite"));
        assert!(errors[1].starts_with("Fila 4") && errors[1].contains("obligatorios"));
        assert!(errors[2].starts_with("Fila 5") && errors[2].contains("número"));
        assert!(errors[3].starts_with("Fila 6") && errors[3].contains("edad"));
        assert!(errors[4].starts_with("Fila 7") && errors[4].contains("ya está registrado"));
    }

    #[test]
    fn excel_style_whole_numbers_parse() {
        assert_eq!(parse_int("12.0"), Some(12));
        assert_eq!(parse_int(" 7 "), Some(7));
        assert_eq!(parse_int("7.5"), None);
    }

    #[test]
    fn other_file_types_are_refused() {
        assert!(parse("lista.pdf", b"x").is_err());
    }
}
