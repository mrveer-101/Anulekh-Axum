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

pub struct AppState {
    pub db: db::DbEngine,
    pub otps: Mutex<HashMap<String, (String, String, Instant)>>,
    pub admin_sessions: Mutex<HashSet<String>>,
}

impl AppState {
    pub fn conn(&self) -> libsql::Connection {
        self.db.connect()
    }
}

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

async fn get_uploaded_file(
    axum::extract::Path(path): axum::extract::Path<String>,
) -> impl axum::response::IntoResponse {
    use axum::response::IntoResponse;
    let clean_path = path.replace("..", "");
    let full_path = std::path::Path::new("uploads").join(&clean_path);
    if let Ok(bytes) = tokio::fs::read(&full_path).await {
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

async fn async_main() {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt::init();

    // Initialize Turso/SQLite Database engine
    let db = db::get_db().await;

    // Run schema migrations on startup (CREATE TABLE IF NOT EXISTS)
    db::run_migrations(&db).await;

    // Start background keepalive ping task to prevent Turso Hrana stream timeouts
    db::start_keepalive(db.clone());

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

    let app = Router::new()
        .route("/",                           get(admin::index))
        .route("/logo.png",                   get(get_logo))
        .route("/api/logo.png",               get(get_logo))
        .route("/api/admin/login",            post(admin_auth::login))
        .route("/api/admin/logout",           post(admin_auth::logout))
        .route("/api/admin/check-auth",       get(admin_auth::check_auth))
        .route("/api/auth/signup",            post(auth::signup))
        .route("/api/auth/signin",            post(auth::signin))
        .route("/api/auth/send-otp",          post(auth::send_otp))
        .route("/api/auth/verify-otp-signup", post(auth::verify_otp_signup))
        .route("/api/auth/delete-account",     post(auth::delete_account))
        .route("/api/auth/forgot-password",    post(auth::forgot_password))
        .route("/api/auth/reset-password",     post(auth::reset_password))
        .route("/api/auth/google-login",       post(auth::google_login))
        .route("/api/query",                  post(query::database_query))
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
        .route("/api/admin/sos-pool",          get(sos::get_city_sos_pool))
        .route("/api/sos/claim",               post(sos::claim_sos))
        .route("/api/scribe/achievements/:scribe_id", get(achievements::get_scribe_achievements))
        .route("/api/certificates/view/:scribe_id",   get(achievements::render_certificate))
        .route("/api/support/create",          post(admin::create_ticket))
        .route("/api/ai/parse-hall-ticket",    post(ai::parse_hall_ticket))
        .route("/api/recommendations",        post(matching::recommend_scribes))
        .route("/api/notifications/whatsapp", post(whatsapp::send_whatsapp_endpoint))
        .route("/uploads/*path",               get(get_uploaded_file))
        .route("/api/storage/presigned-url",   post(storage::get_presigned_url))
        .route("/api/storage/upload",          post(storage::upload_base64))
        .route("/api/system/version",          get(version::get_app_version))
        .layer(cors)
        .with_state(state);

    let port = std::env::var("PORT").unwrap_or("3000".to_string());
    let addr = format!("0.0.0.0:{}", port);
    
    tracing::info!("🦀 Anulekh Axum server running on {}", addr);
    
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
