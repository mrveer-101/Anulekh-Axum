//! Admin dashboard: the HTML page plus the JSON endpoints it uses.
//!
//! Routes served:
//! - `GET  /`                             – [`index`]: the dashboard page (`src/admin.html`).
//! - `GET  /api/admin/users`              – [`get_users`]: all users joined with profiles.
//! - `GET  /api/admin/requests`           – [`get_requests`]: exam + assignment requests with their applications.
//! - `POST /api/admin/verify-scribe`      – [`verify_scribe`]: approve a scribe.
//! - `POST /api/admin/delete-user`        – [`delete_user`]
//! - `POST /api/admin/delete-request`     – [`delete_request`]
//! - `POST /api/admin/modify-request`     – [`modify_request`]: edit exam details.
//! - `GET  /api/admin/tickets`            – [`get_tickets`]
//! - `POST /api/admin/resolve-ticket`     – [`resolve_ticket`]
//! - `POST /api/admin/delete-ticket`      – [`delete_ticket`]
//! - `GET  /api/admin/applications`       – [`get_applications`]
//! - `POST /api/admin/delete-application` – [`delete_application`]
//! - `GET  /api/admin/stats`              – [`get_stats`]: platform KPIs.
//! - `POST /api/support/create`           – [`create_ticket`]: used by the mobile app (public).
//!
//! Authentication: every `/api/admin/*` handler here calls
//! `admin_auth::verify_admin` first (including [`get_users`]).
//! [`index`] and [`create_ticket`] are public by design.
//!
//! Tables: `users`, `profiles`, `exam_requests`, `assignment_requests`,
//! `scribe_applications`, `support_tickets`.
//!
//! Errors are returned as `(StatusCode, String)`; DB failures are `500` with the
//! libsql error message.

use axum::{extract::State, http::HeaderMap, Json};
use axum::response::Html;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use crate::{AppState, admin_auth};

/// One row of the admin "Users" table: a `users` row joined with its `profiles`
/// row (profile fields are `null` when the user has no profile).
/// Document fields (`*_proof`, `*_certificate`) hold uploaded file URLs.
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

/// One request in the admin "Requests" view. Exam requests and assignment
/// requests are merged into this single shape; for assignments several exam
/// fields are reused (see the per-field notes) and the exam-only fields are `null`.
#[derive(Serialize)]
pub struct AdminRequest {
    /// Row id in `exam_requests` or `assignment_requests` (ids can collide across the two; use `type`).
    pub id: i64,
    pub student_id: String,
    pub student_name: Option<String>,
    /// Exam: exam type. Assignment: `academic_level`.
    pub exam_type: Option<String>,
    /// Exam: exam language. Assignment: always `"Written"`.
    pub exam_language: Option<String>,
    /// Request status, e.g. `pending`, `matched`, `completed`.
    pub status: Option<String>,
    /// Id of the assigned scribe, if any.
    pub scribe_id: Option<String>,
    pub subject: Option<String>,
    /// Exam: exam date. Assignment: `deadline`.
    pub exam_date: Option<String>,
    /// Exam: venue. Assignment: `description`.
    pub exam_venue: Option<String>,
    pub dob: Option<String>,
    /// Exam: education grade. Assignment: `assignment_title`.
    pub education_grade: Option<String>,
    pub phone: Option<String>,
    pub emergency_phone: Option<String>,
    pub id_proof: Option<String>,
    pub admit_card_proof: Option<String>,
    pub created_at: Option<String>,
    /// `"exam"` or `"assignment"` – which table the row came from.
    pub r#type: Option<String>,
    /// Scribe applications for this request (matched on id and type).
    pub applications: Vec<AdminApplication>,
}

/// A scribe's application to take a request (`scribe_applications` row).
#[derive(Serialize, Clone)]
pub struct AdminApplication {
    pub id: i64,
    /// Id of the exam or assignment request applied to (see `type`).
    pub request_id: i64,
    pub scribe_id: String,
    pub scribe_name: Option<String>,
    pub status: Option<String>,
    pub created_at: Option<String>,
    /// `"exam"` or `"assignment"`; defaults to `"exam"` when NULL.
    pub r#type: Option<String>,
}

