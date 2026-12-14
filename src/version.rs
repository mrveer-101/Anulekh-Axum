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
    pub app_store_url: String,
    pub app_store_scheme_url: String,
    pub ios_latest_version: String,
    pub ios_min_supported_version: String,
    pub ios_latest_build_number: u32,
}

pub async fn get_app_version() -> impl IntoResponse {
    let latest_version = std::env::var("LATEST_VERSION").unwrap_or_else(|_| "1.2.6".to_string());
    let latest_version_code = std::env::var("LATEST_VERSION_CODE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(11);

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

    let app_store_url = std::env::var("APP_STORE_URL")
        .unwrap_or_else(|_| "https://apps.apple.com/in/app/anulekh/id6821392459".to_string());

    let app_store_scheme_url = std::env::var("APP_STORE_SCHEME_URL")
        .unwrap_or_else(|_| "itms-apps://apps.apple.com/app/id6821392459".to_string());

    let ios_latest_version =
        std::env::var("IOS_LATEST_VERSION").unwrap_or_else(|_| "1.2.6".to_string());
    let ios_min_supported_version =
        std::env::var("IOS_MIN_SUPPORTED_VERSION").unwrap_or_else(|_| "1.2.0".to_string());
    let ios_latest_build_number = std::env::var("IOS_LATEST_BUILD_NUMBER")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(11);

    let features = vec![
        "🔐 Google Sign-In: Fast, verified sign-in across Android, iOS, and Web.".to_string(),
        "📧 Optional Email & Verification: Add or verify your email anytime in Settings.".to_string(),
        "⚡ Faster Performance: Cached profile photos, chat images, and smoother navigation.".to_string(),
        "🎙️ Smarter Voice Assistant: Improved speech-to-text accuracy and cleaner notifications.".to_string(),
    ];

    let response = AppVersionResponse {
        latest_version,
        latest_version_code,
        min_supported_version,
        min_supported_version_code,
        force_update,
        title: "Update Available: Anulekh 1.2.6 🚀".to_string(),
        message: "Anulekh 1.2.6 is here with an improved Date of Birth selector, Google Sign-In, faster caching, and smoother performance.".to_string(),
        features,
        play_store_url,
        market_url,
        app_store_url,
        app_store_scheme_url,
        ios_latest_version,
        ios_min_supported_version,
        ios_latest_build_number,
    };

    Json(response)
}
