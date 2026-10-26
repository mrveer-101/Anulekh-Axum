//! File storage: the app uploads files **directly** to Cloudflare R2 (or, in local development, to
//! this server's disk) using short-lived upload links. File bytes never pass through the JSON API.
//!
//! Flow (see docs/plans/APL.md in Anulekh-Native):
//! 1. `POST /api/storage/presigned-url` → [`get_presigned_url`]: checks the upload against the
//!    [`RULES`] for its `kind` (allowed types, max size), that the user exists and the per-IP rate
//!    limit, then returns a 15-minute PUT link with the content type and size signed into it.
//! 2. The app PUTs the file to that link (R2, or [`upload_direct`] locally).
//! 3. The app saves the returned `file_key` in Turso (e.g. on `chat_messages`).
//!
//! Two buckets: public kinds go to `R2_BUCKET_NAME` (served from `R2_PUBLIC_DOMAIN`); private kinds
//! (ID proofs, support screenshots) go to `R2_PRIVATE_BUCKET_NAME` and can only be opened by a
//! logged-in admin through [`get_private_file`] (5-minute signed view link).
//!
//! Other routes:
//! - `PUT /api/storage/upload-direct?key=…` → [`upload_direct`]: local-development stand-in for R2
//!   (only when R2 is not configured; accepts only keys handed out by step 1).
//! - `GET /api/admin/private-file?key=…` → [`get_private_file`] (admin cookie required).
//! - `POST /api/storage/upload` → [`upload_base64`]: legacy base64 upload, **disabled** unless
//!   `ALLOW_BASE64_UPLOAD=1` (local testing of old clients only).
//!
//! Environment variables:
//! - `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` – all three set → R2, else local disk.
//! - `R2_BUCKET_NAME` (default `anulekh-media`), `R2_PRIVATE_BUCKET_NAME` (default `anulekh-private`).
//! - `R2_PUBLIC_DOMAIN` – base of public file URLs, e.g. `https://media.anulekh.green-era.org`.
//! - `SERVER_URL`, `PORT` – base of local-mode URLs (default `http://localhost:<PORT or 3000>`).
//! - `ALLOW_BASE64_UPLOAD=1` – re-enables the legacy base64 route.