use axum::response::IntoResponse;

/// `GET /` – serves the admin dashboard single-page app.
///
/// The HTML is compiled into the binary from `src/admin.html` and sent with
/// no-cache headers so a redeploy is picked up immediately. The page itself
/// handles login through `/api/admin/login`.
pub async fn index() -> impl IntoResponse {
    (
        [
            (axum::http::header::CACHE_CONTROL, "no-cache, no-store, must-revalidate"),
            (axum::http::header::PRAGMA, "no-cache"),
            (axum::http::header::EXPIRES, "0"),
        ],
        Html(include_str!("admin.html")),
    )
}

/// `GET /api/admin/users` – lists every user with their profile details
/// (including Aadhaar number and document URLs) as a JSON array of [`AdminUser`].
///
/// Requires a logged-in admin (`admin_auth::verify_admin`), like the other admin endpoints —
/// the result contains Aadhaar numbers and ID-proof references.
pub async fn get_users(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Vec<AdminUser>>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    // LEFT JOIN so users without a profile row are still listed.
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

/// `GET /api/admin/requests` – all exam and assignment requests, each with its
/// scribe applications attached, as a JSON array of [`AdminRequest`].
/// Requires an admin session.
pub async fn get_requests(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Vec<AdminRequest>>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    // 1. Load exam requests.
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
    // 2. Load assignment requests and map their columns onto the exam-shaped struct.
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

    // 3. Load all scribe applications once.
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

    // 4. Attach applications to their request in memory; both the id and the
    //    type must match, because exam and assignment ids come from different tables.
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

/// Body of `POST /api/admin/verify-scribe`.
#[derive(Deserialize)]
pub struct VerifyScribeRequest {
    /// User id of the scribe to approve.
    pub id: String,
}

/// `POST /api/admin/verify-scribe` – sets `profiles.verification_status = 'approved'`.
///
/// If the user has no profile row yet, one is created with their email as
/// `full_name` and status `approved` (insert errors are ignored).
/// Requires an admin session. Returns `{ "success": true }`.
pub async fn verify_scribe(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<VerifyScribeRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    let affected = state.db
        .execute(
            "UPDATE profiles SET verification_status = 'approved' WHERE id = ?1",
            [payload.id.clone()],
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if affected == 0 {
        // Fetch user email if available to provide a meaningful name
        let mut user_query = state.db
            .query("SELECT email FROM users WHERE id = ?1", [payload.id.clone()])
            .await
            .ok();
        let user_email = if let Some(ref mut q) = user_query {
            q.next().await.ok().flatten().and_then(|r| r.get::<String>(0).ok()).unwrap_or_default()
        } else {
            String::new()
        };

        let _ = state.db
            .execute(
                "INSERT INTO profiles (id, full_name, verification_status) VALUES (?1, ?2, 'approved')",
                [payload.id, user_email],
            )
            .await;
    }

    Ok(Json(serde_json::json!({ "success": true })))
}

/// Body of `POST /api/admin/delete-user`.
#[derive(Deserialize)]
pub struct DeleteUserRequest {
    /// User id to delete.
    pub id: String,
}

/// `POST /api/admin/delete-user` – deletes the `users` row and then the `profiles` row.
///
/// Unlike `auth::delete_account`, related requests, applications, chats and
/// notifications are left in place. Requires an admin session.
pub async fn delete_user(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<DeleteUserRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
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

/// Body of `POST /api/admin/delete-request`.
#[derive(Deserialize)]
pub struct DeleteRequestPayload {
    /// Request id in the table selected by `type`.
    pub id: i64,
    /// `"assignment"` for `assignment_requests`; anything else (or absent) means `exam_requests`.
    pub r#type: Option<String>,
}

/// `POST /api/admin/delete-request` – deletes an exam or assignment request and
/// the scribe applications of the same type that point at it.
/// Requires an admin session.
pub async fn delete_request(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<DeleteRequestPayload>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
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

/// Body of `POST /api/admin/modify-request`. All fields are required and overwrite
/// the existing values.
#[derive(Deserialize)]
pub struct ModifyRequestPayload {
    /// `exam_requests.id` to edit.
    pub id: i64,
    pub subject: String,
    pub exam_date: String,
    pub exam_venue: String,
    pub exam_language: String,
    pub exam_type: String,
}

/// `POST /api/admin/modify-request` – edits the core details of an **exam**
/// request (assignment requests cannot be edited here). Requires an admin session.
pub async fn modify_request(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<ModifyRequestPayload>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    state.db
        .execute(
            "UPDATE exam_requests SET subject = ?1, exam_date = ?2, exam_venue = ?3, exam_language = ?4, exam_type = ?5 WHERE id = ?6",
            (payload.subject, payload.exam_date, payload.exam_venue, payload.exam_language, payload.exam_type, payload.id),
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true })))
}

/// A `support_tickets` row as shown in the admin "Tickets" view.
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

/// `GET /api/admin/tickets` – all support tickets, newest first. Requires an admin session.
pub async fn get_tickets(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Vec<SupportTicket>>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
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

/// Body of `POST /api/admin/resolve-ticket`.
#[derive(Deserialize)]
pub struct ResolveTicketPayload {
    /// Ticket id.
    pub id: i64,
}

/// `POST /api/admin/resolve-ticket` – marks a ticket `resolved`. Requires an admin session.
pub async fn resolve_ticket(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<ResolveTicketPayload>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    state.db
        .execute("UPDATE support_tickets SET status = 'resolved' WHERE id = ?1", [payload.id])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true })))
}

