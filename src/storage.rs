//! File storage for uploads (profile documents, chat media, hall tickets, ...): Cloudflare R2 with a
//! local-disk fallback.
//!
//! Routes (see `main.rs`):
//! - `POST /api/storage/presigned-url` → [`get_presigned_url`]: a 15-minute presigned R2 PUT URL the
//!   client uploads to directly.
//! - `POST /api/storage/upload` → [`upload_base64`]: the server decodes base64 and stores the file.
//!
//! Files are named `<folder>/<uuid>.<ext>`. When R2 is not configured, files go to `./uploads/`
//! and are served by `GET /uploads/*path` (`get_uploaded_file` in `main.rs`).
//!
//! Environment variables:
//! - `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` – all three must be set and
//!   non-blank to use R2; otherwise the local fallback is used.
//! - `R2_BUCKET_NAME` – bucket (default `anulekh-media`).
//! - `R2_PUBLIC_DOMAIN` – base of returned public URLs (default
//!   `https://<account>.r2.cloudflarestorage.com/<bucket>`).
//! - `SERVER_URL`, `PORT` – base of local-fallback URLs (default `http://localhost:<PORT or 3000>`).
//!
//! No database tables are touched. Neither route checks authentication, and the `folder` value
//! from the client is used in the key / local path as given (only leading/trailing `/` trimmed).