use axum::{
    body::Bytes,
    extract::{Json, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use aws_config::Region;
use aws_credential_types::Credentials;
use aws_sdk_s3::config::Builder as S3ConfigBuilder;
use aws_sdk_s3::presigning::PresigningConfig;
use aws_sdk_s3::Client as S3Client;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::AppState;

/// How long an upload link stays valid.
const UPLOAD_LINK_SECS: u64 = 15 * 60;
/// How long an admin's view link for a private file stays valid.
const VIEW_LINK_SECS: u64 = 5 * 60;
/// Upload links per IP per minute.
const RATE_LIMIT_PER_MIN: u32 = 30;
/// Local-disk folders for public and private files (local development only).
const LOCAL_PUBLIC_DIR: &str = "uploads";
const LOCAL_PRIVATE_DIR: &str = "uploads-private";

const MB: u64 = 1024 * 1024;

/// What may be uploaded for one `kind`: bucket, allowed MIME types (→ file extension) and max size.
pub struct UploadRule {
    pub kind: &'static str,
    pub private: bool,
    pub types: &'static [(&'static str, &'static str)],
    pub max_bytes: u64,
}

const IMAGES: &[(&str, &str)] = &[("image/jpeg", "jpg"), ("image/png", "png"), ("image/webp", "webp")];

/// The complete list of upload kinds. Anything not listed here is rejected.
pub const RULES: &[UploadRule] = &[
    UploadRule { kind: "chat_image", private: false, types: IMAGES, max_bytes: 10 * MB },
    UploadRule { kind: "chat_pdf", private: false, types: &[("application/pdf", "pdf")], max_bytes: 20 * MB },
    UploadRule {
        kind: "voice",
        private: false,
        types: &[("audio/mp4", "m4a"), ("audio/m4a", "m4a"), ("audio/x-m4a", "m4a"), ("audio/aac", "aac"),
                 ("audio/webm", "webm"), ("audio/ogg", "ogg"), ("audio/mpeg", "mp3")],
        max_bytes: 10 * MB,
    },
    UploadRule {
        kind: "assignment",
        private: false,
        types: &[("application/pdf", "pdf"), ("application/msword", "doc"),
                 ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", "docx"),
                 ("image/jpeg", "jpg"), ("image/png", "png")],
        max_bytes: 20 * MB,
    },
    UploadRule { kind: "avatar", private: false, types: IMAGES, max_bytes: 5 * MB },
    UploadRule {
        kind: "proof",
        private: true,
        types: &[("image/jpeg", "jpg"), ("image/png", "png"), ("application/pdf", "pdf")],
        max_bytes: 10 * MB,
    },
    UploadRule { kind: "ticket", private: true, types: &[("image/jpeg", "jpg"), ("image/png", "png")], max_bytes: 5 * MB },
];

/// Error response for the storage routes: JSON `{ "error": "..." }` with the given status.
pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

fn bad_request(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}

fn internal(e: impl ToString) -> ApiError {
    ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

// ── R2 configuration ──────────────────────────────────────────────────────────────────────────

/// R2 client plus bucket names and the public URL base.
pub struct R2Config {
    pub client: S3Client,
    pub bucket: String,
    pub private_bucket: String,
    pub public_domain: String,
}

/// Builds the object storage client from environment variables (Cloudflare R2, Google Cloud Storage,
/// Backblaze B2, or any S3-compatible service), or returns `None` (local-disk mode) when credentials
/// are missing or blank.
pub fn get_r2_config() -> Option<R2Config> {
    let access_key = env::var("STORAGE_ACCESS_KEY")
        .or_else(|_| env::var("R2_ACCESS_KEY_ID"))
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let secret_key = env::var("STORAGE_SECRET_KEY")
        .or_else(|_| env::var("R2_SECRET_ACCESS_KEY"))
        .ok()
        .filter(|s| !s.trim().is_empty())?;

    // If an explicit STORAGE_ENDPOINT or S3_ENDPOINT_URL is provided (e.g. https://storage.googleapis.com for GCP),
    // use it; otherwise build the Cloudflare R2 endpoint from R2_ACCOUNT_ID.
    let endpoint = if let Ok(ep) = env::var("STORAGE_ENDPOINT").or_else(|_| env::var("S3_ENDPOINT_URL")) {
        if !ep.trim().is_empty() {
            ep.trim_end_matches('/').to_string()
        } else {
            let account_id = env::var("R2_ACCOUNT_ID").ok().filter(|s| !s.trim().is_empty())?;
            format!("https://{}.r2.cloudflarestorage.com", account_id)
        }
    } else {
        let account_id = env::var("R2_ACCOUNT_ID").ok().filter(|s| !s.trim().is_empty())?;
        format!("https://{}.r2.cloudflarestorage.com", account_id)
    };

    let bucket = env::var("STORAGE_BUCKET_NAME")
        .or_else(|_| env::var("R2_BUCKET_NAME"))
        .unwrap_or_else(|_| "anulekh-media".to_string());
    let private_bucket = env::var("STORAGE_PRIVATE_BUCKET_NAME")
        .or_else(|_| env::var("R2_PRIVATE_BUCKET_NAME"))
        .unwrap_or_else(|_| "anulekh-private".to_string());
    let region = env::var("STORAGE_REGION").unwrap_or_else(|_| "auto".to_string());

    let public_domain = env::var("STORAGE_PUBLIC_DOMAIN")
        .or_else(|_| env::var("R2_PUBLIC_DOMAIN"))
        .unwrap_or_else(|_| format!("{}/{}", endpoint, bucket));

    let config = S3ConfigBuilder::new()
        .region(Region::new(region))
        .endpoint_url(&endpoint)
        .credentials_provider(Credentials::new(access_key, secret_key, None, None, "s3-storage"))
        .force_path_style(true)
        .build();

    Some(R2Config {
        client: S3Client::from_conf(config),
        bucket,
        private_bucket,
        public_domain: public_domain.trim_end_matches('/').to_string(),
    })
}

/// Base URL of this server, used for local-mode links.
fn server_url() -> String {
    let port = env::var("PORT").unwrap_or_else(|_| "3000".to_string());
    if let Ok(url) = env::var("SERVER_URL") {
        if !url.trim().is_empty() {
            return url.trim_end_matches('/').to_string();
        }
    }
    if let Ok(url) = env::var("RENDER_EXTERNAL_URL") {
        if !url.trim().is_empty() {
            return url.trim_end_matches('/').to_string();
        }
    }
    format!("http://localhost:{}", port)
}

// ── Small helpers ─────────────────────────────────────────────────────────────────────────────

/// MIME type without parameters, lower-cased (`audio/webm;codecs=opus` → `audio/webm`).
fn normalize_mime(mime: &str) -> String {
    mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// User ids are generated by the backend; anything else could be used to build odd paths.
fn is_safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A stored key looks like `<kind>/<user>/<uuid>.<ext>` (optionally prefixed `r2p:`); no `..`.
fn is_safe_key(key: &str) -> bool {
    !key.is_empty() && !key.contains("..") && !key.starts_with('/')
        && key.chars().all(|c| c.is_ascii_alphanumeric() || "/_-.".contains(c))
}

fn rule_for_kind(kind: &str) -> Option<&'static UploadRule> {
    RULES.iter().find(|r| r.kind == kind)
}

/// Content type for serving a local file, from its extension.
pub fn mime_for_path(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "webm" => "audio/webm",
        "ogg" => "audio/ogg",
        "mp3" => "audio/mpeg",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        _ => "application/octet-stream",
    }
}

/// First address in `X-Forwarded-For` (Render puts the client there), else "local".
fn client_ip(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "local".to_string())
}

/// Fixed one-minute window per IP. Returns false once the IP is over the limit.
fn within_rate_limit(state: &AppState, ip: &str) -> bool {
    let mut hits = state.upload_hits.lock().unwrap();
    let now = Instant::now();
    // Forget old windows so the map cannot grow forever.
    hits.retain(|_, (start, _)| now.duration_since(*start) < Duration::from_secs(60));
    let entry = hits.entry(ip.to_string()).or_insert((now, 0));
    entry.1 += 1;
    entry.1 <= RATE_LIMIT_PER_MIN
}

// ── 1. Upload link ────────────────────────────────────────────────────────────────────────────

/// Body of `POST /api/storage/presigned-url`.
#[derive(Deserialize)]
pub struct PresignedUrlRequest {
    pub kind: String,
    pub content_type: String,
    pub size_bytes: u64,
    pub user_id: String,
}

/// Response: where to PUT, the key to store, the public URL (null for private kinds), how the
/// file is stored (`r2` | `local`), and the exact `Content-Type` header the PUT must send.
#[derive(Serialize)]
pub struct PresignedUrlResponse {
    pub upload_url: String,
    pub file_key: String,
    pub public_url: Option<String>,
    pub storage_type: String,
    pub content_type: String,
    pub private: bool,
}

/// POST /api/storage/presigned-url
pub async fn get_presigned_url(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<PresignedUrlRequest>,
) -> Result<Json<PresignedUrlResponse>, ApiError> {
    // Validate the request against the rules for its kind.
    let rule = rule_for_kind(&req.kind).ok_or_else(|| bad_request("Unknown upload kind"))?;
    let content_type = normalize_mime(&req.content_type);
    let ext = rule
        .types
        .iter()
        .find(|(mime, _)| *mime == content_type)
        .map(|(_, ext)| *ext)
        .ok_or_else(|| bad_request(format!("File type {} is not allowed here", content_type)))?;
    if req.size_bytes == 0 || req.size_bytes > rule.max_bytes {
        return Err(bad_request(format!("File must be smaller than {} MB", rule.max_bytes / MB)));
    }
    if !is_safe_id(&req.user_id) {
        return Err(bad_request("Invalid user"));
    }
    if !within_rate_limit(&state, &client_ip(&headers)) {
        return Err(ApiError(StatusCode::TOO_MANY_REQUESTS, "Too many uploads, please wait a minute".into()));
    }

    // Only existing accounts may upload (not real auth, but stops random callers).
    let mut rows = state.db.query("SELECT id FROM users WHERE id = ?1", [req.user_id.clone()]).await.map_err(internal)?;
    if rows.next().await.map_err(internal)?.is_none() {
        return Err(ApiError(StatusCode::FORBIDDEN, "Unknown user".into()));
    }

    let file_key = format!("{}/{}/{}.{}", rule.kind, req.user_id, Uuid::new_v4(), ext);

    // R2: presign a PUT with the type and exact size signed in, so R2 refuses anything else.
    if let Some(r2) = get_r2_config() {
        let bucket = if rule.private { &r2.private_bucket } else { &r2.bucket };
        let presigned = r2
            .client
            .put_object()
            .bucket(bucket)
            .key(&file_key)
            .content_type(&content_type)
            .content_length(req.size_bytes as i64)
            .presigned(PresigningConfig::expires_in(Duration::from_secs(UPLOAD_LINK_SECS)).map_err(internal)?)
            .await
            .map_err(internal)?;
        return Ok(Json(PresignedUrlResponse {
            upload_url: presigned.uri().to_string(),
            public_url: (!rule.private).then(|| format!("{}/{}", r2.public_domain, file_key)),
            file_key,
            storage_type: "r2".into(),
            content_type,
            private: rule.private,
        }));
    }

    // Local development: remember the expected upload, then accept it at /api/storage/upload-direct.
    state.pending_uploads.lock().unwrap().insert(
        file_key.clone(),
        (content_type.clone(), req.size_bytes, rule.private, Instant::now()),
    );
    let base = server_url();
    Ok(Json(PresignedUrlResponse {
        upload_url: format!("{}/api/storage/upload-direct?key={}", base, file_key),
        public_url: (!rule.private).then(|| format!("{}/uploads/{}", base, file_key)),
        file_key,
        storage_type: "local".into(),
        content_type,
        private: rule.private,
    }))
}

// ── 2. Local-development upload target ────────────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct KeyQuery {
    pub key: String,
}

