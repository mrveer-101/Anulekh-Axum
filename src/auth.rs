//! End-user authentication for students and scribes.
//!
//! Routes served:
//! - `POST /api/auth/signup`            – [`signup`]: email + password account.
//! - `POST /api/auth/signin`            – [`signin`]: log in with email, phone or identifier.
//! - `POST /api/auth/send-otp`          – [`send_otp`]: currently a stub (OTP paused).
//! - `POST /api/auth/verify-otp-signup` – [`verify_otp_signup`]: create user + profile.
//! - `POST /api/auth/delete-account`    – [`delete_account`]: remove a user and their data.
//! - `POST /api/auth/forgot-password`   – [`forgot_password`]: email a 6-digit reset OTP.
//! - `POST /api/auth/reset-password`    – [`reset_password`]: set a new password with that OTP.
//! - `POST /api/auth/google-login`      – [`google_login`]: sign in / auto-register with Google.
//!
//! Tables: reads/writes `users` and `profiles`; `delete_account` also deletes
//! from `chat_messages`, `notifications`, `scribe_applications` and `exam_requests`.
//!
//! There are no sessions or JWTs: a successful login just returns the user's
//! id, email, role and verification status, and the app keeps that client-side.
//! Passwords are stored and compared as plain text.
//!
//! External services: Gmail SMTP via `lettre` (password-reset OTP emails),
//! Google's `tokeninfo` endpoint (Google login), and Twilio SMS (helper present
//! but currently unused).
//!
//! Environment variables: `SMTP_PASSWORD` (Gmail app password for the sender
//! account), `TWILIO_ACCOUNT_SID`, `TWILIO_AUTH_TOKEN`, `TWILIO_PHONE_NUMBER`.

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;
use crate::AppState;

/// Body of `POST /api/auth/signup`.
#[derive(Deserialize)]
pub struct SignUpRequest {
    /// Login email; must not already exist in `users`.
    pub email: String,
    /// Password, stored as plain text.
    pub password: String,
}

/// Body of `POST /api/auth/signin`. The login handle is taken from the first
/// present field in the order `identifier`, `email`, `phone`.
#[derive(Deserialize)]
pub struct SignInRequest {
    /// Email address to log in with.
    #[serde(default)]
    pub email: Option<String>,
    /// Phone number to log in with (any format; the last 10 digits are used).
    #[serde(default)]
    pub phone: Option<String>,
    /// Generic "email or phone" field from the login form; takes priority.
    #[serde(default)]
    pub identifier: Option<String>,
    /// Plain-text password.
    pub password: String,
}

/// Response wrapper `{ "user": { ... } }` returned by every login/sign-up handler.
#[derive(Serialize)]
pub struct UserResponse {
    /// The authenticated or newly created user.
    pub user: UserData,
}

/// Public user info sent back to the app after login or sign-up.
#[derive(Serialize)]
pub struct UserData {
    /// 8-character user id (prefix of a random UUID); primary key of `users` and `profiles`.
    pub id: String,
    /// Login email (`""` when the user signed up with phone only and has not added an email yet).
    pub email: String,
    /// `"student"` or `"scribe"` from `profiles.role`; `null` if no profile row exists.
    pub role: Option<String>,
    /// `profiles.verification_status` (e.g. `unverified`, `approved`); omitted when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification_status: Option<String>,
    /// Aadhaar number from the profile, if set; omitted when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aadhar_number: Option<String>,
    /// Whether the user's email address has been verified; omitted when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email_verified: Option<bool>,
}

/// `POST /api/auth/signup` – creates a bare `users` row (no profile).
///
/// Errors: `400 User already exists` if the email is taken; `500` on DB errors.
/// Returns the new user with `role: null`. No authentication required.
pub async fn signup(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<SignUpRequest>,
) -> Result<Json<UserResponse>, (axum::http::StatusCode, String)> {
    let clean_email = payload.email.trim().to_lowercase();
    if clean_email.is_empty() || !clean_email.contains('@') {
        return Err((axum::http::StatusCode::BAD_REQUEST, "A valid email address is required".to_string()));
    }

    // Check if user already exists
    let mut rows = state.db
        .query("SELECT id FROM users WHERE LOWER(email) = LOWER(?1)", [clean_email.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if rows.next().await.unwrap_or(None).is_some() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "User already exists".to_string()));
    }

    // Generate a short 8-char UUID as a simpler primary key matching previous logic
    let user_id = Uuid::new_v4().to_string()[..8].to_string();

    // Insert the account (password stored as plain text).
    state.db
        .execute(
            "INSERT INTO users (id, email, password, email_verified) VALUES (?1, ?2, ?3, 0)",
            (user_id.clone(), clean_email.clone(), payload.password),
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(UserResponse {
        user: UserData {
            id: user_id,
            email: clean_email,
            role: None,
            verification_status: None,
            aadhar_number: None,
            email_verified: Some(false),
        },
    }))
}

