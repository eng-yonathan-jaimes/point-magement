//! Server entry point.
//!
//! ```text
//! pm-server                      run the API
//! pm-server create-admin USER    create the first admin; the password is
//!                                read from PM_ADMIN_PASSWORD
//! pm-server migrate              apply the migrations and, given
//!                                PM_API_ROLE and PM_API_PASSWORD, set up the
//!                                API's restricted role (migration 0007)
//! ```
//!
//! In development the server migrates as it starts. On the server the
//! migrations run once per deploy as the database owner (`migrate`), and the
//! API itself logs in as the restricted role with `MIGRATE_ON_START=false`,
//! since that role may not change the schema.

use anyhow::{Context, Result, bail};
use axum::http::{HeaderName, Method, header};
use pm_server::events::Hub;
use pm_server::{AppState, Config, app};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

/// Starts the server.
/// `pm-server` -> listening on :8080
#[tokio::main]
async fn main() -> Result<()> {
    init_tracing();

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("migrate") {
        return migrate().await;
    }

    let config = Config::from_env()?;

    let db = PgPoolOptions::new()
        .max_connections(config.max_db_connections)
        .connect(&config.database_url)
        .await
        .context("could not connect to Postgres")?;

    if migrate_on_start() {
        apply_migrations(&db).await?;
    }

    match args.first().map(String::as_str) {
        None => serve(config, db).await,
        Some("create-admin") => {
            let username = args
                .get(1)
                .context("usage: pm-server create-admin USERNAME")?;
            create_admin(&db, username).await
        }
        Some(other) => bail!("unknown command {other:?}"),
    }
}

/// Whether to migrate on start: yes, unless `MIGRATE_ON_START=false`.
/// unset -> true, "false" -> false
fn migrate_on_start() -> bool {
    !matches!(
        std::env::var("MIGRATE_ON_START").as_deref().map(str::trim),
        Ok("false" | "0" | "no")
    )
}

/// Applies the migrations as the database owner, then sets up the API's
/// restricted role when `PM_API_ROLE` and `PM_API_PASSWORD` are given.
/// `pm-server migrate` -> schema current, role `pm_api` refreshed
async fn migrate() -> Result<()> {
    let url = std::env::var("DATABASE_URL").context("DATABASE_URL is not set")?;
    let db = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .context("could not connect to Postgres")?;
    apply_migrations(&db).await?;
    tracing::info!("migrations applied");

    if let (Ok(role), Ok(password)) = (
        std::env::var("PM_API_ROLE"),
        std::env::var("PM_API_PASSWORD"),
    ) {
        anyhow::ensure!(
            password.len() >= 16,
            "PM_API_PASSWORD must be at least 16 characters"
        );
        sqlx::query("SELECT grant_api_role($1, $2)")
            .bind(&role)
            .bind(&password)
            .execute(&db)
            .await
            .context("could not set up the API role")?;
        tracing::info!(%role, "API role set up");
    }
    Ok(())
}

/// Serves HTTP requests.
/// (Config, PgPool) -> runs until Ctrl-C
async fn serve(config: Config, db: PgPool) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(config.bind_addr)
        .await
        .with_context(|| format!("could not bind {}", config.bind_addr))?;

    tracing::info!(addr = %config.bind_addr, "listening");

    // The admin panel runs on another origin (a browser tab or the desktop
    // app). Any origin is allowed because auth is a bearer token in a header,
    // never a cookie, so a foreign page cannot ride on someone's session.
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            header::IF_NONE_MATCH,
            HeaderName::from_static(pm_core::wire::PROTOCOL_HEADER),
        ])
        .expose_headers([
            header::ETAG,
            HeaderName::from_static(pm_core::wire::SERVER_TIME_HEADER),
        ]);

    let events = Hub::default();
    let state = AppState {
        db,
        chip_keys: config.chip_keys.clone(),
        session_days: config.session_days,
        events: events.clone(),
    };

    // Brotli for large answers such as the leaderboard and the name list; it
    // is the only codec compiled in (Cargo feature `compression-br`). The
    // default predicate skips tiny bodies, where compression would only add
    // bytes, so scan answers go out as they are.
    let router = app(state)
        .layer(CompressionLayer::new())
        .layer(cors)
        .layer(TraceLayer::new_for_http());

    // Open event streams never end on their own; close them on shutdown or
    // the graceful shutdown would wait for them forever.
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            events.close();
        })
        .await
        .context("server error")?;

    Ok(())
}

/// Creates first admin.
/// "admin" -> admin user row
async fn create_admin(db: &PgPool, username: &str) -> Result<()> {
    let password = std::env::var("PM_ADMIN_PASSWORD")
        .context("set PM_ADMIN_PASSWORD to the new admin's password")?;
    pm_core::secret::check_password(&password)?;
    let hash = pm_core::secret::hash(&password)?;

    sqlx::query(
        "INSERT INTO app_user (first_name, last_name, username, password_hash, role)
         VALUES ('Administrador', 'Principal', lower($1), $2, 'admin')",
    )
    .bind(username.trim())
    .bind(hash)
    .execute(db)
    .await
    .context("could not create the admin; does that username already exist?")?;

    println!("Admin {username:?} created.");
    Ok(())
}

/// Sets up logging.
/// RUST_LOG=info -> log lines on stdout
fn init_tracing() {
    tracing_subscriber::registry()
        .with(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with(tracing_subscriber::fmt::layer())
        .init();
}

/// Waits for shutdown.
/// Ctrl-C -> returns, requests finish
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("could not install Ctrl-C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("could not install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }

    tracing::info!("shutting down");
}

/// Brings the schema up to date; the migrations are built into the binary.
/// db at 0006 -> db at the latest migration
async fn apply_migrations(db: &PgPool) -> Result<()> {
    sqlx::migrate!("../../migrations")
        .run(db)
        .await
        .context("migrations failed")
}
