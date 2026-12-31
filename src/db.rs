//! Database layer: connects to Turso (remote libsql) or a local SQLite file.
//!
//! - [`get_db`] chooses remote vs. local from `DATABASE_URL`.
//! - [`run_migrations`] applies `schema.sql` (all `CREATE TABLE IF NOT EXISTS`)
//!   plus a list of additive `ALTER TABLE ... ADD COLUMN` upgrades and the lookup indexes on every start.
//! - [`start_keepalive`] pings a remote Turso database every 4 minutes so its
//!   Hrana (HTTP/WebSocket) stream does not time out while the server is idle.
//!
//! Tables (see `schema.sql`): `users`, `profiles`, `scribe_achievements`,
//! `certificates`, `exam_requests`, `scribe_applications`, `notifications`,
//! `chat_messages`, `support_tickets`, `scribe_reviews`, `student_reviews`,
//! `assignment_requests`.
//!
//! Environment variables:
//! - `DATABASE_URL` – `libsql://`, `http://` or `https://` URL for Turso, or a
//!   local file path. Defaults to `local.db`.
//! - `TURSO_AUTH_TOKEN` – auth token for the remote Turso database (empty if unset).

use libsql::{Builder, Database};
use std::env;
use std::sync::Arc;

/// Cheap-to-clone wrapper around a libsql [`Database`].
///
/// Every helper opens a fresh connection per call; there is no connection pool.
#[derive(Clone)]
pub struct DbEngine {
    /// The shared libsql database handle.
    pub inner: Arc<Database>,
}

impl DbEngine {
    /// Wraps an already-built libsql database.
    pub fn new(inner: Database) -> Self {
        Self { inner: Arc::new(inner) }
    }

    /// Opens a new connection. Panics if the connection cannot be opened.
    pub fn connect(&self) -> libsql::Connection {
        self.inner.connect().expect("Failed to open database connection stream")
    }

    /// Runs a read query (`SELECT ...`) on a new connection and returns its rows.
    /// `params` binds to the `?1`, `?2`, ... placeholders in `sql`.
    pub async fn query<P>(&self, sql: &str, params: P) -> Result<libsql::Rows, libsql::Error>
    where
        P: libsql::params::IntoParams,
    {
        let conn = self.connect();
        conn.query(sql, params).await
    }

    /// Runs a write statement (`INSERT` / `UPDATE` / `DELETE`) on a new connection
    /// and returns the number of rows affected.
    pub async fn execute<P>(&self, sql: &str, params: P) -> Result<u64, libsql::Error>
    where
        P: libsql::params::IntoParams,
    {
        let conn = self.connect();
        conn.execute(sql, params).await
    }

    /// Runs several `;`-separated statements with no parameters, discarding results.
    pub async fn execute_batch(&self, sql: &str) -> Result<(), libsql::Error> {
        let conn = self.connect();
        conn.execute_batch(sql).await.map(|_| ())
    }
}

/// Builds the database handle from `DATABASE_URL` (default `local.db`).
///
/// URLs starting with `libsql://`, `http://` or `https://` connect to remote
/// Turso using `TURSO_AUTH_TOKEN`; anything else is treated as a local SQLite
/// file path. Panics if the connection cannot be built, which stops the server.
pub async fn get_db() -> DbEngine {
    let db_url = env::var("DATABASE_URL").unwrap_or_else(|_| "local.db".to_string());
    
    // If it's a remote Turso DB url, build remote database handle
    let inner = if db_url.starts_with("libsql://") || db_url.starts_with("http://") || db_url.starts_with("https://") {
        let auth_token = env::var("TURSO_AUTH_TOKEN").unwrap_or_default();
        tracing::info!("🔗 Connecting to remote Turso database at {}", db_url);
        Builder::new_remote(db_url, auth_token)
            .build()
            .await
            .expect("Failed to connect to remote Turso database")
    } else {
        // Fallback to local SQLite file
        tracing::info!("📂 Connecting to local SQLite file database at {}", db_url);
        Builder::new_local(&db_url)
            .build()
            .await
            .expect("Failed to connect to local database")
    };

    DbEngine::new(inner)
}