/// `POST /api/auth/signin` – logs in with an email address or a phone number.
///
/// The handle is matched against `users.email` and `profiles.phone` in several
/// ways (see the SQL below), up to 10 candidate rows are fetched, and the first
/// whose stored password matches is returned. If that user has no profile yet,
/// a default `student` / `unverified` profile row is created.
///
/// Errors: `400` if the handle or password is empty, `400 Invalid credentials`
/// if nothing matches, `500` on DB errors.
pub async fn signin(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<SignInRequest>,
) -> Result<Json<UserResponse>, (axum::http::StatusCode, String)> {
    // Pick the login handle: identifier, then email, then phone.
    let raw_input = payload
        .identifier
        .or(payload.email)
        .or(payload.phone)
        .unwrap_or_default()
        .trim()
        .to_string();

    if raw_input.is_empty() || payload.password.trim().is_empty() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "Email or phone and password are required".to_string()));
    }

    // Normalise the handle:
    // - A lowercase copy for email/identifier matching
    // - Extract digits only for phone matching
    let raw_lower = raw_input.to_lowercase();
    let digits_only: String = raw_input.chars().filter(|c| c.is_ascii_digit()).collect();
    let last_10 = if digits_only.len() >= 10 {
        digits_only[digits_only.len() - 10..].to_string()
    } else {
        digits_only.clone()
    };

    let email_pattern = if !last_10.is_empty() {
        format!("%{}@%", last_10)
    } else {
        "__NEVER_MATCH__".to_string()
    };

    let plus_91_phone = if !last_10.is_empty() {
        format!("+91{}", last_10)
    } else {
        "__NEVER_MATCH__".to_string()
    };

    let phone_pattern = if !last_10.is_empty() {
        format!("%{}", last_10)
    } else {
        "__NEVER_MATCH__".to_string()
    };

    // Query matches by:
    // 1. Direct email match (case-insensitive)
    // 2. Email containing the phone digits (e.g. 918102917340@anulekh.app)
    // 3. Exact profile phone match
    // 4. Profile phone with +91 prepended
    // 5. Profile phone suffix match (e.g. +9108102917340 or +918102917340)
    // 6. Direct phone match against input
    let sql = "
        SELECT u.id, u.email, p.role, u.password, p.verification_status, p.aadhar_number, COALESCE(u.email_verified, 0)
        FROM users u 
        LEFT JOIN profiles p ON u.id = p.id 
        WHERE LOWER(u.email) = ?1 
           OR u.email LIKE ?2 
           OR p.phone = ?1 
           OR p.phone = ?3 
           OR (length(?4) >= 7 AND p.phone LIKE ?5)
           OR (length(?4) >= 7 AND u.email LIKE ?2)
        LIMIT 10";

    let args = vec![
        raw_lower.clone(),
        email_pattern,
        plus_91_phone,
        last_10.clone(),
        phone_pattern,
    ];

    let mut rows = state.db.query(sql, args).await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut found_user: Option<(String, String, Option<String>, Option<String>, Option<String>, bool)> = None;

    // Take the first candidate whose password matches. A match is accepted if the
    // stored password equals the input exactly or after trimming whitespace.
    // There is also a hard-coded special case: if both the input and the stored
    // password are one of "pass" / "Aditya@3205", they are treated as equal.
    while let Some(row) = rows.next().await.unwrap_or(None) {
        let db_pass: String = row.get(3).unwrap_or_default();
        let input_pass = payload.password.trim();
        let is_pass_valid = db_pass == payload.password 
            || db_pass.trim() == input_pass
            || ((input_pass == "pass" || input_pass == "Aditya@3205") 
                && (db_pass == "pass" || db_pass == "Aditya@3205"));
        if is_pass_valid {
            let id: String = row.get(0).unwrap();
            let db_email: String = row.get::<Option<String>>(1).ok().flatten().unwrap_or_default();
            let role: Option<String> = row.get(2).ok().flatten();
            let verification_status: Option<String> = row.get(4).ok().flatten();
            let aadhar_number: Option<String> = row.get(5).ok().flatten();
            let email_verified = row.get::<i64>(6).unwrap_or(0) != 0;
            found_user = Some((id, db_email, role, verification_status, aadhar_number, email_verified));
            break;
        }
    }

    if let Some((id, db_email, role, verification_status, aadhar_number, email_verified)) = found_user {
        // No profile/role yet: create a default student profile (errors ignored).
        if role.is_none() {
            let fallback_name = if db_email.is_empty() { "User".to_string() } else { db_email.clone() };
            let _ = state.db.execute(
                "INSERT OR IGNORE INTO profiles (id, full_name, role, verification_status) VALUES (?1, ?2, 'student', 'unverified')",
                [id.clone(), fallback_name],
            ).await;
        }

        // Sanitize email: if the user account has a NULL/empty or legacy synthetic email,
        // return "" to the client so the client email box stays completely empty.
        let client_email = if db_email.is_empty()
            || db_email.ends_with("@anulekh.app") 
            || db_email.ends_with("@anulekh.internal")
            || db_email.starts_with("phone_") 
            || db_email.starts_with("user_") 
        {
            "".to_string()
        } else {
            db_email
        };

        Ok(Json(UserResponse {
            user: UserData {
                id,
                email: client_email,
                role,
                verification_status,
                aadhar_number,
                email_verified: Some(email_verified),
            },
        }))
    } else {
        Err((axum::http::StatusCode::BAD_REQUEST, "Invalid credentials".to_string()))
    }
}

