//! Anulekh backend: entry point of the Axum HTTP server.
//!
//! Anulekh connects visually-impaired / disabled students with volunteer exam
//! scribes. This binary wires every module together:
//!
//! - `db`           – Turso (libsql) / local SQLite connection, migrations, keepalive.
//! - `query`        – Supabase-style generic table query endpoint used by the mobile app.
//! - `auth`         – user sign-up / sign-in / password reset / Google login / account deletion.
//! - `admin`        – admin dashboard page and its data / moderation endpoints.
//! - `admin_auth`   – admin login, logout and in-memory session tokens.
//! - `ai`           – Gemini-powered hall-ticket (admit card) field extraction.
//! - `matching`     – scored scribe recommendations for a student request.
//! - `sos`          – emergency (SOS) request claiming and the standby scribe pool.
//! - `achievements` – scribe badges and the printable HTML certificate.
//! - `whatsapp`     – WhatsApp notifications via Twilio, UltraMsg or a log-only fallback.
//! - `storage`      – file uploads to Cloudflare R2 (or the local `uploads/` folder in dev).
//! - `version`      – app version / forced-update info for the mobile client.
//!
//! The full route table is built in [`async_main`]. All handlers share one
//! [`AppState`] behind an `Arc`.
//!
//! Important environment variables (loaded from `.env` via `dotenvy`):
//! - `PORT` – listen port (default `3000`); the server binds `0.0.0.0:<PORT>`.
//! - `DATABASE_URL`, `TURSO_AUTH_TOKEN` – see `db.rs`.
//! - Module-specific variables are documented in each module's header.
//!
//! CORS is fully open (any origin, method and header) so both the Android APK
//! and the web build can call the API.

use axum::{routing::{get, post}, Router};
use tower_http::cors::{Any, CorsLayer};
use std::sync::Arc;

mod db;
mod auth;
mod query;
mod admin;
mod admin_auth;
mod ai;
mod matching;
mod sos;
mod achievements;
mod whatsapp;
mod storage;
mod version;

use std::sync::Mutex;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// Shared application state, wrapped in an `Arc` and handed to every handler
/// through Axum's `State` extractor.
///
/// Note: `otps` and `admin_sessions` live only in process memory, so they are
/// lost on restart and are not shared between multiple server instances.
pub struct AppState {
    /// Database handle (remote Turso or local SQLite file).
    pub db: db::DbEngine,
    /// One-time passwords keyed by email address.
    /// Value = (email OTP, mobile OTP, expiry instant). The password-reset flow
    /// in `auth.rs` stores only the email OTP and leaves the mobile OTP empty.
    pub otps: Mutex<HashMap<String, (String, String, Instant)>>,
    /// Set of valid admin session tokens (random UUIDs issued by `admin_auth::login`).
    /// Tokens never expire on the server side; they are removed only on logout or restart.
    pub admin_sessions: Mutex<HashSet<String>>,
}

impl AppState {
    /// Opens a new database connection (shorthand for `self.db.connect()`).
    pub fn conn(&self) -> libsql::Connection {
        self.db.connect()
    }
}

/// `GET /logo.png` and `GET /api/logo.png` – serves the Anulekh logo.
///
/// The PNG is compiled into the binary (`src/assets/logo.png`) and is sent with
/// a one-day public cache header. No authentication.
async fn get_logo() -> impl axum::response::IntoResponse {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("image/png"),
    );
    headers.insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("public, max-age=86400"),
    );
    (headers, include_bytes!("assets/logo.png").as_ref())
}

