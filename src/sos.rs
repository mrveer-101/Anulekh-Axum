use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use crate::AppState;

#[derive(Deserialize)]
pub struct ClaimSosPayload {
    pub request_id: i64,
    pub scribe_id: String,
    #[allow(dead_code)]
    pub scribe_name: Option<String>,
}

#[derive(Serialize)]
pub struct StandbyScribeInfo {
    pub id: String,
    pub full_name: String,
    pub location: String,
    pub sos_status: String,
    pub is_locked: bool,
    pub dispatch_count: i64,
}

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

pub async fn get_city_sos_pool(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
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