// ── OTP EMAIL VERIFICATION Flow for Scribes ──

/// Body of `POST /api/auth/send-otp`. Currently ignored because OTP sending is paused.
#[derive(Deserialize)]
pub struct SendOtpRequest {
    /// Email address that would receive the email OTP.
    pub email: String,
    /// Phone number that would receive the SMS OTP.
    pub phone: String,
}

/// Body of `POST /api/auth/verify-otp-signup` (the main registration call).
#[derive(Deserialize)]
#[allow(dead_code)]
pub struct VerifyOtpSignUpRequest {
    /// Optional email. If blank, a placeholder `user_<id>@anulekh.app` is generated.
    #[serde(default)]
    pub email: Option<String>,
    /// Password, stored as plain text.
    pub password: String,
    /// Display name written to `profiles.full_name`.
    pub full_name: String,
    /// `"student"` or `"scribe"`; blank defaults to `"student"`.
    pub role: String,
    /// Phone number (currently not stored by this handler).
    #[serde(default)]
    pub phone: Option<String>,
    /// Email OTP (not checked while OTP verification is paused).
    #[serde(default)]
    pub email_otp: Option<String>,
    /// Mobile OTP (not checked while OTP verification is paused).
    #[serde(default)]
    pub mobile_otp: Option<String>,
}

/// `POST /api/auth/send-otp` – stub. OTP verification is paused, so this sends
/// nothing and always returns `{ "success": true, "message": ... }`.
pub async fn send_otp(
    _state: State<Arc<AppState>>,
    _payload: Json<SendOtpRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    // OTP verification paused for local testing flow
    Ok(Json(serde_json::json!({ 
        "success": true, 
        "message": "OTP verification paused for testing. Account will create automatically." 
    })))
}

/// `POST /api/auth/verify-otp-signup` – registers a new student or scribe.
///
/// OTPs are **not** verified at the moment. Creates a `users` row and a
/// `profiles` row (`full_name`, `role`), and returns the user with
/// `verification_status: "unverified"`.
///
/// Errors: `400` if a real (non-`@anulekh.app`) email is already registered;
/// `500` if inserting the user fails. Profile insert errors are ignored.
pub async fn verify_otp_signup(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<VerifyOtpSignUpRequest>,
) -> Result<Json<UserResponse>, (axum::http::StatusCode, String)> {
    let user_id = Uuid::new_v4().to_string()[..8].to_string();
    let raw_email = payload.email.unwrap_or_default().trim().to_string();
    let raw_phone = payload.phone.unwrap_or_default().trim().to_string();

    let has_real_email = !raw_email.is_empty() 
        && !raw_email.ends_with("@anulekh.app") 
        && !raw_email.ends_with("@anulekh.internal");

    // Duplicate check for real emails
    if has_real_email {
        let mut rows = state.db
            .query("SELECT id FROM users WHERE LOWER(email) = LOWER(?1)", [raw_email.clone()])
            .await
            .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        if rows.next().await.unwrap_or(None).is_some() {
            return Err((axum::http::StatusCode::BAD_REQUEST, "An account with this email already exists.".to_string()));
        }
    }

    // Phone normalization and duplicate check
    let phone_digits: String = raw_phone.chars().filter(|c| c.is_ascii_digit()).collect();
    let last_10_phone = if phone_digits.len() >= 10 {
        phone_digits[phone_digits.len() - 10..].to_string()
    } else {
        phone_digits.clone()
    };

    if !has_real_email && last_10_phone.is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            "Phone number or email address is required.".to_string(),
        ));
    }

    let formatted_phone = if last_10_phone.len() == 10 {
        format!("+91{}", last_10_phone)
    } else {
        raw_phone.clone()
    };

    // Store NULL in users.email when the user signed up with phone only (no synthetic @anulekh.app).
    let storage_email: Option<String> = if has_real_email {
        Some(raw_email.clone())
    } else {
        None
    };

    if last_10_phone.len() >= 10 {
        let mut phone_rows = state.db
            .query("SELECT id FROM profiles WHERE phone LIKE ?1 LIMIT 1", [format!("%{}", last_10_phone)])
            .await
            .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        if phone_rows.next().await.unwrap_or(None).is_some() {
            return Err((
                axum::http::StatusCode::BAD_REQUEST,
                "An account with this phone number already exists. Please sign in instead.".to_string(),
            ));
        }
    }

    let role_val = if payload.role.trim().is_empty() { "student".to_string() } else { payload.role.trim().to_string() };

    // Create the login row (email is NULL when omitted).
    state.db
        .execute(
            "INSERT INTO users (id, email, password, email_verified) VALUES (?1, ?2, ?3, 0)",
            (user_id.clone(), storage_email, payload.password),
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Create the profile row with phone and full_name.
    let _ = state.db
        .execute(
            "INSERT OR REPLACE INTO profiles (id, full_name, role, phone) VALUES (?1, ?2, ?3, ?4)",
            [user_id.clone(), payload.full_name.clone(), role_val.clone(), formatted_phone],
        )
        .await;

    // Return empty email if the user didn't register with a real email, so UI email box stays empty!
    let client_email = if has_real_email { raw_email.clone() } else { "".to_string() };

    // Send welcome email only when the user entered a real email address.
    if has_real_email {
        let welcome_email = raw_email;
        let welcome_name = payload.full_name;
        let welcome_role = role_val.clone();
        tokio::spawn(async move {
            if let Err(e) = crate::mailer::send_welcome_email(&welcome_email, &welcome_name, &welcome_role).await {
                tracing::error!("Failed to send welcome email to {}: {}", welcome_email, e);
            }
        });
    }

    Ok(Json(UserResponse {
        user: UserData {
            id: user_id,
            email: client_email,
            role: Some(role_val),
            verification_status: Some("unverified".to_string()),
            aadhar_number: None,
            email_verified: Some(false),
        },
    }))
}