/// `GET /uploads/*path` – serves files saved to the local `uploads/` folder.
///
/// This is only used when Cloudflare R2 is not configured: `storage::upload_base64`
/// then writes files to disk and returns `/uploads/<folder>/<file>` URLs.
/// The `Content-Type` is guessed from the file extension (jpg/jpeg, png, pdf,
/// m4a, mp3; anything else is `application/octet-stream`).
/// Returns `404 File not found` if the file cannot be read. No authentication.
async fn get_uploaded_file(
    axum::extract::Path(path): axum::extract::Path<String>,
) -> impl axum::response::IntoResponse {
    use axum::response::IntoResponse;
    // Strip ".." sequences so a request cannot escape the uploads/ directory.
    let clean_path = path.replace("..", "");
    let full_path = std::path::Path::new("uploads").join(&clean_path);
    if let Ok(bytes) = tokio::fs::read(&full_path).await {
        // Pick a Content-Type from the file extension.
        let content_type = if clean_path.ends_with(".jpg") || clean_path.ends_with(".jpeg") {
            "image/jpeg"
        } else if clean_path.ends_with(".png") {
            "image/png"
        } else if clean_path.ends_with(".pdf") {
            "application/pdf"
        } else if clean_path.ends_with(".m4a") {
            "audio/m4a"
        } else if clean_path.ends_with(".mp3") {
            "audio/mpeg"
        } else {
            "application/octet-stream"
        };

        (
            [
                (axum::http::header::CONTENT_TYPE, content_type),
                (axum::http::header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            bytes,
        )
            .into_response()
    } else {
        (axum::http::StatusCode::NOT_FOUND, "File not found").into_response()
    }
}

/// Process entry point.
///
/// Builds a multi-threaded Tokio runtime by hand (instead of `#[tokio::main]`)
/// so worker threads get an 8 MB stack, then runs [`async_main`] on a worker
/// thread and blocks until the server exits.
fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(8 * 1024 * 1024)
        .build()
        .expect("Failed to create Tokio runtime");

    // Spawn onto a Tokio worker thread with configured 8MB stack size
    let handle = runtime.spawn(async_main());
    runtime.block_on(handle).expect("Server task panicked");
}

/// Server bootstrap: loads `.env`, sets up logging, connects to the database,
/// runs migrations, starts the Turso keepalive task, builds the router and
/// serves it on `0.0.0.0:$PORT` (default 3000).
async fn async_main() {
    // Load .env (if present) and initialise `tracing` log output.
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt::init();

    // Initialize Turso/SQLite Database engine
    let db = db::get_db().await;

    // Run schema migrations on startup (CREATE TABLE IF NOT EXISTS)
    db::run_migrations(&db).await;

    // Start background keepalive ping task to prevent Turso Hrana stream timeouts
    db::start_keepalive(db.clone());

    // Shared state: DB handle plus empty in-memory OTP and admin-session stores.
    let state = Arc::new(AppState {
        db,
        otps: Mutex::new(HashMap::new()),
        admin_sessions: Mutex::new(HashSet::new()),
    });

    // CORS: allow all origins so APK + Web browser both connect
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    // Route table. Only the admin endpoints that call `admin_auth::verify_admin`
    // require a session token; every other route is public.
    let app = Router::new()
        // Admin dashboard HTML page and the logo image
        .route("/",                           get(admin::index))
        .route("/logo.png",                   get(get_logo))
        .route("/api/logo.png",               get(get_logo))
        // Admin session management
        .route("/api/admin/login",            post(admin_auth::login))
        .route("/api/admin/logout",           post(admin_auth::logout))
        .route("/api/admin/check-auth",       get(admin_auth::check_auth))
        // End-user (student / scribe) authentication and account management
        .route("/api/auth/signup",            post(auth::signup))
        .route("/api/auth/signin",            post(auth::signin))
        .route("/api/auth/send-otp",          post(auth::send_otp))
        .route("/api/auth/verify-otp-signup", post(auth::verify_otp_signup))
        .route("/api/auth/delete-account",     post(auth::delete_account))
        .route("/api/auth/forgot-password",    post(auth::forgot_password))
        .route("/api/auth/reset-password",     post(auth::reset_password))
        .route("/api/auth/google-login",       post(auth::google_login))
        // Generic Supabase-style table access used by the mobile app
        .route("/api/query",                  post(query::database_query))
        // Admin dashboard data and moderation actions
        .route("/api/admin/users",            get(admin::get_users))
        .route("/api/admin/requests",         get(admin::get_requests))
        .route("/api/admin/verify-scribe",    post(admin::verify_scribe))
        .route("/api/admin/delete-user",      post(admin::delete_user))
        .route("/api/admin/delete-request",   post(admin::delete_request))
        .route("/api/admin/modify-request",   post(admin::modify_request))
        .route("/api/admin/tickets",          get(admin::get_tickets))
        .route("/api/admin/resolve-ticket",   post(admin::resolve_ticket))
        .route("/api/admin/delete-ticket",    post(admin::delete_ticket))
        .route("/api/admin/applications",      get(admin::get_applications))
        .route("/api/admin/delete-application", post(admin::delete_application))
        .route("/api/admin/stats",             get(admin::get_stats))
        // Emergency (SOS) scribe pool and claiming
        .route("/api/admin/sos-pool",          get(sos::get_city_sos_pool))
        .route("/api/sos/claim",               post(sos::claim_sos))
        // Scribe gamification: badges and printable certificate
        .route("/api/scribe/achievements/:scribe_id", get(achievements::get_scribe_achievements))
        .route("/api/certificates/view/:scribe_id",   get(achievements::render_certificate))
        // Support tickets created from the app (admins read them via /api/admin/tickets)
        .route("/api/support/create",          post(admin::create_ticket))
        // AI, matching and notification services
        .route("/api/ai/parse-hall-ticket",    post(ai::parse_hall_ticket))
        .route("/api/recommendations",        post(matching::recommend_scribes))
        .route("/api/notifications/whatsapp", post(whatsapp::send_whatsapp_endpoint))
        // File storage (Cloudflare R2, or local uploads/ folder as a fallback)
        .route("/uploads/*path",               get(get_uploaded_file))
        .route("/api/storage/presigned-url",   post(storage::get_presigned_url))
        .route("/api/storage/upload",          post(storage::upload_base64))
        // Mobile app version / forced-update check
        .route("/api/system/version",          get(version::get_app_version))
        .layer(cors)
        .with_state(state);

    let port = std::env::var("PORT").unwrap_or("3000".to_string());
    let addr = format!("0.0.0.0:{}", port);
    
    tracing::info!("🦀 Anulekh Axum server running on {}", addr);
    
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
