//! Admin authentication for the web dashboard.
//!
//! Routes served:
//! - `POST /api/admin/login`      – [`login`]: check credentials, issue a session token.
//! - `POST /api/admin/logout`     – [`logout`]: forget the token and clear the cookie.
//! - `GET  /api/admin/check-auth` – [`check_auth`]: tell the dashboard whether it is logged in.
//!
//! There is a single admin account configured through environment variables
//! (no database table). Sessions are random UUID tokens kept in
//! `AppState::admin_sessions` (memory only), so all admins are logged out when
//! the server restarts. The 24-hour cookie `Max-Age` is the only expiry; the
//! server itself never expires a token.
//!
//! Other admin handlers (in `admin.rs`) call [`verify_admin`] to protect themselves.
//!
//! Environment variables:
//! - `ADMIN_USERNAME` – admin login name (default `admin`).
//! - `ADMIN_PASSWORD` – required; login fails with 500 if it is unset or blank.

use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;
use crate::AppState;

/// Error type for admin auth: (HTTP status, message), rendered as `{ "error": "..." }`.
/// Fields are public so `admin.rs` can convert it into its `(StatusCode, String)` errors.
pub struct ApiError(pub StatusCode, pub String);

impl IntoResponse for ApiError {
    /// Serialises the error as a JSON body with the stored status code.
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

/// Body of `POST /api/admin/login`.
#[derive(Deserialize)]
pub struct AdminLoginPayload {
    /// Compared (after trimming) with `ADMIN_USERNAME`.
    pub username: String,
    /// Compared exactly with `ADMIN_PASSWORD`.
    pub password: String,
}

/// Successful login response.
#[derive(Serialize)]
pub struct AdminLoginResponse {
    /// Always `true` (failures return an `ApiError` instead).
    pub success: bool,
    /// Session token; send it back as `X-Admin-Token`, `Authorization: Bearer`, or the cookie.
    pub token: String,
    /// The configured admin username.
    pub username: String,
}

/// `POST /api/admin/login` – checks the admin credentials and starts a session.
///
/// On success, a new UUID token is added to `AppState::admin_sessions`, set as
/// an `admin_session` cookie (HttpOnly, SameSite=Lax, 24 h) and also returned in
/// the JSON body for clients that send it in a header.
///
/// Errors: `500` if `ADMIN_PASSWORD` is not configured; `401` for wrong credentials.
pub async fn login(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<AdminLoginPayload>,
) -> Result<impl IntoResponse, ApiError> {
    // Load expected credentials from the environment (password is mandatory).
    let expected_username = std::env::var("ADMIN_USERNAME").unwrap_or_else(|_| "admin".to_string());
    let expected_password = match std::env::var("ADMIN_PASSWORD") {
        Ok(pass) if !pass.trim().is_empty() => pass,
        _ => {
            return Err(ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "ADMIN_PASSWORD environment variable is not configured in Render environment settings.".to_string(),
            ));
        }
    };

    if payload.username.trim() != expected_username || payload.password != expected_password {
        return Err(ApiError(StatusCode::UNAUTHORIZED, "Invalid admin username or password".to_string()));
    }

    // Issue a random session token and remember it in memory.
    let token = Uuid::new_v4().to_string();
    {
        let mut sessions = state.admin_sessions.lock().unwrap();
        sessions.insert(token.clone());
    }

    // Also hand the token to the browser as a cookie so the dashboard is authenticated automatically.
    let cookie_header = format!(
        "admin_session={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=86400",
        token
    );

    let mut headers = HeaderMap::new();
    headers.insert(header::SET_COOKIE, cookie_header.parse().unwrap());

    let body = Json(AdminLoginResponse {
        success: true,
        token,
        username: expected_username,
    });

    Ok((headers, body))
}

/// `POST /api/admin/logout` – removes the caller's token (if any) from the session
/// set and expires the `admin_session` cookie. Always succeeds with `{ "success": true }`.
pub async fn logout(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    if let Some(token) = extract_admin_token(&headers) {
        let mut sessions = state.admin_sessions.lock().unwrap();
        sessions.remove(&token);
    }

    let cookie_header = "admin_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0";
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(header::SET_COOKIE, cookie_header.parse().unwrap());

    Ok((resp_headers, Json(serde_json::json!({ "success": true }))))
}

/// `GET /api/admin/check-auth` – returns `{ "authenticated": true, "username": ... }`
/// for a valid session, otherwise `401` from [`verify_admin`].
pub async fn check_auth(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    verify_admin(&state, &headers)?;
    let username = std::env::var("ADMIN_USERNAME").unwrap_or_else(|_| "admin".to_string());
    Ok(Json(serde_json::json!({ "authenticated": true, "username": username })))
}

/// Finds the admin session token in a request, checking in order:
/// 1. the `X-Admin-Token` header,
/// 2. `Authorization: Bearer <token>`,
/// 3. the `admin_session` cookie.
///
/// Returns `None` if none of them is present.
pub fn extract_admin_token(headers: &HeaderMap) -> Option<String> {
    // 1. Custom header.
    if let Some(val) = headers.get("X-Admin-Token") {
        if let Ok(s) = val.to_str() {
            if !s.trim().is_empty() {
                return Some(s.trim().to_string());
            }
        }
    }

    // 2. Standard bearer token.
    if let Some(val) = headers.get(header::AUTHORIZATION) {
        if let Ok(s) = val.to_str() {
            if s.starts_with("Bearer ") {
                return Some(s[7..].trim().to_string());
            }
        }
    }

    // 3. Cookie set by `login` (scan the `;`-separated cookie list).
    if let Some(val) = headers.get(header::COOKIE) {
        if let Ok(s) = val.to_str() {
            for part in s.split(';') {
                let p = part.trim();
                if p.starts_with("admin_session=") {
                    return Some(p["admin_session=".len()..].to_string());
                }
            }
        }
    }

    None
}

/// Guard used by admin handlers: succeeds only if the request carries a token
/// that is in `AppState::admin_sessions`.
///
/// Errors: `401 Admin authentication required` (no token) or
/// `401 Invalid or expired admin session` (unknown token).
pub fn verify_admin(state: &Arc<AppState>, headers: &HeaderMap) -> Result<(), ApiError> {
    let token = extract_admin_token(headers)
        .ok_or_else(|| ApiError(StatusCode::UNAUTHORIZED, "Admin authentication required".to_string()))?;

    let sessions = state.admin_sessions.lock().unwrap();
    if sessions.contains(&token) {
        Ok(())
    } else {
        Err(ApiError(StatusCode::UNAUTHORIZED, "Invalid or expired admin session".to_string()))
    }
}
