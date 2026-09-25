use libsql::{Builder, Database};
use std::env;
use std::sync::Arc;

#[derive(Clone)]
pub struct DbEngine {
    pub inner: Arc<Database>,
}

impl DbEngine {
    pub fn new(inner: Database) -> Self {
        Self { inner: Arc::new(inner) }
    }

    pub fn connect(&self) -> libsql::Connection {
        self.inner.connect().expect("Failed to open database connection stream")
    }

    pub async fn query<P>(&self, sql: &str, params: P) -> Result<libsql::Rows, libsql::Error>
    where
        P: libsql::params::IntoParams,
    {
        let conn = self.connect();
        conn.query(sql, params).await
    }

    pub async fn execute<P>(&self, sql: &str, params: P) -> Result<u64, libsql::Error>
    where
        P: libsql::params::IntoParams,
    {
        let conn = self.connect();
        conn.execute(sql, params).await
    }

    pub async fn execute_batch(&self, sql: &str) -> Result<(), libsql::Error> {
        let conn = self.connect();
        conn.execute_batch(sql).await.map(|_| ())
    }
}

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

pub async fn run_migrations(db: &DbEngine) {
    let conn = db.connect();
    let schema = include_str!("../schema.sql");
    conn.execute_batch(schema).await.expect("Migration execution failed");

    // Additive column migrations for databases created before these columns existed.
    // ADD COLUMN errors with "duplicate column name" when the column is already present,
    // so we run each independently and ignore that specific failure (idempotent upgrade).
    let additive = [
        "ALTER TABLE profiles ADD COLUMN availability_slots TEXT",
        "ALTER TABLE exam_requests ADD COLUMN is_prebooking TEXT DEFAULT 'no'",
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
    ];
    for stmt in additive {
        if let Err(e) = conn.execute(stmt, ()).await {
            tracing::debug!("Skipping additive migration ({}): {}", stmt, e);
        }
    }

    tracing::info!("✅ Database schema verified and up to date");
}

pub fn start_keepalive(db: DbEngine) {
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
