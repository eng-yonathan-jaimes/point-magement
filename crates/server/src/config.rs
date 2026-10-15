//! Process configuration, read from the environment.

use std::net::SocketAddr;

use anyhow::{Context, Result};
use pm_core::chip::{ChipKey, Keyring};

#[derive(Clone)]
pub struct Config {
    pub database_url: String,
    pub bind_addr: SocketAddr,
    pub max_db_connections: u32,
    /// Keys for sealing chip and QR payloads. The Android app ships the same
    /// key, so the two must be configured together.
    pub chip_keys: Keyring,
    /// How long a login lasts. The default covers a multi-day event.
    pub session_days: i32,
}

// Hand-written so key material can never reach a log.
impl std::fmt::Debug for Config {
    /// Prints config safely.
    /// Config -> "Config { chip_keys: [..], .. }"
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("bind_addr", &self.bind_addr)
            .field("max_db_connections", &self.max_db_connections)
            .field("session_days", &self.session_days)
            .finish_non_exhaustive()
    }
}

impl Config {
    /// Reads environment config.
    /// DATABASE_URL=postgres://... -> Config
    pub fn from_env() -> Result<Self> {
        let database_url = req("DATABASE_URL")?;

        let bind_addr = std::env::var("BIND_ADDR")
            .unwrap_or_else(|_| "0.0.0.0:8080".to_owned())
            .parse()
            .context("BIND_ADDR is not a valid socket address")?;

        let max_db_connections = opt_number("MAX_DB_CONNECTIONS")?.unwrap_or(16);
        let session_days = opt_number("SESSION_DAYS")?.unwrap_or(7);

        let chip_version: u8 = opt_number("CHIP_KEY_VERSION")?.unwrap_or(1);
        let chip_key = parse_hex_key(&req("CHIP_KEY")?)?;
        let chip_keys = Keyring::new(vec![ChipKey::new(chip_version, &chip_key)?]);

        Ok(Self {
            database_url,
            bind_addr,
            max_db_connections,
            chip_keys,
            session_days,
        })
    }
}

/// Reads required variable.
/// "DATABASE_URL" -> "postgres://..."
fn req(key: &str) -> Result<String> {
    std::env::var(key).with_context(|| format!("{key} is not set; see .env.example"))
}

/// Reads optional number.
/// "SESSION_DAYS=7" -> Some(7)
fn opt_number<T: std::str::FromStr>(key: &str) -> Result<Option<T>> {
    match std::env::var(key) {
        Err(_) => Ok(None),
        Ok(v) => v
            .trim()
            .parse::<T>()
            .map(Some)
            .map_err(|_| anyhow::anyhow!("{key} is not a valid number")),
    }
}

/// Parses hex key.
/// "00ff...ab" (64 chars) -> [32 bytes]
pub fn parse_hex_key(text: &str) -> Result<Vec<u8>> {
    let text = text.trim();
    anyhow::ensure!(text.len() == 64, "CHIP_KEY must be 64 hex characters");
    let mut out = Vec::with_capacity(32);
    for half in [&text[..32], &text[32..]] {
        out.extend_from_slice(
            &pm_core::ids::from_hex16(half).context("CHIP_KEY is not valid hex")?,
        );
    }
    Ok(out)
}