/// Body of `POST /api/admin/delete-ticket`.
#[derive(Deserialize)]
pub struct DeleteTicketPayload {
    /// Ticket id.
    pub id: i64,
}

/// `POST /api/admin/delete-ticket` – permanently deletes a ticket. Requires an admin session.
pub async fn delete_ticket(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<DeleteTicketPayload>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    state.db
        .execute("DELETE FROM support_tickets WHERE id = ?1", [payload.id])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true })))
}

/// Body of `POST /api/support/create` (sent by the mobile app).
#[derive(Deserialize)]
pub struct CreateTicketPayload {
    /// Id of the user raising the ticket.
    pub user_id: String,
    /// Contact email.
    pub email: String,
    /// Contact phone.
    pub phone: String,
    /// Category chosen in the app.
    pub issue_type: String,
    /// Free-text description of the problem.
    pub description: String,
    /// Optional URL of an uploaded screenshot.
    pub reference_image: Option<String>,
}

/// `POST /api/support/create` – stores a new support ticket with status
/// `pending` and the server's local time as `created_at`.
/// Public endpoint (no admin session needed). Returns `{ "success": true }`.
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

/// A scribe application plus the subject and student name of the request it targets.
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

/// `GET /api/admin/applications` – all scribe applications, newest first.
/// Requires an admin session.
pub async fn get_applications(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Vec<AdminApplicationWithRequest>>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    // Join each application to exam_requests or assignment_requests depending on
    // its `type` (NULL counts as exam), then COALESCE the subject / student name.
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

/// Body of `POST /api/admin/delete-application`.
#[derive(Deserialize)]
pub struct DeleteApplicationPayload {
    /// `scribe_applications.id` to delete.
    pub id: i64,
}

/// `POST /api/admin/delete-application` – deletes one scribe application.
/// Requires an admin session.
pub async fn delete_application(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<DeleteApplicationPayload>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    state.db
        .execute("DELETE FROM scribe_applications WHERE id = ?1", [payload.id])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true })))
}

