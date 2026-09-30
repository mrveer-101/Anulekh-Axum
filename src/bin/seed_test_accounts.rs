use dotenvy::dotenv;
use libsql::Builder;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenv().ok();

    let db_url = std::env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let auth_token = std::env::var("TURSO_AUTH_TOKEN").unwrap_or_default();

    println!("Connecting to Turso: {}", db_url);
    let db = Builder::new_remote(db_url, auth_token).build().await?;
    let conn = db.connect()?;

    // 1. Ensure tables exist
    conn.execute("CREATE TABLE IF NOT EXISTS users (id TEXT PRIMARY KEY, email TEXT UNIQUE NOT NULL, password TEXT NOT NULL)", ()).await?;
    conn.execute("CREATE TABLE IF NOT EXISTS profiles (id TEXT PRIMARY KEY, full_name TEXT, phone TEXT, role TEXT, languages TEXT, official_name TEXT, aadhar_number TEXT, education_level TEXT, certification_proof TEXT, dob TEXT, emergency_phone TEXT, verification_status TEXT DEFAULT 'unverified', occupation TEXT, location TEXT, aadhar_image_proof TEXT, urgent_calls TEXT, first_time TEXT, disability_type TEXT, disability_certificate TEXT, availability_slots TEXT, is_sos_registered INTEGER DEFAULT 1, sos_dispatch_count INTEGER DEFAULT 0, last_sos_dispatched_at TEXT, sos_status TEXT DEFAULT 'available')", ()).await?;

    let accounts = vec![
        // Scribe accounts
        ("scribe_3205", "scribe@anulekh.app", "Aditya@3205", "scribe", "Aditya Scribe", "+919876543201"),
        ("scribe_alias", "scribe", "Aditya@3205", "scribe", "Aditya Scribe", "scribe"),
        // Student accounts
        ("student_3205", "student@anulekh.app", "Aditya@3205", "student", "Aditya Student", "+919876543202"),
        ("student_alias", "student", "Aditya@3205", "student", "Aditya Student", "student"),
    ];

    for (id, email, password, role, name, phone) in &accounts {
        // Upsert user
        conn.execute(
            "INSERT INTO users (id, email, password) VALUES (?1, ?2, ?3) ON CONFLICT(email) DO UPDATE SET password = ?3, id = ?1",
            [*id, *email, *password],
        ).await?;

        // Upsert profile
        conn.execute(
            "INSERT INTO profiles (id, full_name, phone, role, verification_status, aadhar_number, location, official_name) 
             VALUES (?1, ?2, ?3, ?4, 'approved', '123456789012', 'New Delhi', ?2)
             ON CONFLICT(id) DO UPDATE SET role = ?4, verification_status = 'approved', aadhar_number = '123456789012', phone = ?3",
            [*id, *name, *phone, *role],
        ).await?;

        println!("✅ Seeded/Updated account: email='{}', id='{}', role='{}'", email, id, role);
    }

    println!("\n🎉 Successfully seeded remote Turso with test accounts!");

    // Also seed local.db if present
    if let Ok(local_db) = Builder::new_local("local.db").build().await {
        if let Ok(local_conn) = local_db.connect() {
            let _ = local_conn.execute("CREATE TABLE IF NOT EXISTS users (id TEXT PRIMARY KEY, email TEXT UNIQUE NOT NULL, password TEXT NOT NULL)", ()).await;
            let _ = local_conn.execute("CREATE TABLE IF NOT EXISTS profiles (id TEXT PRIMARY KEY, full_name TEXT, phone TEXT, role TEXT, languages TEXT, official_name TEXT, aadhar_number TEXT, education_level TEXT, certification_proof TEXT, dob TEXT, emergency_phone TEXT, verification_status TEXT DEFAULT 'unverified', occupation TEXT, location TEXT, aadhar_image_proof TEXT, urgent_calls TEXT, first_time TEXT, disability_type TEXT, disability_certificate TEXT, availability_slots TEXT, is_sos_registered INTEGER DEFAULT 1, sos_dispatch_count INTEGER DEFAULT 0, last_sos_dispatched_at TEXT, sos_status TEXT DEFAULT 'available')", ()).await;

            for (id, email, password, role, name, phone) in &accounts {
                let _ = local_conn.execute(
                    "INSERT INTO users (id, email, password) VALUES (?1, ?2, ?3) ON CONFLICT(email) DO UPDATE SET password = ?3, id = ?1",
                    [*id, *email, *password],
                ).await;

                let _ = local_conn.execute(
                    "INSERT INTO profiles (id, full_name, phone, role, verification_status, aadhar_number, location, official_name) 
                     VALUES (?1, ?2, ?3, ?4, 'approved', '123456789012', 'New Delhi', ?2)
                     ON CONFLICT(id) DO UPDATE SET role = ?4, verification_status = 'approved', aadhar_number = '123456789012', phone = ?3",
                    [*id, *name, *phone, *role],
                ).await;
            }
            println!("✅ Also seeded local.db successfully!");
        }
    }

    Ok(())
}