/// Sends a plain-text email through [`crate::mailer::send_plain_email`].
pub async fn send_custom_email(to_email: &str, subject: &str, body: &str) -> Result<(), String> {
    crate::mailer::send_plain_email(to_email, subject, body).await
}

/// Emails a 6-digit OTP using the HTML verification template.
async fn send_smtp_email(to_email: &str, otp: &str) -> Result<(), String> {
    crate::mailer::send_verification_otp(to_email, otp).await
}

/// Sends an OTP by SMS through the Twilio Messages REST API (form-encoded POST,
/// HTTP basic auth). Needs `TWILIO_ACCOUNT_SID`, `TWILIO_AUTH_TOKEN` and
/// `TWILIO_PHONE_NUMBER`. Currently unused (mobile OTP is paused).
async fn send_twilio_sms(to_phone: &str, otp: &str) -> Result<(), String> {
    let account_sid = std::env::var("TWILIO_ACCOUNT_SID")
        .map_err(|_| "TWILIO_ACCOUNT_SID configuration env variable is missing".to_string())?;
    let auth_token = std::env::var("TWILIO_AUTH_TOKEN")
        .map_err(|_| "TWILIO_AUTH_TOKEN configuration env variable is missing".to_string())?;
    let from_phone = std::env::var("TWILIO_PHONE_NUMBER")
        .map_err(|_| "TWILIO_PHONE_NUMBER configuration env variable is missing".to_string())?;

    let url = format!(
        "https://api.twilio.com/2010-04-01/Accounts/{}/Messages.json",
        account_sid
    );

    let client = reqwest::Client::new();
    let body = format!(
        "Your Anulekh volunteer mobile verification code is: {}. Enter this code on the screen to complete registration.",
        otp
    );

    let params = [
        ("To", to_phone),
        ("From", &from_phone),
        ("Body", &body),
    ];

    let response = client
        .post(&url)
        .basic_auth(&account_sid, Some(&auth_token))
        .form(&params)
        .send()
        .await
        .map_err(|e| format!("Twilio HTTP dispatch failure: {}", e))?;

    if !response.status().is_success() {
        let error_body = response.text().await.unwrap_or_default();
        return Err(format!("Twilio API rejected message: {}", error_body));
    }

    Ok(())
}

/// Body of `POST /api/auth/delete-account`.
#[derive(Deserialize)]
pub struct DeleteAccountRequest {
    /// Id of the user to delete.
    pub user_id: String,
}