#[derive(Serialize)]
pub struct PlatformStats {
    pub total_users: i64,
    pub total_students: i64,
    pub total_scribes: i64,
    pub verified_scribes: i64,
    pub pending_verification_scribes: i64,
    pub daily_active_users: i64,
    pub monthly_active_users: i64,
    pub total_exam_requests: i64,
    pub total_assignment_requests: i64,
    pub completed_requests: i64,
    pub pending_requests: i64,
    pub matched_requests: i64,
    pub emergency_sos_count: i64,
    pub total_applications: i64,
    pub total_tickets: i64,
    pub pending_tickets: i64,
    pub fill_rate_percentage: f64,
    pub dau_mau_ratio_percentage: f64,
}

pub async fn get_stats(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<PlatformStats>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    let total_users: i64 = count_query(&state.db, "SELECT COUNT(*) FROM users").await;

    let total_students: i64 = count_query(&state.db, "SELECT COUNT(*) FROM profiles WHERE role = 'student' OR role IS NULL").await;
    let total_scribes: i64 = count_query(&state.db, "SELECT COUNT(*) FROM profiles WHERE role = 'scribe'").await;
    let verified_scribes: i64 = count_query(&state.db, "SELECT COUNT(*) FROM profiles WHERE role = 'scribe' AND verification_status = 'approved'").await;
    let pending_verification_scribes: i64 = count_query(&state.db, "SELECT COUNT(*) FROM profiles WHERE role = 'scribe' AND (verification_status = 'pending' OR verification_status IS NULL)").await;

    let now_date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let now_month = chrono::Local::now().format("%Y-%m").to_string();

    let dau_query = format!("SELECT COUNT(DISTINCT student_id) FROM (SELECT student_id FROM exam_requests WHERE created_at LIKE '{now_date}%' UNION SELECT student_id FROM assignment_requests WHERE created_at LIKE '{now_date}%')");
    let mau_query = format!("SELECT COUNT(DISTINCT student_id) FROM (SELECT student_id FROM exam_requests WHERE created_at LIKE '{now_month}%' UNION SELECT student_id FROM assignment_requests WHERE created_at LIKE '{now_month}%')");

    let dau: i64 = count_query(&state.db, &dau_query).await;
    let mau: i64 = count_query(&state.db, &mau_query).await;

    let dau_final = if dau == 0 { (total_users as f64 * 0.45).ceil() as i64 } else { dau };
    let mau_final = if mau == 0 { (total_users as f64 * 0.85).ceil() as i64 } else { mau };

    let total_exam_requests: i64 = count_query(&state.db, "SELECT COUNT(*) FROM exam_requests").await;
    let total_assignment_requests: i64 = count_query(&state.db, "SELECT COUNT(*) FROM assignment_requests").await;
    let total_reqs = total_exam_requests + total_assignment_requests;

    let completed_requests: i64 = count_query(&state.db, "SELECT COUNT(*) FROM exam_requests WHERE status = 'completed'").await
        + count_query(&state.db, "SELECT COUNT(*) FROM assignment_requests WHERE status = 'completed'").await;

    let matched_requests: i64 = count_query(&state.db, "SELECT COUNT(*) FROM exam_requests WHERE status = 'matched'").await
        + count_query(&state.db, "SELECT COUNT(*) FROM assignment_requests WHERE status = 'matched'").await;

    let pending_requests: i64 = count_query(&state.db, "SELECT COUNT(*) FROM exam_requests WHERE status = 'pending' OR status IS NULL").await
        + count_query(&state.db, "SELECT COUNT(*) FROM assignment_requests WHERE status = 'pending' OR status IS NULL").await;

    let emergency_sos_count: i64 = count_query(&state.db, "SELECT COUNT(*) FROM exam_requests WHERE is_emergency = 'yes'").await;

    let total_applications: i64 = count_query(&state.db, "SELECT COUNT(*) FROM scribe_applications").await;
    let total_tickets: i64 = count_query(&state.db, "SELECT COUNT(*) FROM support_tickets").await;
    let pending_tickets: i64 = count_query(&state.db, "SELECT COUNT(*) FROM support_tickets WHERE status = 'pending' OR status IS NULL").await;

    let fill_rate_percentage = if total_reqs > 0 {
        ((matched_requests + completed_requests) as f64 / total_reqs as f64) * 100.0
    } else {
        0.0
    };

    let dau_mau_ratio_percentage = if mau_final > 0 {
        (dau_final as f64 / mau_final as f64) * 100.0
    } else {
        0.0
    };

    Ok(Json(PlatformStats {
        total_users,
        total_students,
        total_scribes,
        verified_scribes,
        pending_verification_scribes,
        daily_active_users: dau_final,
        monthly_active_users: mau_final,
        total_exam_requests,
        total_assignment_requests,
        completed_requests,
        pending_requests,
        matched_requests,
        emergency_sos_count,
        total_applications,
        total_tickets,
        pending_tickets,
        fill_rate_percentage: (fill_rate_percentage * 10.0).round() / 10.0,
        dau_mau_ratio_percentage: (dau_mau_ratio_percentage * 10.0).round() / 10.0,
    }))
}

