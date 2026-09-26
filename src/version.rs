use axum::{response::IntoResponse, Json};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct AppVersionResponse {
    pub latest_version: String,
    pub latest_version_code: u32,
    pub min_supported_version: String,
    pub min_supported_version_code: u32,
    pub force_update: bool,
    pub title: String,
    pub message: String,
    pub features: Vec<String>,
    pub play_store_url: String,
    pub market_url: String,
}

pub async fn get_app_version() -> impl IntoResponse {
    let latest_version = std::env::var("LATEST_VERSION").unwrap_or_else(|_| "1.0.2".to_string());
    let latest_version_code = std::env::var("LATEST_VERSION_CODE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);

    let min_supported_version =
        std::env::var("MIN_SUPPORTED_VERSION").unwrap_or_else(|_| "1.0.1".to_string());
    let min_supported_version_code = std::env::var("MIN_SUPPORTED_VERSION_CODE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2);

    let force_update = std::env::var("FORCE_UPDATE")
        .map(|v| v.to_lowercase() == "true" || v == "1")
        .unwrap_or(false);

    let play_store_url = std::env::var("PLAY_STORE_URL").unwrap_or_else(|_| {
        "https://play.google.com/store/apps/details?id=com.celestialsteam.anulekh".to_string()
    });

    let market_url = std::env::var("MARKET_URL")
        .unwrap_or_else(|_| "market://details?id=com.celestialsteam.anulekh".to_string());

    let features = vec![
        "🎙️ Voice Notes: Record and stream voice audio messages directly in chat.".to_string(),
        "📎 Media & Docs: Share images, disability certificates, and hall tickets seamlessly.".to_string(),
        "⚡ Performance: Upgraded Turso + Cloudflare R2 hybrid architecture for lightning-fast speeds.".to_string(),
        "🛡️ Accessibility: Improved text readability and screen reader compliance.".to_string(),
    ];

    let response = AppVersionResponse {
        latest_version,
        latest_version_code,
        min_supported_version,
        min_supported_version_code,
        force_update,
        title: "Exciting New Update Available! 🚀".to_string(),
        message: "Anulekh 1.1 is here with voice notes, file attachments, and stability improvements.".to_string(),
        features,
        play_store_url,
        market_url,
    };

    Json(response)
}