/// PUT /api/storage/upload-direct?key=… — local disk stand-in for R2 (404 when R2 is configured).
/// Accepts only keys issued by [`get_presigned_url`] in the last 15 minutes, with the same type
/// and size, exactly once.
pub async fn upload_direct(
    State(state): State<Arc<AppState>>,
    Query(q): Query<KeyQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    if get_r2_config().is_some() {
        return Err(ApiError(StatusCode::NOT_FOUND, "Not available".into()));
    }
    let (content_type, size, private, issued) = state
        .pending_uploads
        .lock()
        .unwrap()
        .remove(&q.key)
        .ok_or_else(|| ApiError(StatusCode::FORBIDDEN, "Upload link not valid".into()))?;

    let sent_type = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(normalize_mime);
    if issued.elapsed() > Duration::from_secs(UPLOAD_LINK_SECS)
        || sent_type.as_deref() != Some(content_type.as_str())
        || body.len() as u64 != size
    {
        return Err(ApiError(StatusCode::FORBIDDEN, "Upload does not match the link".into()));
    }

    let path = Path::new(if private { LOCAL_PRIVATE_DIR } else { LOCAL_PUBLIC_DIR }).join(&q.key);
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(internal)?;
    }
    tokio::fs::write(&path, &body).await.map_err(internal)?;
    Ok(Json(json!({ "ok": true })))
}

