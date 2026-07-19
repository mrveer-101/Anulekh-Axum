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
    pub availability_slots: Option<String>,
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
    pub r#type: Option<String>,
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
    pub r#type: Option<String>,
}

pub async fn index() -> Html<&'static str> {
    Html(include_str!("admin.html"))
}

pub async fn get_users(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<AdminUser>>, (axum::http::StatusCode, String)> {
    let mut rows = state.db
        .query(
            "SELECT u.id, u.email, p.full_name, p.phone, p.dob, p.aadhar_number, p.verification_status, p.role, p.emergency_phone, p.education_level, p.occupation, p.location, p.disability_type, p.disability_certificate, p.aadhar_image_proof, p.certification_proof, p.availability_slots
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
            availability_slots: row.get::<Option<String>>(16).unwrap_or(None),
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
            r#type: Some("exam".to_string()),
            applications: Vec::new(),
        });
    }

    // Query assignments
    let mut assign_rows = state.db
        .query(
            "SELECT id, student_id, student_name, subject, assignment_title, description, \
             deadline, academic_level, status, scribe_id, created_at FROM assignment_requests",
            ()
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    while let Some(row) = assign_rows.next().await.map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))? {
        requests.push(AdminRequest {
            id: row.get(0).unwrap(),
            student_id: row.get(1).unwrap(),
            student_name: row.get::<Option<String>>(2).unwrap(),
            exam_type: row.get::<Option<String>>(7).unwrap_or(Some("School".to_string())), // academic_level
            exam_language: Some("Written".to_string()),
            status: row.get::<Option<String>>(8).unwrap(), // status
            scribe_id: row.get::<Option<String>>(9).unwrap(), // scribe_id
            subject: row.get::<Option<String>>(3).unwrap(), // subject
            exam_date: row.get::<Option<String>>(6).unwrap(), // deadline
            exam_venue: row.get::<Option<String>>(5).unwrap_or(Some("".to_string())), // description
            dob: None,
            education_grade: row.get::<Option<String>>(4).unwrap_or(Some("".to_string())), // assignment_title
            phone: None,
            emergency_phone: None,
            id_proof: None,
            admit_card_proof: None,
            created_at: row.get::<Option<String>>(10).unwrap_or(None),
            r#type: Some("assignment".to_string()),
            applications: Vec::new(),
        });
    }

    let mut app_rows = state.db
        .query(
            "SELECT id, request_id, scribe_id, scribe_name, status, created_at, type FROM scribe_applications",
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
            r#type: row.get::<Option<String>>(6).unwrap_or(Some("exam".to_string())),
        });
    }

    for req in &mut requests {
        let req_type = req.r#type.as_deref().unwrap_or("exam");
        req.applications = applications
            .iter()
            .filter(|app| app.request_id == req.id && app.r#type.as_deref().unwrap_or("exam") == req_type)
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

#[derive(Deserialize)]
pub struct DeleteRequestPayload {
    pub id: i64,
    pub r#type: Option<String>,
}

pub async fn delete_request(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<DeleteRequestPayload>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    let req_type = payload.r#type.as_deref().unwrap_or("exam");
    
    if req_type == "assignment" {
        state.db
            .execute("DELETE FROM assignment_requests WHERE id = ?1", [payload.id])
            .await
            .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        state.db
            .execute(
                "DELETE FROM scribe_applications WHERE request_id = ?1 AND type = 'assignment'",
                [payload.id],
            )
            .await
            .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    } else {
        state.db
            .execute("DELETE FROM exam_requests WHERE id = ?1", [payload.id])
            .await
            .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        state.db
            .execute(
                "DELETE FROM scribe_applications WHERE request_id = ?1 AND (type = 'exam' OR type IS NULL)",
                [payload.id],
            )
            .await
            .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }

    Ok(Json(serde_json::json!({ "success": true })))
}

#[derive(Deserialize)]
pub struct ModifyRequestPayload {
    pub id: i64,
    pub subject: String,
    pub exam_date: String,
    pub exam_venue: String,
    pub exam_language: String,
    pub exam_type: String,
}

pub async fn modify_request(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<ModifyRequestPayload>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    state.db
        .execute(
            "UPDATE exam_requests SET subject = ?1, exam_date = ?2, exam_venue = ?3, exam_language = ?4, exam_type = ?5 WHERE id = ?6",
            (payload.subject, payload.exam_date, payload.exam_venue, payload.exam_language, payload.exam_type, payload.id),
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true })))
}