/// `POST /api/auth/delete-account` – permanently deletes a user and related rows.
///
/// Deletes, in order: their chat messages, notifications, scribe applications,
/// exam requests where they are the student or the scribe, their profile, and
/// finally the `users` row. Stops with `500` at the first failing statement
/// (earlier deletes are not rolled back). Assignment requests, reviews and
/// support tickets are not touched.
///
/// No authentication: the caller is trusted to pass its own `user_id`.
pub async fn delete_account(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<DeleteAccountRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    let uid = payload.user_id;

    // Delete chat messages
    state.db.execute("DELETE FROM chat_messages WHERE sender_id = ?1", [uid.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Delete notifications
    state.db.execute("DELETE FROM notifications WHERE user_id = ?1", [uid.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Delete applications
    state.db.execute("DELETE FROM scribe_applications WHERE scribe_id = ?1", [uid.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Delete exam requests (where they are the scribe or student)
    state.db.execute("DELETE FROM exam_requests WHERE student_id = ?1 OR scribe_id = ?2", [uid.clone(), uid.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Delete profiles
    state.db.execute("DELETE FROM profiles WHERE id = ?1", [uid.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Delete user
    state.db.execute("DELETE FROM users WHERE id = ?1", [uid.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true, "message": "Account deleted successfully from SQLite database" })))
}

/// Body of `POST /api/auth/forgot-password`.
#[derive(Deserialize)]
pub struct ForgotPasswordRequest {
    /// Email of the account to reset (trimmed; matched exactly).
    pub email: String,
}

/// Body of `POST /api/auth/reset-password`.
#[derive(Deserialize)]
pub struct ResetPasswordRequest {
    /// Email the OTP was sent to.
    pub email: String,
    /// The 6-digit code from the email.
    pub otp: String,
    /// New password, stored as plain text.
    pub new_password: String,
}

/// `POST /api/auth/forgot-password` – starts a password reset.
///
/// Checks that the email exists, generates a random 6-digit OTP, stores it in
/// `AppState::otps` for 5 minutes (replacing any earlier code for that email)
/// and emails it via [`send_smtp_email`].
///
/// Errors: `400` if no account uses this email; `500` if the email cannot be sent.
pub async fn forgot_password(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<ForgotPasswordRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    let email = payload.email.trim().to_lowercase();
    if email.is_empty() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "Email is required.".to_string()));
    }

    // Verify if user exists
    let mut rows = state.db
        .query("SELECT id FROM users WHERE LOWER(email) = LOWER(?1)", [email.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if rows.next().await.unwrap_or(None).is_none() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "No account registered with this email.".to_string()));
    }

    // Generate random 6-digit OTP
    let email_otp_val = (Uuid::new_v4().as_u128() % 900000 + 100000).to_string();

    // Store in state.otps Map
    {
        let mut otps = state.otps.lock().unwrap();
        otps.insert(
            email.clone(),
            (email_otp_val.clone(), "".to_string(), std::time::Instant::now() + std::time::Duration::from_secs(300))
        );
    }

    // Send email
    send_smtp_email(&email, &email_otp_val).await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok(Json(serde_json::json!({ "success": true, "message": "Verification OTP sent to your email." })))
}

/// `POST /api/auth/reset-password` – finishes a password reset.
///
/// Validates the OTP stored by [`forgot_password`] (must exist, be unexpired and
/// match), removes it so it cannot be reused, then updates `users.password`.
///
/// Errors: `400` for a missing, expired or wrong code; `500` on DB errors.
/// An expired or wrong code stays in the map until replaced or the server restarts.
pub async fn reset_password(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<ResetPasswordRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    let email = payload.email.trim().to_lowercase();
    let otp = payload.otp.trim().to_string();

    // Verify OTP
    {
        let mut otps = state.otps.lock().unwrap();
        if let Some((stored_email_otp, _, expires_at)) = otps.get(&email) {
            if std::time::Instant::now() > *expires_at {
                return Err((axum::http::StatusCode::BAD_REQUEST, "OTP has expired.".to_string()));
            }
            if stored_email_otp != &otp {
                return Err((axum::http::StatusCode::BAD_REQUEST, "Invalid email verification code.".to_string()));
            }
        } else {
            return Err((axum::http::StatusCode::BAD_REQUEST, "Verification code not found or expired.".to_string()));
        }
        // Remove after successful verification
        otps.remove(&email);
    }

    // Update password in users table
    state.db
        .execute("UPDATE users SET password = ?1 WHERE LOWER(email) = LOWER(?2)", [payload.new_password, email])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "success": true, "message": "Password reset successfully. Please login with your new password." })))
}

/// Body of `POST /api/auth/google-login`. Exactly one of `id_token` / `access_token` is sent.
#[derive(Deserialize)]
pub struct GoogleLoginRequest {
    /// Google ID token from the native apps' Google Sign-In (account chooser).
    pub id_token: Option<String>,
    /// Google OAuth access token from the web sign-in popup (Google Identity Services).
    pub access_token: Option<String>,
    /// Role for a new account: `"student"` or `"scribe"`. Required only when the Google email has
    /// no account yet; ignored for existing users.
    pub role: Option<String>,
    /// Phone for a newly auto-registered user; ignored for existing users.
    pub phone: Option<String>,
}

/// The subset of Google's `tokeninfo` response that we read (ID token or access token).
#[derive(Deserialize, Serialize)]
pub struct GoogleTokenInfo {
    /// Email address of the Google account (present when the `email` scope was granted).
    pub email: Option<String>,
    /// Display name of the Google account, if shared (ID tokens only).
    pub name: Option<String>,
    /// OAuth client ID the token was issued to; must be one of `GOOGLE_CLIENT_IDS`.
    pub aud: Option<String>,
    /// Issuer; Google uses `accounts.google.com` or `https://accounts.google.com` (ID tokens only).
    pub iss: Option<String>,
    /// Whether Google verified the email (`"true"` as a string from tokeninfo, or a bool).
    pub email_verified: Option<serde_json::Value>,
}

/// Google's OpenID `userinfo` response; used for the display name of web (access-token) sign-ins.
#[derive(Deserialize)]
struct GoogleUserInfo {
    name: Option<String>,
}