// ── 3. Admin-only access to private files ─────────────────────────────────────────────────────

/// GET /api/admin/private-file?key=… — for a logged-in admin: redirects to a 5-minute signed R2
/// link (or serves the local file). `key` may carry the `r2p:` prefix used in `profiles` columns.
pub async fn get_private_file(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<KeyQuery>,
) -> Response {
    if let Err(e) = crate::admin_auth::verify_admin(&state, &headers) {
        return e.into_response();
    }
    let key = q.key.trim_start_matches("r2p:");
    let kind = key.split('/').next().unwrap_or("");
    if !is_safe_key(key) || !rule_for_kind(kind).map(|r| r.private).unwrap_or(false) {
        return bad_request("Invalid key").into_response();
    }

    if let Some(r2) = get_r2_config() {
        let signed = match PresigningConfig::expires_in(Duration::from_secs(VIEW_LINK_SECS)) {
            Ok(cfg) => r2.client.get_object().bucket(&r2.private_bucket).key(key).presigned(cfg).await,
            Err(e) => return internal(e).into_response(),
        };
        return match signed {
            Ok(req) => Redirect::temporary(req.uri()).into_response(),
            Err(e) => internal(e).into_response(),
        };
    }

    let path: PathBuf = Path::new(LOCAL_PRIVATE_DIR).join(key);
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, mime_for_path(key)), (header::CACHE_CONTROL, "private, no-store")], bytes).into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "File not found").into_response(),
    }
}

