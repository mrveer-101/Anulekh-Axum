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

pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

pub struct R2Config {
    pub client: S3Client,
    pub bucket: String,
    pub public_domain: String,
}

pub fn get_r2_config() -> Option<R2Config> {
    let account_id = env::var("R2_ACCOUNT_ID").ok().filter(|s| !s.trim().is_empty())?;
    let access_key = env::var("R2_ACCESS_KEY_ID").ok().filter(|s| !s.trim().is_empty())?;
    let secret_key = env::var("R2_SECRET_ACCESS_KEY").ok().filter(|s| !s.trim().is_empty())?;
    let bucket = env::var("R2_BUCKET_NAME").unwrap_or_else(|_| "anulekh-media".to_string());
    let public_domain = env::var("R2_PUBLIC_DOMAIN")
        .unwrap_or_else(|_| format!("https://{}.r2.cloudflarestorage.com/{}", account_id, bucket));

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

#[derive(Deserialize)]
pub struct PresignedUrlRequest {
    pub folder: Option<String>,
    pub file_ext: Option<String>,
    pub content_type: Option<String>,
}

#[derive(Serialize)]
pub struct PresignedUrlResponse {
    pub upload_url: String,
    pub public_url: String,
    pub file_key: String,
    pub storage_type: String, // "r2" | "local"
}

/// POST /api/storage/presigned-url
/// Returns a temporary presigned PUT URL for Cloudflare R2, or a fallback endpoint if R2 is not configured.
pub async fn get_presigned_url(
    Json(payload): Json<PresignedUrlRequest>,
) -> Result<Json<PresignedUrlResponse>, ApiError> {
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

/// POST /api/storage/upload
/// Accepts base64 data and uploads directly to R2 (or saves to local disk in dev mode)
pub async fn upload_base64(
    Json(payload): Json<UploadDirectRequest>,
) -> Result<Json<UploadResponse>, ApiError> {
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

    let bytes = BASE64
        .decode(base64_clean.trim())
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("Invalid base64: {}", e)))?;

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