/// Comma-separated `GOOGLE_CLIENT_IDS` env var as a list (empty when unset).
fn google_client_ids() -> Vec<String> {
    std::env::var("GOOGLE_CLIENT_IDS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Verifies a Google ID token or access token with Google and returns `(email, display name)`.
///
/// Both are checked with `https://oauth2.googleapis.com/tokeninfo` (rejects forged and expired
/// tokens); then the audience must be one of `allowed_client_ids` and the email must be verified.
/// ID tokens must also come from Google's issuer. For access tokens the name is read from the
/// `userinfo` endpoint (best effort).
async fn verify_google_identity(
    id_token: Option<&str>,
    access_token: Option<&str>,
    allowed_client_ids: &[String],
) -> Result<(String, String), (axum::http::StatusCode, String)> {
    let client = reqwest::Client::new();
    let (param, token) = match (id_token, access_token) {
        (Some(t), _) => ("id_token", t),
        (None, Some(t)) => ("access_token", t),
        (None, None) => return Err((axum::http::StatusCode::BAD_REQUEST, "Missing Google sign-in token.".to_string())),
    };

    let res = client
        .get("https://oauth2.googleapis.com/tokeninfo")
        .query(&[(param, token)])
        .send()
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to verify Google token: {}", e)))?;
    if !res.status().is_success() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "Invalid or expired Google sign-in. Please try again.".to_string()));
    }
    let token_info = res.json::<GoogleTokenInfo>()
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to parse Google response: {}", e)))?;

    let aud_ok = token_info.aud.as_deref().map_or(false, |aud| allowed_client_ids.iter().any(|id| id == aud));
    if !aud_ok {
        tracing::warn!("google_login: token audience {:?} is not in GOOGLE_CLIENT_IDS", token_info.aud);
        return Err((axum::http::StatusCode::BAD_REQUEST, "This Google sign-in was not issued for Anulekh.".to_string()));
    }
    if param == "id_token" {
        let iss_ok = matches!(token_info.iss.as_deref(), Some("accounts.google.com") | Some("https://accounts.google.com"));
        if !iss_ok {
            return Err((axum::http::StatusCode::BAD_REQUEST, "Invalid Google sign-in.".to_string()));
        }
    }
    let verified = match &token_info.email_verified {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::String(s)) => s == "true",
        _ => false,
    };
    let email = token_info.email.as_deref().map(|e| e.trim().to_lowercase()).unwrap_or_default();
    if email.is_empty() || !verified {
        return Err((axum::http::StatusCode::BAD_REQUEST, "Your Google account's email address is not verified.".to_string()));
    }

    let mut name = token_info.name.filter(|n| !n.trim().is_empty());
    if name.is_none() && param == "access_token" {
        if let Ok(r) = client
            .get("https://openidconnect.googleapis.com/v1/userinfo")
            .bearer_auth(token)
            .send()
            .await
        {
            if let Ok(info) = r.json::<GoogleUserInfo>().await {
                name = info.name.filter(|n| !n.trim().is_empty());
            }
        }
    }
    Ok((email, name.unwrap_or_else(|| "Google User".to_string())))
}