/// Brings the schema up to date on startup.
///
/// 1. Runs `schema.sql` (compiled into the binary). It only contains
///    `CREATE TABLE IF NOT EXISTS`, so it is safe to run every time; a failure
///    here panics.
/// 2. Runs each additive `ALTER TABLE ... ADD COLUMN` separately and ignores its
///    error (normally "duplicate column name"), so older databases gain new columns.
pub async fn run_migrations(db: &DbEngine) {
    // Step 1: create any missing tables from schema.sql.
    let conn = db.connect();
    let schema = include_str!("../schema.sql");
    conn.execute_batch(schema).await.expect("Migration execution failed");

    // Additive column migrations for databases created before these columns existed.
    // ADD COLUMN errors with "duplicate column name" when the column is already present,
    // so we run each independently and ignore that specific failure (idempotent upgrade).
    let additive = [
        "ALTER TABLE profiles ADD COLUMN availability_slots TEXT",
        "ALTER TABLE exam_requests ADD COLUMN is_prebooking TEXT DEFAULT 'no'",
        "ALTER TABLE exam_requests ADD COLUMN google_maps_url TEXT",
        "ALTER TABLE exam_requests ADD COLUMN exam_duration REAL DEFAULT 3",
        "ALTER TABLE assignment_requests ADD COLUMN attachments TEXT",
        "ALTER TABLE assignment_requests ADD COLUMN page_count TEXT DEFAULT '1'",
        "ALTER TABLE profiles ADD COLUMN is_sos_registered INTEGER DEFAULT 1",
        "ALTER TABLE profiles ADD COLUMN sos_dispatch_count INTEGER DEFAULT 0",
        "ALTER TABLE profiles ADD COLUMN last_sos_dispatched_at TEXT",
        "ALTER TABLE profiles ADD COLUMN sos_status TEXT DEFAULT 'available'",
        "ALTER TABLE profiles ADD COLUMN verification_status TEXT DEFAULT 'unverified'",
        "ALTER TABLE chat_messages ADD COLUMN message_type TEXT DEFAULT 'text'",
        "ALTER TABLE chat_messages ADD COLUMN media_url TEXT",
        "ALTER TABLE chat_messages ADD COLUMN media_duration INTEGER DEFAULT 0",
        // Direct-to-R2 media (docs/plans/APL.md): storage key, type and size of the attached file.
        "ALTER TABLE chat_messages ADD COLUMN file_key TEXT",
        "ALTER TABLE chat_messages ADD COLUMN mime_type TEXT",
        "ALTER TABLE chat_messages ADD COLUMN size_bytes INTEGER",
        // Profile photo (public R2 URL), so it shows on every device.
        "ALTER TABLE profiles ADD COLUMN avatar_url TEXT",
        // Track whether optional user email has been verified via OTP or Google Sign-In.
        "ALTER TABLE users ADD COLUMN email_verified INTEGER DEFAULT 0",
    ];
    for stmt in additive {
        if let Err(e) = conn.execute(stmt, ()).await {
            tracing::debug!("Skipping additive migration ({}): {}", stmt, e);
        }
    }

    // Indexes on the columns the app filters by, so lookups don't scan whole tables.
    // IF NOT EXISTS makes this a no-op after the first start; a failure is logged and skipped.
    let indexes = [
        "CREATE INDEX IF NOT EXISTS idx_exam_requests_student ON exam_requests(student_id)",
        "CREATE INDEX IF NOT EXISTS idx_exam_requests_scribe ON exam_requests(scribe_id)",
        "CREATE INDEX IF NOT EXISTS idx_exam_requests_status ON exam_requests(status)",
        "CREATE INDEX IF NOT EXISTS idx_assignment_requests_student ON assignment_requests(student_id)",
        "CREATE INDEX IF NOT EXISTS idx_assignment_requests_scribe ON assignment_requests(scribe_id)",
        "CREATE INDEX IF NOT EXISTS idx_assignment_requests_status ON assignment_requests(status)",
        "CREATE INDEX IF NOT EXISTS idx_scribe_applications_request ON scribe_applications(request_id)",
        "CREATE INDEX IF NOT EXISTS idx_scribe_applications_scribe ON scribe_applications(scribe_id)",
        "CREATE INDEX IF NOT EXISTS idx_notifications_user ON notifications(user_id, is_read)",
        "CREATE INDEX IF NOT EXISTS idx_chat_messages_request ON chat_messages(request_id)",
        "CREATE INDEX IF NOT EXISTS idx_scribe_reviews_scribe ON scribe_reviews(scribe_id)",
        "CREATE INDEX IF NOT EXISTS idx_student_reviews_scribe ON student_reviews(scribe_id)",
        "CREATE INDEX IF NOT EXISTS idx_profiles_role ON profiles(role)",
    ];
    for stmt in indexes {
        if let Err(e) = conn.execute(stmt, ()).await {
            tracing::warn!("Index not created ({}): {}", stmt, e);
        }
    }

    // One-time migration: allow NULL in users.email (remove NOT NULL) and clean up
    // legacy synthetic @anulekh.app / @anulekh.internal / empty-string emails.
    let mut needs_users_rebuild = false;
    if let Ok(mut rows) = conn
        .query("SELECT sql FROM sqlite_master WHERE type='table' AND name='users'", ())
        .await
    {
        if let Ok(Some(row)) = rows.next().await {
            if let Ok(create_sql) = row.get::<String>(0) {
                let normalized = create_sql.to_uppercase();
                // Old schema had "EMAIL TEXT UNIQUE NOT NULL"
                if normalized.contains("EMAIL TEXT UNIQUE NOT NULL") || normalized.contains("EMAIL TEXT NOT NULL") {
                    needs_users_rebuild = true;
                }
            }
        }
    }

    if needs_users_rebuild {
        tracing::info!("🔄 Migrating users table: making email nullable and removing synthetic @anulekh.app emails...");
        let rebuild_sql = "
            PRAGMA foreign_keys = OFF;
            CREATE TABLE IF NOT EXISTS users_new (
                id TEXT PRIMARY KEY,
                email TEXT UNIQUE,
                password TEXT NOT NULL,
                email_verified INTEGER DEFAULT 0
            );
            INSERT INTO users_new (id, email, password, email_verified)
            SELECT
                id,
                CASE
                    WHEN email IS NULL OR TRIM(email) = ''
                         OR LOWER(email) LIKE '%@anulekh.app'
                         OR LOWER(email) LIKE '%@anulekh.internal'
                         OR LOWER(email) LIKE 'phone_%'
                         OR LOWER(email) LIKE 'user_%'
                    THEN NULL
                    ELSE TRIM(email)
                END,
                password,
                COALESCE(email_verified, 0)
            FROM users;
            DROP TABLE users;
            ALTER TABLE users_new RENAME TO users;
            PRAGMA foreign_keys = ON;
        ";
        if let Err(e) = conn.execute_batch(rebuild_sql).await {
            tracing::error!("❌ Failed to migrate users table to nullable email: {}", e);
        } else {
            tracing::info!("✅ Migrated users table to nullable unique email");
        }
    } else {
        // Ensure any stray synthetic/empty emails are cleared to NULL
        let _ = conn.execute(
            "UPDATE users SET email = NULL, email_verified = 0
             WHERE email IS NOT NULL AND (
                 TRIM(email) = ''
                 OR LOWER(email) LIKE '%@anulekh.app'
                 OR LOWER(email) LIKE '%@anulekh.internal'
                 OR LOWER(email) LIKE 'phone_%'
                 OR LOWER(email) LIKE 'user_%'
             )",
            (),
        ).await;
    }

    tracing::info!("✅ Database schema verified and up to date");
}

/// Starts a background task that runs `SELECT 1` every 240 seconds, only when
/// `DATABASE_URL` points to a remote Turso database.
///
/// This keeps the Turso Hrana stream from timing out. A failed ping is only
/// logged as a warning; the loop keeps running for the life of the process.
pub fn start_keepalive(db: DbEngine) {
    // Same remote-URL check as `get_db`; local SQLite files need no keepalive.
    let is_remote = env::var("DATABASE_URL")
        .map(|u| u.starts_with("libsql://") || u.starts_with("http://") || u.starts_with("https://"))
        .unwrap_or(false);

    if is_remote {
        tracing::info!("⚡ Starting Turso Hrana connection keepalive task (4 min / 240s interval)");
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(240));
            loop {
                interval.tick().await;
                let conn = db.connect();
                if let Err(e) = conn.query("SELECT 1", ()).await {
                    tracing::warn!("⚠️ Turso Hrana keepalive ping notice: {}", e);
                }
            }
        });
    }
}
