//! Cleaning what people type, the same way on every form.

use crate::error::{ApiError, ApiResult};

/// Trims optional text; blank counts as none.
/// Some("  Calle 1 ") -> Some("Calle 1"), Some("   ") -> None
pub fn optional_text(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

/// Trims a required name and checks its length. `what` names it for the
/// message, as in "El nombre de la etapa".
/// ("  Central ", 150, "El nombre de la iglesia") -> Ok("Central")
pub fn required_name(text: &str, max: usize, what: &str) -> ApiResult<String> {
    let name = text.trim();
    if name.is_empty() || name.chars().count() > max {
        return Err(ApiError::BadRequest(format!(
            "{what} es obligatorio (hasta {max} caracteres)"
        )));
    }
    Ok(name.to_owned())
}
