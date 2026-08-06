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

pub struct ApiError(pub StatusCode, pub String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

#[derive(Deserialize)]
pub struct AdminLoginPayload {
    pub username: String,
    pub password: String,
}

#[derive(Serialize)]
pub struct AdminLoginResponse {
    pub success: bool,
    pub token: String,
    pub username: String,
}

pub async fn login(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<AdminLoginPayload>,
) -> Result<impl IntoResponse, ApiError> {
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

    let token = Uuid::new_v4().to_string();
    
    {
        let mut sessions = state.admin_sessions.lock().unwrap();
        sessions.insert(token.clone());
    }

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

pub async fn check_auth(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    verify_admin(&state, &headers)?;
    let username = std::env::var("ADMIN_USERNAME").unwrap_or_else(|_| "admin".to_string());
    Ok(Json(serde_json::json!({ "authenticated": true, "username": username })))
}

pub fn extract_admin_token(headers: &HeaderMap) -> Option<String> {
    if let Some(val) = headers.get("X-Admin-Token") {
        if let Ok(s) = val.to_str() {
            if !s.trim().is_empty() {
                return Some(s.trim().to_string());
            }
        }
    }

    if let Some(val) = headers.get(header::AUTHORIZATION) {
        if let Ok(s) = val.to_str() {
            if s.starts_with("Bearer ") {
                return Some(s[7..].trim().to_string());
            }
        }
    }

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