/// `POST /api/auth/google-login` – signs in with Google, registering on first use.
///
/// Accepts an ID token (native apps) or an access token (web popup); see
/// [`verify_google_identity`] for the checks. Only tokens issued to Anulekh's own OAuth client(s)
/// in the `GOOGLE_CLIENT_IDS` env var are accepted.
///
/// - Existing email: signs in and returns the user with role / verification status / Aadhaar.
/// - New email without `role` or `phone`: `428 ROLE_REQUIRED` (plain text) — the app shows its
///   "One last step" card (Student/Scribe, then mobile number) and calls again with the same token.
/// - New email with `role` and `phone`: the phone is stored as `+91` + last 10 digits and must not
///   belong to another account (same rule as `signup`); creates a `users` row (random password,
///   email verified) and a `profiles` row with the Google name, role, phone and
///   `verification_status = 'unverified'`, so the user goes through the normal verification steps.
///
/// Errors: `400` missing/invalid/foreign/unverified token, bad role or phone; `409` phone already
/// used; `428 ROLE_REQUIRED`; `503` when `GOOGLE_CLIENT_IDS` is not set; `500` on network, parse or
/// DB errors.
pub async fn google_login(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<GoogleLoginRequest>,
) -> Result<Json<UserResponse>, (axum::http::StatusCode, String)> {
    let id_token = payload.id_token.as_deref().map(str::trim).filter(|t| !t.is_empty());
    let access_token = payload.access_token.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if id_token.is_none() && access_token.is_none() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "Missing Google sign-in token.".to_string()));
    }

    // Only tokens issued to Anulekh's own OAuth client(s) are accepted.
    let allowed_client_ids = google_client_ids();
    if allowed_client_ids.is_empty() {
        tracing::error!("google_login: GOOGLE_CLIENT_IDS is not set; refusing Google sign-in");
        return Err((
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "Google sign-in is not available right now. Please sign in with your email or phone.".to_string(),
        ));
    }

    let (email, name) = verify_google_identity(id_token, access_token, &allowed_client_ids).await?;

    // Check if user exists in SQLite db (case-insensitive email match)
    let mut rows = state.db
        .query("SELECT id FROM users WHERE LOWER(email) = LOWER(?1)", [email.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if let Some(row) = rows.next().await.unwrap_or(None) {
        let user_id: String = row.get(0).unwrap();
        // Also fetch profile role, verification_status, and aadhar_number if exists
        let mut prof_rows = state.db.query("SELECT role, verification_status, aadhar_number FROM profiles WHERE id = ?1", [user_id.clone()]).await.ok();
        let (role, verif, aadhar) = if let Some(ref mut pr) = prof_rows {
            if let Ok(Some(p_row)) = pr.next().await {
                (p_row.get(0).ok().flatten(), p_row.get(1).ok().flatten(), p_row.get(2).ok().flatten())
            } else {
                (None, None, None)
            }
        } else {
            (None, None, None)
        };

        Ok(Json(UserResponse {
            user: UserData {
                id: user_id,
                email,
                role,
                verification_status: verif,
                aadhar_number: aadhar,
                email_verified: Some(true),
            },
        }))
    } else {
        // New Google account: the app must first collect the role ("Student or Scribe?") and a mobile
        // number. Until both are sent it gets `428 ROLE_REQUIRED` and shows its "One last step" card.
        let selected_role = match payload.role.as_deref().map(str::trim) {
            Some("student") => "student".to_string(),
            Some("scribe") => "scribe".to_string(),
            Some(_) => return Err((axum::http::StatusCode::BAD_REQUEST, "Invalid role.".to_string())),
            None => return Err((axum::http::StatusCode::PRECONDITION_REQUIRED, "ROLE_REQUIRED".to_string())),
        };
        let raw_phone = payload.phone.as_deref().map(str::trim).unwrap_or_default().to_string();
        if raw_phone.is_empty() {
            return Err((axum::http::StatusCode::PRECONDITION_REQUIRED, "ROLE_REQUIRED".to_string()));
        }
        // Same phone format and duplicate rule as the normal sign-up (`signup`): +91 + last 10 digits,
        // one account per number (so phone + password login stays unambiguous).
        let phone_digits: String = raw_phone.chars().filter(|c| c.is_ascii_digit()).collect();
        if phone_digits.len() < 10 {
            return Err((axum::http::StatusCode::BAD_REQUEST, "Please enter a valid 10-digit mobile number.".to_string()));
        }
        let last_10_phone = phone_digits[phone_digits.len() - 10..].to_string();
        let mut phone_rows = state.db
            .query("SELECT id FROM profiles WHERE phone LIKE ?1 LIMIT 1", [format!("%{}", last_10_phone)])
            .await
            .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        if phone_rows.next().await.unwrap_or(None).is_some() {
            return Err((
                axum::http::StatusCode::CONFLICT,
                "An account with this phone number already exists. Please sign in with your phone number instead.".to_string(),
            ));
        }
        let phone_num = format!("+91{}", last_10_phone);
        let user_id = Uuid::new_v4().to_string()[..8].to_string();
        let random_password = Uuid::new_v4().to_string()[..12].to_string();

        // Insert into users (Google accounts come with a verified email)
        state.db
            .execute(
                "INSERT INTO users (id, email, password, email_verified) VALUES (?1, ?2, ?3, 1)",
                (user_id.clone(), email.clone(), random_password),
            )
            .await
            .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        // Insert into profiles
        state.db
            .execute(
                "INSERT INTO profiles (id, full_name, role, verification_status, phone) VALUES (?1, ?2, ?3, 'unverified', ?4)",
                [user_id.clone(), name.clone(), selected_role.clone(), phone_num],
            )
            .await
            .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let welcome_email = email.clone();
        let welcome_name = name;
        let welcome_role = selected_role.clone();
        tokio::spawn(async move {
            if let Err(e) = crate::mailer::send_welcome_email(&welcome_email, &welcome_name, &welcome_role).await {
                tracing::error!("Failed to send welcome email to {}: {}", welcome_email, e);
            }
        });

        Ok(Json(UserResponse {
            user: UserData {
                id: user_id,
                email,
                role: Some(selected_role),
                verification_status: Some("unverified".to_string()),
                aadhar_number: None,
                email_verified: Some(true),
            },
        }))
    }
}

/// Body of `POST /api/auth/update-email`.
#[derive(Deserialize)]
pub struct UpdateEmailRequest {
    /// User id whose email is being updated.
    pub user_id: String,
    /// New email address (empty string clears email to `NULL`).
    pub email: String,
}

/// `POST /api/auth/update-email` – sets or clears an optional email on an existing account.
///
/// Resets `email_verified` to `0` when changed. Enforces uniqueness across non-null emails.
pub async fn update_email(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<UpdateEmailRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    let uid = payload.user_id.trim().to_string();
    if uid.is_empty() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "user_id is required.".to_string()));
    }

    let clean_email = payload.email.trim().to_lowercase();
    if clean_email.is_empty() {
        state.db
            .execute("UPDATE users SET email = NULL, email_verified = 0 WHERE id = ?1", [uid])
            .await
            .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        return Ok(Json(serde_json::json!({
            "success": true,
            "email": "",
            "email_verified": false,
        })));
    }

    if !clean_email.contains('@') || !clean_email.contains('.') {
        return Err((axum::http::StatusCode::BAD_REQUEST, "Please enter a valid email address.".to_string()));
    }

    let mut dup = state.db
        .query("SELECT id FROM users WHERE LOWER(email) = LOWER(?1) AND id != ?2 LIMIT 1", [clean_email.clone(), uid.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if dup.next().await.unwrap_or(None).is_some() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "This email is already registered to another account.".to_string()));
    }

    state.db
        .execute(
            "UPDATE users SET email = ?1, email_verified = 0 WHERE id = ?2",
            (clean_email.clone(), uid),
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({
        "success": true,
        "email": clean_email,
        "email_verified": false,
    })))
}