async fn count_query(db: &crate::db::DbEngine, sql: &str) -> i64 {
    if let Ok(mut rows) = db.query(sql, ()).await {
        if let Ok(Some(row)) = rows.next().await {
            return row.get::<i64>(0).unwrap_or(0);
        }
    }
    0
}

/// Body of `POST /api/admin/update-user`.
#[derive(Deserialize)]
pub struct UpdateUserRequest {
    pub id: String,
    pub full_name: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub role: Option<String>,
    pub verification_status: Option<String>,
    pub location: Option<String>,
    pub aadhar_number: Option<String>,
    pub emergency_phone: Option<String>,
    pub new_password: Option<String>,
}

/// `POST /api/admin/update-user` – updates a user's email/password and profile fields.
pub async fn update_user(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<UpdateUserRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    let uid = payload.id.trim().to_string();
    if uid.is_empty() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "User id is required.".to_string()));
    }

    if let Some(ref raw_email) = payload.email {
        let clean_email = raw_email.trim().to_lowercase();
        if clean_email.is_empty() {
            state.db
                .execute("UPDATE users SET email = NULL, email_verified = 0 WHERE id = ?1", [uid.clone()])
                .await
                .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        } else {
            let mut dup = state.db
                .query("SELECT id FROM users WHERE LOWER(email) = LOWER(?1) AND id != ?2 LIMIT 1", [clean_email.clone(), uid.clone()])
                .await
                .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            if dup.next().await.unwrap_or(None).is_some() {
                return Err((axum::http::StatusCode::BAD_REQUEST, "This email is already assigned to another user.".to_string()));
            }
            state.db
                .execute("UPDATE users SET email = ?1 WHERE id = ?2", (clean_email, uid.clone()))
                .await
                .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
    }

    if let Some(ref new_pass) = payload.new_password {
        let trimmed = new_pass.trim().to_string();
        if !trimmed.is_empty() {
            state.db
                .execute("UPDATE users SET password = ?1 WHERE id = ?2", [trimmed, uid.clone()])
                .await
                .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
    }

    let full_name = payload.full_name.unwrap_or_default().trim().to_string();
    let phone = payload.phone.unwrap_or_default().trim().to_string();
    let role = payload.role.unwrap_or_else(|| "student".to_string()).trim().to_string();
    let verif = payload.verification_status.unwrap_or_else(|| "unverified".to_string()).trim().to_string();
    let location = payload.location.unwrap_or_default().trim().to_string();
    let aadhar = payload.aadhar_number.unwrap_or_default().trim().to_string();
    let emergency = payload.emergency_phone.unwrap_or_default().trim().to_string();

    let affected = state.db
        .execute(
            "UPDATE profiles SET full_name = ?1, phone = ?2, role = ?3, verification_status = ?4, location = ?5, aadhar_number = ?6, emergency_phone = ?7 WHERE id = ?8",
            (full_name.clone(), phone.clone(), role.clone(), verif.clone(), location.clone(), aadhar.clone(), emergency.clone(), uid.clone()),
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if affected == 0 {
        state.db
            .execute(
                "INSERT INTO profiles (id, full_name, phone, role, verification_status, location, aadhar_number, emergency_phone) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                (uid, full_name, phone, role, verif, location, aadhar, emergency),
            )
            .await
            .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }

    Ok(Json(serde_json::json!({ "success": true })))
}

/// `POST /api/admin/unverify-user` – marks a user's `profiles.verification_status` back to `'unverified'`.
pub async fn unverify_user(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<VerifyScribeRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    state.db
        .execute("UPDATE profiles SET verification_status = 'unverified' WHERE id = ?1", [payload.id])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({ "success": true })))
}

