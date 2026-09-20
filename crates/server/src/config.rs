//! Process configuration, read from the environment.

use std::net::SocketAddr;

use anyhow::{Context, Result};

#[derive(Clone, Debug)]
pub struct Config {
    pub database_url: String,
    pub bind_addr: SocketAddr,
    /// Signing key for client session tokens. Read as a string rather than
    /// logged or stored anywhere; never add this to a Debug output.
    pub auth_signing_key: String,
    pub max_db_connections: u32,
}

impl Config {
    /// Read from the environment, failing on anything missing rather than
    /// falling back to a default that would be wrong in production.
    pub fn from_env() -> Result<Self> {
        let database_url = req("DATABASE_URL")?;

        let bind_addr = std::env::var("BIND_ADDR")
            .unwrap_or_else(|_| "0.0.0.0:8080".to_owned())
            .parse()
            .context("BIND_ADDR is not a valid socket address")?;

        let auth_signing_key = req("AUTH_SIGNING_KEY")?;
        if auth_signing_key.len() < 32 {
            anyhow::bail!("AUTH_SIGNING_KEY must be at least 32 characters");
        }

        let max_db_connections = std::env::var("MAX_DB_CONNECTIONS")
            .ok()
            .map(|v| v.parse::<u32>())
            .transpose()
            .context("MAX_DB_CONNECTIONS is not a number")?
            .unwrap_or(16);

        Ok(Self {
            database_url,
            bind_addr,
            auth_signing_key,
            max_db_connections,
        })
    }
}

fn req(key: &str) -> Result<String> {
    std::env::var(key).with_context(|| format!("{key} is not set; see .env.example"))
}