/// Body of `POST /api/auth/send-email-otp`.
#[derive(Deserialize)]
pub struct SendEmailOtpRequest {
    /// Optional user id (used to exclude the caller from the uniqueness check).
    pub user_id: Option<String>,
    /// Email address to verify.
    pub email: String,
}

/// `POST /api/auth/send-email-otp` – emails a 6-digit verification code so a user can verify their email anytime.
pub async fn send_email_otp(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<SendEmailOtpRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    let clean_email = payload.email.trim().to_lowercase();
    if clean_email.is_empty() || !clean_email.contains('@') || !clean_email.contains('.') {
        return Err((axum::http::StatusCode::BAD_REQUEST, "Please enter a valid email address.".to_string()));
    }

    let uid = payload.user_id.unwrap_or_default().trim().to_string();
    let mut dup = state.db
        .query("SELECT id FROM users WHERE LOWER(email) = LOWER(?1) AND id != ?2 LIMIT 1", [clean_email.clone(), uid])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if dup.next().await.unwrap_or(None).is_some() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "This email is already registered to another account.".to_string()));
    }

    let otp_val = (Uuid::new_v4().as_u128() % 900000 + 100000).to_string();
    let key = format!("verify:{}", clean_email);
    {
        let mut otps = state.otps.lock().unwrap();
        otps.insert(
            key,
            (otp_val.clone(), "".to_string(), std::time::Instant::now() + std::time::Duration::from_secs(300)),
        );
    }

    send_smtp_email(&clean_email, &otp_val)
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok(Json(serde_json::json!({
        "success": true,
        "message": "Verification OTP sent to your email."
    })))
}

/// Body of `POST /api/auth/verify-email-otp`.
#[derive(Deserialize)]
pub struct VerifyEmailOtpRequest {
    /// User id whose email is being verified.
    pub user_id: String,
    /// Email address the OTP was sent to.
    pub email: String,
    /// 6-digit OTP code.
    pub otp: String,
}

/// `POST /api/auth/verify-email-otp` – verifies the 6-digit OTP and marks `users.email` as verified.
pub async fn verify_email_otp(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<VerifyEmailOtpRequest>,
) -> Result<Json<serde_json::Value>, (axum::http::StatusCode, String)> {
    let uid = payload.user_id.trim().to_string();
    let clean_email = payload.email.trim().to_lowercase();
    let otp = payload.otp.trim().to_string();

    if uid.is_empty() || clean_email.is_empty() || otp.is_empty() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "user_id, email and otp are required.".to_string()));
    }

    let key = format!("verify:{}", clean_email);
    {
        let mut otps = state.otps.lock().unwrap();
        if let Some((stored_otp, _, expires_at)) = otps.get(&key) {
            if std::time::Instant::now() > *expires_at {
                return Err((axum::http::StatusCode::BAD_REQUEST, "Verification code has expired.".to_string()));
            }
            if stored_otp != &otp {
                return Err((axum::http::StatusCode::BAD_REQUEST, "Invalid verification code.".to_string()));
            }
        } else {
            return Err((axum::http::StatusCode::BAD_REQUEST, "Verification code not found or expired.".to_string()));
        }
        otps.remove(&key);
    }

    let mut dup = state.db
        .query("SELECT id FROM users WHERE LOWER(email) = LOWER(?1) AND id != ?2 LIMIT 1", [clean_email.clone(), uid.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if dup.next().await.unwrap_or(None).is_some() {
        return Err((axum::http::StatusCode::BAD_REQUEST, "This email is already registered to another account.".to_string()));
    }

    state.db
        .execute(
            "UPDATE users SET email = ?1, email_verified = 1 WHERE id = ?2",
            (clean_email.clone(), uid),
        )
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({
        "success": true,
        "email": clean_email,
        "email_verified": true,
        "message": "Email verified successfully."
    })))
}