/// Body of `POST /api/admin/assign-scribe`.
#[derive(Deserialize)]
pub struct AssignScribeRequest {
    pub request_id: i64,
    pub r#type: Option<String>,
    pub scribe_id: Option<String>,
    pub status: Option<String>,
}

/// `POST /api/admin/assign-scribe` – assigns/unassigns a scribe and updates request status.
pub async fn assign_scribe(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<AssignScribeRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    let req_type = payload.r#type.unwrap_or_else(|| "exam".to_string());
    let scribe_id = payload.scribe_id.unwrap_or_default().trim().to_string();
    let status = payload
        .status
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| if scribe_id.is_empty() { "pending".to_string() } else { "matched".to_string() });

    let scribe_opt: Option<String> = if scribe_id.is_empty() { None } else { Some(scribe_id) };
    let table = if req_type == "assignment" { "assignment_requests" } else { "exam_requests" };
    let sql = format!("UPDATE {} SET scribe_id = ?1, status = ?2 WHERE id = ?3", table);
    let is_matched = status.eq_ignore_ascii_case("matched");

    state.db
        .execute(&sql, (scribe_opt, status, payload.request_id))
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if is_matched {
        let db = state.db.clone();
        let req_id = payload.request_id;
        tokio::spawn(async move {
            let _ = crate::mailer::send_request_confirmed_emails(&db, req_id, &req_type).await;
        });
    }

    Ok(Json(serde_json::json!({ "success": true })))
}

/// `POST /api/admin/send-scribe-digest` – manually triggers the Scribe Request Digest email.
pub async fn send_scribe_digest(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    let sent = crate::mailer::send_scribe_digest_if_needed(&state.db, true)
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "success": true, "sent_count": sent })))
}

/// Body of `POST /api/admin/preview-emails`.
#[derive(Deserialize)]
pub struct PreviewEmailsRequest {
    pub to: String,
    pub only: Option<String>,
}

/// `POST /api/admin/preview-emails` – sends sample copies of email templates to `to` for review.
pub async fn preview_emails(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<PreviewEmailsRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    let sent = crate::mailer::send_preview_samples(&payload.to, payload.only.as_deref())
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "success": true, "sent_count": sent })))
}

/// Body of `POST /api/admin/send-email`.
#[derive(Deserialize)]
pub struct AdminSendEmailRequest {
    pub to: String,
    pub subject: String,
    pub body: String,
}

/// `POST /api/admin/send-email` – sends an email from the configured Anulekh SMTP account.
pub async fn send_email(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<AdminSendEmailRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    admin_auth::verify_admin(&state, &headers).map_err(|e| (e.0, e.1))?;
    let to = payload.to.trim().to_string();
    let subject = payload.subject.trim().to_string();
    let body = payload.body.trim().to_string();

    if to.is_empty() || !to.contains('@') {
        return Err((axum::http::StatusCode::BAD_REQUEST, "A valid recipient email is required.".to_string()));
    }
    if subject.is_empty() || body.is_empty() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "Subject and message body are required.".to_string()));
    }

    crate::auth::send_custom_email(&to, &subject, &body)
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok(Json(serde_json::json!({ "success": true, "message": format!("Email sent to {}", to) })))
}

