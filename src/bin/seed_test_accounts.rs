//! Seeds fixed test login accounts (scribe + student) into the database.
//!
//! Run with `cargo run --bin seed_test_accounts`. Not part of the server; serves no routes.
//!
//! WARNING: it writes to whatever `DATABASE_URL` in `.env` points at, which is normally the LIVE
//! production Turso database. The URL is always opened with `Builder::new_remote`, so overriding it
//! with `DATABASE_URL=local.db` does not switch to a local file (the remote connection is expected to
//! fail before anything is written). After the remote run it ALSO seeds `./local.db`.
//!
//! What it does, for both databases:
//! - Creates the `users` and `profiles` tables if they do not exist (a reduced copy of `schema.sql`).
//! - For each test account, sets the password on the existing `users` row with that email, or inserts
//!   a new row with the fixed id; then upserts its `profiles` row, resetting it to a fresh
//!   **unverified** user (Aadhaar number, location and proof documents cleared).
//!
//! Test accounts (all with password `pass`, stored in plain text like every `users` row):
//! `scribe`, `scribe@anulekh.app` (role scribe); `std`, `student`, `student@anulekh.app` (role student).
//!
//! Environment variables: `DATABASE_URL` (required, panics if unset), `TURSO_AUTH_TOKEN` (empty if unset).

use dotenvy::dotenv;
use libsql::Builder;

