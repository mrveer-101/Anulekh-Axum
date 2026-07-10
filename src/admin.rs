use axum::{extract::State, Json};
use axum::response::Html;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use crate::AppState;

#[derive(Serialize)]
pub struct AdminUser {
    pub id: String,
    pub email: String,
    pub full_name: Option<String>,
    pub phone: Option<String>,
    pub dob: Option<String>,
    pub aadhar_number: Option<String>,
    pub verification_status: Option<String>,
    pub role: Option<String>,
    pub emergency_phone: Option<String>,
    pub education_level: Option<String>,
    pub occupation: Option<String>,
    pub location: Option<String>,
    pub disability_type: Option<String>,
    pub disability_certificate: Option<String>,
    pub aadhar_image_proof: Option<String>,
    pub certification_proof: Option<String>,
}

#[derive(Serialize)]
pub struct AdminRequest {
    pub id: i64,
    pub student_id: String,
    pub student_name: Option<String>,
    pub exam_type: Option<String>,
    pub exam_language: Option<String>,
    pub status: Option<String>,
    pub scribe_id: Option<String>,
    pub subject: Option<String>,
    pub exam_date: Option<String>,
    pub exam_venue: Option<String>,
    pub dob: Option<String>,
    pub education_grade: Option<String>,
    pub phone: Option<String>,
    pub emergency_phone: Option<String>,
    pub id_proof: Option<String>,
    pub admit_card_proof: Option<String>,
    pub created_at: Option<String>,
    pub applications: Vec<AdminApplication>,
}

#[derive(Serialize, Clone)]
pub struct AdminApplication {
    pub id: i64,
    pub request_id: i64,
    pub scribe_id: String,
    pub scribe_name: Option<String>,
    pub status: Option<String>,
    pub created_at: Option<String>,
}

pub async fn index() -> Html<&'static str> {
    Html(include_str!("admin.html"))
}

pub async fn get_users(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<AdminUser>>, (axum::http::StatusCode, String)> {
    let mut rows = state.db
        .query(
            "SELECT u.id, u.email, p.full_name, p.phone, p.dob, p.aadhar_number, p.verification_status, p.role, p.emergency_phone, p.education_level, p.occupation, p.location, p.disability_type, p.disability_certificate, p.aadhar_image_proof, p.certification_proof 
             FROM users u LEFT JOIN profiles p ON u.id = p.id",
            ()
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut users = Vec::new();
    while let Some(row) = rows.next().await.map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))? {
        users.push(AdminUser {
            id: row.get(0).unwrap_or_default(),
            email: row.get(1).unwrap_or_default(),
            full_name: row.get::<Option<String>>(2).unwrap_or(None),
            phone: row.get::<Option<String>>(3).unwrap_or(None),
            dob: row.get::<Option<String>>(4).unwrap_or(None),
            aadhar_number: row.get::<Option<String>>(5).unwrap_or(None),
            verification_status: row.get::<Option<String>>(6).unwrap_or(None),
            role: row.get::<Option<String>>(7).unwrap_or(None),
            emergency_phone: row.get::<Option<String>>(8).unwrap_or(None),
            education_level: row.get::<Option<String>>(9).unwrap_or(None),
            occupation: row.get::<Option<String>>(10).unwrap_or(None),
            location: row.get::<Option<String>>(11).unwrap_or(None),
            disability_type: row.get::<Option<String>>(12).unwrap_or(None),
            disability_certificate: row.get::<Option<String>>(13).unwrap_or(None),
            aadhar_image_proof: row.get::<Option<String>>(14).unwrap_or(None),
            certification_proof: row.get::<Option<String>>(15).unwrap_or(None),
        });
    }

    Ok(Json(users))
}

pub async fn get_requests(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<AdminRequest>>, (axum::http::StatusCode, String)> {
    let mut req_rows = state.db
        .query(
            "SELECT id, student_id, student_name, exam_type, exam_language, status, scribe_id, \
             subject, exam_date, exam_venue, dob, education_grade, phone, emergency_phone, \
             id_proof, admit_card_proof, created_at FROM exam_requests",
            ()
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut requests = Vec::new();
    while let Some(row) = req_rows.next().await.map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))? {
        requests.push(AdminRequest {
            id: row.get(0).unwrap(),
            student_id: row.get(1).unwrap(),
            student_name: row.get::<Option<String>>(2).unwrap(),
            exam_type: row.get::<Option<String>>(3).unwrap(),
            exam_language: row.get::<Option<String>>(4).unwrap(),
            status: row.get::<Option<String>>(5).unwrap(),
            scribe_id: row.get::<Option<String>>(6).unwrap(),
            subject: row.get::<Option<String>>(7).unwrap(),
            exam_date: row.get::<Option<String>>(8).unwrap(),
            exam_venue: row.get::<Option<String>>(9).unwrap(),
            dob: row.get::<Option<String>>(10).unwrap_or(None),
            education_grade: row.get::<Option<String>>(11).unwrap_or(None),
            phone: row.get::<Option<String>>(12).unwrap_or(None),
            emergency_phone: row.get::<Option<String>>(13).unwrap_or(None),
            id_proof: row.get::<Option<String>>(14).unwrap_or(None),
            admit_card_proof: row.get::<Option<String>>(15).unwrap_or(None),
            created_at: row.get::<Option<String>>(16).unwrap_or(None),
            applications: Vec::new(),
        });
    }

    let mut app_rows = state.db
        .query(
            "SELECT id, request_id, scribe_id, scribe_name, status, created_at FROM scribe_applications",
            ()
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut applications = Vec::new();
    while let Some(row) = app_rows.next().await.map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))? {
        applications.push(AdminApplication {
            id: row.get(0).unwrap(),
            request_id: row.get(1).unwrap(),
            scribe_id: row.get(2).unwrap(),
            scribe_name: row.get::<Option<String>>(3).unwrap(),
            status: row.get::<Option<String>>(4).unwrap(),
            created_at: row.get::<Option<String>>(5).unwrap(),
        });
    }

    for req in &mut requests {
        req.applications = applications
            .iter()
            .filter(|app| app.request_id == req.id)
            .cloned()
            .collect();
    }

    Ok(Json(requests))
}

#[derive(Deserialize)]
pub struct VerifyScribeRequest {
    pub id: String,
}

pub async fn verify_scribe(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<VerifyScribeRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    state.db
        .execute(
            "UPDATE profiles SET verification_status = 'approved' WHERE id = ?1",
            [payload.id],
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true })))
}

#[derive(Deserialize)]
pub struct DeleteUserRequest {
    pub id: String,
}

pub async fn delete_user(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<DeleteUserRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    state.db
        .execute("DELETE FROM users WHERE id = ?1", [payload.id.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    state.db
        .execute("DELETE FROM profiles WHERE id = ?1", [payload.id])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true })))
}
