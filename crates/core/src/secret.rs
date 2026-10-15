//! Hashing passwords and access codes.
//!
//! Both are stored as Argon2id PHC strings (`$argon2id$v=19$...`), hashed in
//! Rust rather than in SQL so plaintext never passes through query logs.
//!
//! The same code runs on the phone. After login the phone keeps the hash of
//! the staff member's access code, so the app can be unlocked with no signal
//! [decision 25 in docs/implementation_plan.md].

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};

use crate::error::{Error, Result};

/// Shortest password accepted.
pub const MIN_PASSWORD_LEN: usize = 8;

/// Hashes a secret.
/// "1234" -> "$argon2id$v=19$..."
pub fn hash(secret: &str) -> Result<String> {
    Argon2::default()
        .hash_password(secret.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| Error::Random(format!("could not hash: {e}")))
}

/// Verifies secret hash.
/// ("1234", "$argon2id$...") -> true
#[must_use]
pub fn verify(secret: &str, stored: &str) -> bool {
    PasswordHash::new(stored).is_ok_and(|parsed| {
        Argon2::default()
            .verify_password(secret.as_bytes(), &parsed)
            .is_ok()
    })
}

/// Validates password length.
/// "1234567" -> Err("...al menos 8 caracteres")
pub fn check_password(password: &str) -> Result<()> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Err(Error::Invalid(format!(
            "La contraseña debe tener al menos {MIN_PASSWORD_LEN} caracteres"
        )));
    }
    Ok(())
}

/// Validates access code.
/// "12a4" -> Err, "1234" -> Ok
pub fn check_access_code(code: &str) -> Result<()> {
    let ok = (4..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_digit());
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(
            "El código de acceso debe tener entre 4 y 8 dígitos".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_verifies_only_its_own_secret() {
        let stored = hash("clave-segura").unwrap();
        assert!(stored.starts_with("$argon2id$"));
        assert!(verify("clave-segura", &stored));
        assert!(!verify("otra-clave", &stored));
    }

    #[test]
    fn the_same_secret_hashes_differently_each_time() {
        assert_ne!(hash("1234").unwrap(), hash("1234").unwrap());
    }

    #[test]
    fn a_malformed_hash_never_matches() {
        assert!(!verify("x", "not a hash"));
        assert!(!verify("x", ""));
    }

    #[test]
    fn access_codes_are_four_to_eight_digits() {
        assert!(check_access_code("1234").is_ok());
        assert!(check_access_code("12345678").is_ok());
        assert!(check_access_code("123").is_err());
        assert!(check_access_code("123456789").is_err());
        assert!(check_access_code("12a4").is_err());
    }

    #[test]
    fn short_passwords_are_refused() {
        assert!(check_password("1234567").is_err());
        assert!(check_password("12345678").is_ok());
    }
}