#[derive(Serialize)]
pub struct SupportTicket {
    pub id: i64,
    pub user_id: String,
    pub email: String,
    pub phone: String,
    pub issue_type: String,
    pub description: String,
    pub reference_image: Option<String>,
    pub status: Option<String>,
    pub created_at: Option<String>,
}

pub async fn get_tickets(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<SupportTicket>>, (axum::http::StatusCode, String)> {
    let mut rows = state.db
        .query(
            "SELECT id, user_id, email, phone, issue_type, description, reference_image, status, created_at FROM support_tickets ORDER BY id DESC",
            ()
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut tickets = Vec::new();
    while let Some(row) = rows.next().await.map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))? {
        tickets.push(SupportTicket {
            id: row.get(0).unwrap(),
            user_id: row.get(1).unwrap(),
            email: row.get(2).unwrap(),
            phone: row.get(3).unwrap(),
            issue_type: row.get(4).unwrap(),
            description: row.get(5).unwrap(),
            reference_image: row.get::<Option<String>>(6).unwrap_or(None),
            status: row.get::<Option<String>>(7).unwrap_or(None),
            created_at: row.get::<Option<String>>(8).unwrap_or(None),
        });
    }

    Ok(Json(tickets))
}

#[derive(Deserialize)]
pub struct ResolveTicketPayload {
    pub id: i64,
}

pub async fn resolve_ticket(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<ResolveTicketPayload>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    state.db
        .execute("UPDATE support_tickets SET status = 'resolved' WHERE id = ?1", [payload.id])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true })))
}

#[derive(Deserialize)]
pub struct DeleteTicketPayload {
    pub id: i64,
}

pub async fn delete_ticket(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<DeleteTicketPayload>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    state.db
        .execute("DELETE FROM support_tickets WHERE id = ?1", [payload.id])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true })))
}

#[derive(Deserialize)]
pub struct CreateTicketPayload {
    pub user_id: String,
    pub email: String,
    pub phone: String,
    pub issue_type: String,
    pub description: String,
    pub reference_image: Option<String>,
}

pub async fn create_ticket(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<CreateTicketPayload>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    state.db
        .execute(
            "INSERT INTO support_tickets (user_id, email, phone, issue_type, description, reference_image, status, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7)",
            (payload.user_id, payload.email, payload.phone, payload.issue_type, payload.description, payload.reference_image, now),
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true })))
}

#[derive(Serialize)]
pub struct AdminApplicationWithRequest {
    pub id: i64,
    pub request_id: i64,
    pub scribe_id: String,
    pub scribe_name: Option<String>,
    pub status: Option<String>,
    pub created_at: Option<String>,
    pub r#type: Option<String>,
    pub request_subject: Option<String>,
    pub student_name: Option<String>,
}

pub async fn get_applications(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<AdminApplicationWithRequest>>, (axum::http::StatusCode, String)> {
    let mut rows = state.db
        .query(
            "SELECT a.id, a.request_id, a.scribe_id, a.scribe_name, a.status, a.created_at, a.type, \
             COALESCE(e.subject, asg.subject) as request_subject, \
             COALESCE(e.student_name, asg.student_name) as student_name \
             FROM scribe_applications a \
             LEFT JOIN exam_requests e ON a.request_id = e.id AND (a.type = 'exam' OR a.type IS NULL) \
             LEFT JOIN assignment_requests asg ON a.request_id = asg.id AND a.type = 'assignment' \
             ORDER BY a.id DESC",
            ()
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut apps = Vec::new();
    while let Some(row) = rows.next().await.map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))? {
        apps.push(AdminApplicationWithRequest {
            id: row.get(0).unwrap(),
            request_id: row.get(1).unwrap(),
            scribe_id: row.get(2).unwrap(),
            scribe_name: row.get::<Option<String>>(3).unwrap_or(None),
            status: row.get::<Option<String>>(4).unwrap_or(None),
            created_at: row.get::<Option<String>>(5).unwrap_or(None),
            r#type: row.get::<Option<String>>(6).unwrap_or(None),
            request_subject: row.get::<Option<String>>(7).unwrap_or(None),
            student_name: row.get::<Option<String>>(8).unwrap_or(None),
        });
    }

    Ok(Json(apps))
}

#[derive(Deserialize)]
pub struct DeleteApplicationPayload {
    pub id: i64,
}

pub async fn delete_application(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<DeleteApplicationPayload>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    state.db
        .execute("DELETE FROM scribe_applications WHERE id = ?1", [payload.id])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true })))
}