/// Seeds the remote database from `DATABASE_URL`, then `./local.db`.
///
/// Errors on the remote database abort the run. On the local copy, table creation and profile
/// upserts ignore errors, but the `users` lookup/insert/update still abort on failure.
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenv().ok();

    // Connection settings come from .env (loaded above).
    let db_url = std::env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let auth_token = std::env::var("TURSO_AUTH_TOKEN").unwrap_or_default();

    println!("Connecting to Turso: {}", db_url);
    let db = Builder::new_remote(db_url, auth_token).build().await?;
    let conn = db.connect()?;

    // 1. Ensure tables exist
    conn.execute("CREATE TABLE IF NOT EXISTS users (id TEXT PRIMARY KEY, email TEXT UNIQUE NOT NULL, password TEXT NOT NULL)", ()).await?;
    conn.execute("CREATE TABLE IF NOT EXISTS profiles (id TEXT PRIMARY KEY, full_name TEXT, phone TEXT, role TEXT, languages TEXT, official_name TEXT, aadhar_number TEXT, education_level TEXT, certification_proof TEXT, dob TEXT, emergency_phone TEXT, verification_status TEXT DEFAULT 'unverified', occupation TEXT, location TEXT, aadhar_image_proof TEXT, urgent_calls TEXT, first_time TEXT, disability_type TEXT, disability_certificate TEXT, availability_slots TEXT, is_sos_registered INTEGER DEFAULT 1, sos_dispatch_count INTEGER DEFAULT 0, last_sos_dispatched_at TEXT, sos_status TEXT DEFAULT 'available')", ()).await?;

    // (default id, email/username, password, role, full name, phone). The "email" may be a bare username.
    let accounts = vec![
        // Scribe accounts (both 'scribe' username and 'scribe@anulekh.app')
        ("scribe_std_id", "scribe", "pass", "scribe", "Test Scribe", "scribe"),
        ("scribe_std_email", "scribe@anulekh.app", "pass", "scribe", "Test Scribe", "+919876543201"),
        // Student accounts ('std', 'student', and 'student@anulekh.app')
        ("std_test_id", "std", "pass", "student", "Test Student", "std"),
        ("student_test_id", "student", "pass", "student", "Test Student", "student"),
        ("student_std_email", "student@anulekh.app", "pass", "student", "Test Student", "+919876543202"),
    ];

    for (default_id, email, password, role, name, phone) in &accounts {
        // Check if user already exists
        let mut rows = conn.query("SELECT id FROM users WHERE email = ?1", [*email]).await?;
        // Reuse the existing user id if this email is already registered.
        let existing_id = if let Some(row) = rows.next().await? {
            Some(row.get::<String>(0)?)
        } else {
            None
        };

        // Existing user: reset the password. New user: insert with the fixed default id.
        let active_id = if let Some(uid) = existing_id {
            conn.execute("UPDATE users SET password = ?1 WHERE id = ?2", [*password, &uid]).await?;
            uid
        } else {
            conn.execute("INSERT INTO users (id, email, password) VALUES (?1, ?2, ?3)", [*default_id, *email, *password]).await?;
            default_id.to_string()
        };

        // Upsert profile as unverified new user
        conn.execute(
            "INSERT INTO profiles (id, full_name, phone, role, verification_status, aadhar_number, location, official_name, aadhar_image_proof, disability_certificate) 
             VALUES (?1, ?2, ?3, ?4, 'unverified', NULL, NULL, ?2, NULL, NULL)
             ON CONFLICT(id) DO UPDATE SET role = ?4, verification_status = 'unverified', aadhar_number = NULL, location = NULL, aadhar_image_proof = NULL, disability_certificate = NULL, phone = ?3",
            [&active_id, *name, *phone, *role],
        ).await?;

        println!("✅ Turso seeded: email='{}', id='{}', role='{}', password='{}'", email, active_id, role, password);
    }

    println!("\n🎉 Successfully seeded remote Turso!");

    // Repeat the same seeding against the local SQLite file (skipped if it cannot be opened).
    // Also seed local.db
    if let Ok(local_db) = Builder::new_local("local.db").build().await {
        if let Ok(local_conn) = local_db.connect() {
            let _ = local_conn.execute("CREATE TABLE IF NOT EXISTS users (id TEXT PRIMARY KEY, email TEXT UNIQUE NOT NULL, password TEXT NOT NULL)", ()).await;
            let _ = local_conn.execute("CREATE TABLE IF NOT EXISTS profiles (id TEXT PRIMARY KEY, full_name TEXT, phone TEXT, role TEXT, languages TEXT, official_name TEXT, aadhar_number TEXT, education_level TEXT, certification_proof TEXT, dob TEXT, emergency_phone TEXT, verification_status TEXT DEFAULT 'unverified', occupation TEXT, location TEXT, aadhar_image_proof TEXT, urgent_calls TEXT, first_time TEXT, disability_type TEXT, disability_certificate TEXT, availability_slots TEXT, is_sos_registered INTEGER DEFAULT 1, sos_dispatch_count INTEGER DEFAULT 0, last_sos_dispatched_at TEXT, sos_status TEXT DEFAULT 'available')", ()).await;

            // Same per-account steps as above: find or create the user, then reset the profile.
            for (default_id, email, password, role, name, phone) in &accounts {
                let mut rows = local_conn.query("SELECT id FROM users WHERE email = ?1", [*email]).await?;
                let existing_id = if let Some(row) = rows.next().await? {
                    Some(row.get::<String>(0)?)
                } else {
                    None
                };

                let active_id = if let Some(uid) = existing_id {
                    local_conn.execute("UPDATE users SET password = ?1 WHERE id = ?2", [*password, &uid]).await?;
                    uid
                } else {
                    local_conn.execute("INSERT INTO users (id, email, password) VALUES (?1, ?2, ?3)", [*default_id, *email, *password]).await?;
                    default_id.to_string()
                };

                let _ = local_conn.execute(
                    "INSERT INTO profiles (id, full_name, phone, role, verification_status, aadhar_number, location, official_name, aadhar_image_proof, disability_certificate) 
                     VALUES (?1, ?2, ?3, ?4, 'unverified', NULL, NULL, ?2, NULL, NULL)
                     ON CONFLICT(id) DO UPDATE SET role = ?4, verification_status = 'unverified', aadhar_number = NULL, location = NULL, aadhar_image_proof = NULL, disability_certificate = NULL, phone = ?3",
                    [&active_id, *name, *phone, *role],
                ).await;
            }
            println!("✅ Also seeded local.db successfully!");
        }
    }

    Ok(())
}
