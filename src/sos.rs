//! SOS (emergency) scribe dispatch.
//!
//! Routes (see `main.rs`):
//! - `POST /api/sos/claim` → [`claim_sos`]: a scribe claims an urgent exam request; first claim wins.
//! - `GET /api/admin/sos-pool` → [`get_city_sos_pool`]: standby pool summary for the admin dashboard.
//!   Despite the `/api/admin/` path it is registered as a public route (no session check).
//!
//! Tables: `exam_requests` (claimed → `matched`), `profiles` (SOS dispatch counters, pool listing).
//! No environment variables are read.

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use crate::AppState;

/// Request body of `POST /api/sos/claim`.
#[derive(Deserialize)]
pub struct ClaimSosPayload {
    /// `exam_requests.id` being claimed and the claiming scribe's profile id.
    pub request_id: i64,
    pub scribe_id: String,
    /// Sent by the client but not used.
    #[allow(dead_code)]
    pub scribe_name: Option<String>,
}

/// One scribe in the SOS standby pool listing.
#[derive(Serialize)]
pub struct StandbyScribeInfo {
    /// Profile id, name ("Volunteer Scribe" if empty) and location ("Ahmedabad" if empty).
    pub id: String,
    pub full_name: String,
    pub location: String,
    /// `profiles.sos_status` (`"available"` if empty); `"busy"` scribes are not counted as reserve.
    pub sos_status: String,
    /// Same value for every scribe: true when the whole pool is locked (see [`get_city_sos_pool`]).
    pub is_locked: bool,
    /// How many SOS requests this scribe has been dispatched to (`profiles.sos_dispatch_count`).
    pub dispatch_count: i64,
}

/// `POST /api/sos/claim` – assigns a pending exam request to the claiming scribe.
///
/// The `UPDATE ... WHERE status = 'pending' OR status IS NULL` is a single conditional statement, so
/// two scribes claiming at once cannot both win. Returns `200 { success, message, scribe_id }` on
/// success, `409 Conflict` if the request was already claimed (or does not exist), `500` on a database
/// error. The scribe's identity is taken from the body and not verified.
pub async fn claim_sos(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<ClaimSosPayload>,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    // Atomic SQLite update: Only set status='matched' if currently status='pending'
    let updated = state.db
        .execute(
            "UPDATE exam_requests SET status = 'matched', scribe_id = ?1, created_at = COALESCE(created_at, ?2) \
             WHERE id = ?3 AND (status = 'pending' OR status IS NULL)",
            (payload.scribe_id.clone(), now.clone(), payload.request_id),
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Claimed: bump the scribe's dispatch counter (best effort; errors are ignored).
    if updated > 0 {
        // Increment scribe's SOS dispatch count for rotational fairness
        let _ = state.db.execute(
            "UPDATE profiles SET sos_dispatch_count = COALESCE(sos_dispatch_count, 0) + 1, last_sos_dispatched_at = ?1 WHERE id = ?2",
            (now.clone(), payload.scribe_id.clone())
        ).await;

        Ok(Json(serde_json::json!({
            "success": true,
            "message": "SOS Emergency Request successfully claimed!",
            "scribe_id": payload.scribe_id
        })))
    } else {
        Err((
            axum::http::StatusCode::CONFLICT,
            "SOS Emergency Request has already been claimed by another scribe.".to_string(),
        ))
    }
}

/// `GET /api/admin/sos-pool` – lists every scribe with SOS status and reserve-pool counts.
///
/// The pool counts as locked for SOS when 10 or fewer scribes are not `"busy"`. The city name in the
/// response is fixed to "Ahmedabad Zone"; scribes are not filtered by location.
pub async fn get_city_sos_pool(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    // All scribe profiles, with NULL dispatch counts read as 0.
    let mut rows = state.db
        .query("SELECT id, full_name, location, sos_status, COALESCE(sos_dispatch_count, 0) FROM profiles WHERE role = 'scribe'", ())
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut scribes: Vec<StandbyScribeInfo> = vec![];
    while let Ok(Some(row)) = rows.next().await {
        let id: String = row.get(0).unwrap_or_default();
        let full_name: String = row.get::<Option<String>>(1).unwrap_or(None).unwrap_or("Volunteer Scribe".to_string());
        let location: String = row.get::<Option<String>>(2).unwrap_or(None).unwrap_or("Ahmedabad".to_string());
        let sos_status: String = row.get::<Option<String>>(3).unwrap_or(None).unwrap_or("available".to_string());
        let dispatch_count: i64 = row.get(4).unwrap_or(0);

        scribes.push(StandbyScribeInfo {
            id,
            full_name,
            location,
            sos_status,
            is_locked: false,
            dispatch_count,
        });
    }

    // Reserve = scribes that are not busy.
    let total_active = scribes.len() as i64;
    let available_count = scribes.iter().filter(|s| s.sos_status != "busy").count() as i64;
    let is_locked = available_count <= 10;

    // Apply lock flag if reserve pool threshold is 10 or lower
    for s in &mut scribes {
        s.is_locked = is_locked;
    }

    Ok(Json(serde_json::json!({
        "city": "Ahmedabad Zone",
        "total_active_scribes": total_active,
        "available_reserve_count": available_count,
        "reserve_threshold": 10,
        "is_locked_for_sos": is_locked,
        "standby_scribes": scribes
    })))
}