use axum::{
    extract::Json,
    http::StatusCode,
    response::{IntoResponse, Response},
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
use std::path::Path;
use std::time::Duration;
use uuid::Uuid;

/// Error response for the storage routes: JSON `{ "error": "..." }` with the given status.
pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

/// A ready-to-use R2 (S3-compatible) client plus where uploaded files are published.
pub struct R2Config {
    /// S3 client pointed at the account's R2 endpoint (region `auto`, path-style URLs).
    pub client: S3Client,
    /// Target bucket name.
    pub bucket: String,
    /// Public URL prefix for uploaded objects (no trailing slash).
    pub public_domain: String,
}

/// Builds the R2 client from the `R2_*` environment variables, or returns `None` when any of the
/// account id / access key / secret is missing or blank (callers then use local storage).
/// Called on every request; nothing is cached.
pub fn get_r2_config() -> Option<R2Config> {
    let account_id = env::var("R2_ACCOUNT_ID").ok().filter(|s| !s.trim().is_empty())?;
    let access_key = env::var("R2_ACCESS_KEY_ID").ok().filter(|s| !s.trim().is_empty())?;
    let secret_key = env::var("R2_SECRET_ACCESS_KEY").ok().filter(|s| !s.trim().is_empty())?;
    let bucket = env::var("R2_BUCKET_NAME").unwrap_or_else(|_| "anulekh-media".to_string());
    let public_domain = env::var("R2_PUBLIC_DOMAIN")
        .unwrap_or_else(|_| format!("https://{}.r2.cloudflarestorage.com/{}", account_id, bucket));

    // R2 speaks the S3 API at https://<account_id>.r2.cloudflarestorage.com.
    let endpoint_url = format!("https://{}.r2.cloudflarestorage.com", account_id);
    let creds = Credentials::new(access_key, secret_key, None, None, "r2");

    let config = S3ConfigBuilder::new()
        .region(Region::new("auto"))
        .endpoint_url(endpoint_url)
        .credentials_provider(creds)
        .force_path_style(true)
        .build();

    Some(R2Config {
        client: S3Client::from_conf(config),
        bucket,
        public_domain: public_domain.trim_end_matches('/').to_string(),
    })
}

/// Request body of `POST /api/storage/presigned-url`.
#[derive(Deserialize)]
pub struct PresignedUrlRequest {
    /// Key prefix (default `general`), file extension without or with a leading dot (default `bin`) and
    /// MIME type sent as the object's Content-Type (default `application/octet-stream`).
    pub folder: Option<String>,
    pub file_ext: Option<String>,
    pub content_type: Option<String>,
}

/// Response of `POST /api/storage/presigned-url`.
#[derive(Serialize)]
pub struct PresignedUrlResponse {
    /// Where to `PUT` the file bytes (valid for 15 minutes on R2).
    pub upload_url: String,
    /// URL the file will be readable at once uploaded.
    pub public_url: String,
    /// Object key, `<folder>/<uuid>.<ext>`.
    pub file_key: String,
    pub storage_type: String, // "r2" | "local"
}

/// POST /api/storage/presigned-url
/// Returns a temporary presigned PUT URL for Cloudflare R2, or a fallback endpoint if R2 is not configured.
pub async fn get_presigned_url(
    Json(payload): Json<PresignedUrlRequest>,
) -> Result<Json<PresignedUrlResponse>, ApiError> {
    // Defaults for any missing fields, then a fresh UUID file name under the folder.
    let folder = payload.folder.unwrap_or_else(|| "general".to_string());
    let ext = payload
        .file_ext
        .unwrap_or_else(|| "bin".to_string())
        .trim_start_matches('.')
        .to_string();
    let content_type = payload
        .content_type
        .unwrap_or_else(|| "application/octet-stream".to_string());

    let filename = format!("{}.{}", Uuid::new_v4(), ext);
    let file_key = format!("{}/{}", folder.trim_matches('/'), filename);

    // R2 configured: presign a PUT for this key and content type, valid for 900 seconds.
    if let Some(r2) = get_r2_config() {
        let presigning_config = PresigningConfig::expires_in(Duration::from_secs(900))
            .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let presigned_req = r2
            .client
            .put_object()
            .bucket(&r2.bucket)
            .key(&file_key)
            .content_type(&content_type)
            .presigned(presigning_config)
            .await
            .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let upload_url = presigned_req.uri().to_string();
        let public_url = format!("{}/{}", r2.public_domain, file_key);

        Ok(Json(PresignedUrlResponse {
            upload_url,
            public_url,
            file_key,
            storage_type: "r2".to_string(),
        }))
    } else {
        // Fallback for local development if R2 credentials are not set in .env
        let port = env::var("PORT").unwrap_or_else(|_| "3000".to_string());
        let base_url = env::var("SERVER_URL").unwrap_or_else(|_| format!("http://localhost:{}", port));
        // Note: no `/api/storage/upload-direct` route is registered in main.rs, so this upload URL does
        // not currently accept uploads; local-mode clients need `POST /api/storage/upload` instead.
        let upload_url = format!("{}/api/storage/upload-direct?key={}", base_url, file_key);
        let public_url = format!("{}/uploads/{}", base_url, file_key);

        Ok(Json(PresignedUrlResponse {
            upload_url,
            public_url,
            file_key,
            storage_type: "local".to_string(),
        }))
    }
}

/// Request body of `POST /api/storage/upload`.
#[derive(Deserialize)]
pub struct UploadDirectRequest {
    /// Same meaning and defaults as in [`PresignedUrlRequest`].
    pub folder: Option<String>,
    pub file_ext: Option<String>,
    pub content_type: Option<String>,
    /// File contents as base64, optionally with a `data:<mime>;base64,` prefix.
    pub file_base64: String,
}

/// Response of `POST /api/storage/upload`.
#[derive(Serialize)]
pub struct UploadResponse {
    /// Readable URL of the stored file, its object key, and `"r2"` or `"local"`.
    pub public_url: String,
    pub file_key: String,
    pub storage_type: String,
}

/// POST /api/storage/upload
/// Accepts base64 data and uploads directly to R2 (or saves to local disk in dev mode)
pub async fn upload_base64(
    Json(payload): Json<UploadDirectRequest>,
) -> Result<Json<UploadResponse>, ApiError> {
    // Defaults for any missing fields, then a fresh UUID file name under the folder.
    let folder = payload.folder.unwrap_or_else(|| "general".to_string());
    let ext = payload
        .file_ext
        .unwrap_or_else(|| "bin".to_string())
        .trim_start_matches('.')
        .to_string();
    let content_type = payload
        .content_type
        .unwrap_or_else(|| "application/octet-stream".to_string());

    let filename = format!("{}.{}", Uuid::new_v4(), ext);
    let file_key = format!("{}/{}", folder.trim_matches('/'), filename);

    // Strip optional data: URI prefix if present (e.g. data:image/png;base64,...)
    let base64_clean = if let Some(idx) = payload.file_base64.find(',') {
        &payload.file_base64[idx + 1..]
    } else {
        &payload.file_base64
    };

    // Invalid base64 → 400.
    let bytes = BASE64
        .decode(base64_clean.trim())
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("Invalid base64: {}", e)))?;

    // R2 configured: upload the bytes in one PutObject call (failure → 500).
    if let Some(r2) = get_r2_config() {
        r2.client
            .put_object()
            .bucket(&r2.bucket)
            .key(&file_key)
            .content_type(&content_type)
            .body(aws_sdk_s3::primitives::ByteStream::from(bytes))
            .send()
            .await
            .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("R2 upload failed: {}", e)))?;

        let public_url = format!("{}/{}", r2.public_domain, file_key);
        Ok(Json(UploadResponse {
            public_url,
            file_key,
            storage_type: "r2".to_string(),
        }))
    } else {
        // Save to local uploads/ directory
        let local_dir = Path::new("uploads").join(folder.trim_matches('/'));
        tokio::fs::create_dir_all(&local_dir)
            .await
            .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let file_path = Path::new("uploads").join(&file_key);
        tokio::fs::write(&file_path, bytes)
            .await
            .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let port = env::var("PORT").unwrap_or_else(|_| "3000".to_string());
        let base_url = env::var("SERVER_URL").unwrap_or_else(|_| format!("http://localhost:{}", port));
        let public_url = format!("{}/uploads/{}", base_url, file_key);

        Ok(Json(UploadResponse {
            public_url,
            file_key,
            storage_type: "local".to_string(),
        }))
    }
}