/// True when `path` (from `GET /uploads/*path`) is a safe relative public path.
pub fn is_safe_public_path(path: &str) -> bool {
    is_safe_key(path)
}

// ── Legacy base64 upload (disabled by default) ────────────────────────────────────────────────

/// Body of the legacy `POST /api/storage/upload`.
#[derive(Deserialize)]
pub struct UploadDirectRequest {
    pub folder: Option<String>,
    pub file_ext: Option<String>,
    pub content_type: Option<String>,
    pub file_base64: String,
}

#[derive(Serialize)]
pub struct UploadResponse {
    pub public_url: String,
    pub file_key: String,
    pub storage_type: String,
}

/// POST /api/storage/upload — legacy base64 upload into the public bucket / `./uploads`.
/// Returns 404 unless `ALLOW_BASE64_UPLOAD=1`, because it loads the whole file into server memory.
pub async fn upload_base64(Json(payload): Json<UploadDirectRequest>) -> Result<Json<UploadResponse>, ApiError> {
    if env::var("ALLOW_BASE64_UPLOAD").map(|v| v != "1").unwrap_or(true) {
        return Err(ApiError(StatusCode::NOT_FOUND, "Base64 upload is disabled; use /api/storage/presigned-url".into()));
    }
    let folder = payload.folder.unwrap_or_else(|| "general".to_string());
    let ext = payload.file_ext.unwrap_or_else(|| "bin".to_string()).trim_start_matches('.').to_string();
    if !is_safe_id(&folder) || !is_safe_id(&ext) {
        return Err(bad_request("Invalid folder or extension"));
    }
    let content_type = payload.content_type.unwrap_or_else(|| "application/octet-stream".to_string());
    let file_key = format!("{}/{}.{}", folder, Uuid::new_v4(), ext);

    // Accept raw base64 or a full data: URI.
    let clean = payload.file_base64.split_once(',').map(|(_, b)| b).unwrap_or(&payload.file_base64);
    let bytes = BASE64.decode(clean.trim()).map_err(|e| bad_request(format!("Invalid base64: {}", e)))?;

    if let Some(r2) = get_r2_config() {
        r2.client
            .put_object()
            .bucket(&r2.bucket)
            .key(&file_key)
            .content_type(&content_type)
            .body(aws_sdk_s3::primitives::ByteStream::from(bytes))
            .send()
            .await
            .map_err(|e| internal(format!("R2 upload failed: {}", e)))?;
        return Ok(Json(UploadResponse {
            public_url: format!("{}/{}", r2.public_domain, file_key),
            file_key,
            storage_type: "r2".into(),
        }));
    }

    let path = Path::new(LOCAL_PUBLIC_DIR).join(&file_key);
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(internal)?;
    }
    tokio::fs::write(&path, bytes).await.map_err(internal)?;
    Ok(Json(UploadResponse {
        public_url: format!("{}/uploads/{}", server_url(), file_key),
        file_key,
        storage_type: "local".into(),
    }))
}
