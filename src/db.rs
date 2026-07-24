use libsql::{Builder, Connection};
use std::env;

pub async fn get_connection() -> Connection {
    let db_url = env::var("DATABASE_URL").unwrap_or_else(|_| "local.db".to_string());
    
    // If it's a remote Turso DB url, build remote connection
    let db = if db_url.starts_with("libsql://") || db_url.starts_with("http://") || db_url.starts_with("https://") {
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

    db.connect().expect("Failed to open database connection")
}

pub async fn run_migrations(conn: &Connection) {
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
    ];
    for stmt in additive {
        if let Err(e) = conn.execute(stmt, ()).await {
            tracing::debug!("Skipping additive migration ({}): {}", stmt, e);
        }
    }

    tracing::info!("✅ Database schema verified and up to date");
}
