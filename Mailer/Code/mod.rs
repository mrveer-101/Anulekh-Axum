//! Anulekh Mailer module (`Mailer/Code/mod.rs` + `Mailer/Template/*.html`).
//!
//! Uses Gmail SMTP (`smtp.gmail.com:465`) configured via environment variables:
//! - `SMTP_EMAIL` (e.g. `support.anulekh@gmail.com`)
//! - `SMTP_PASSWORD` (16-char Google App Password)
//! - `SMTP_FROM_NAME` (optional, defaults to `Team Anulekh`)
//! - `PUBLIC_BASE_URL` (optional, defaults to `https://anulekh-axum.onrender.com`)

use lettre::message::{header::ContentType, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::db::DbEngine;

const TPL_VERIFICATION_OTP: &str = include_str!("../Template/verification_otp.html");
const TPL_WELCOME: &str = include_str!("../Template/welcome.html");
const TPL_SCRIBE_DIGEST: &str = include_str!("../Template/scribe_digest.html");
const TPL_APP_SUBMITTED: &str = include_str!("../Template/application_submitted.html");
const TPL_REQ_CONFIRMED: &str = include_str!("../Template/request_confirmed.html");
const TPL_EXAM_REMINDER: &str = include_str!("../Template/exam_reminder.html");

/// Rate-limit state for occasional scribe digest broadcasts (at most once per 24h).
static LAST_DIGEST_SENT: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));

/// Deduplication set for 1-day-before exam reminders: `(request_id, recipient_email, date_str)`.
static SENT_REMINDERS: LazyLock<Mutex<HashSet<(i64, String, String)>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// Returns true if `email` looks like a real, deliverable email address (never synthetic/empty).
pub fn is_real_email(email: &str) -> bool {
    let s = email.trim().to_lowercase();
    !s.is_empty()
        && s.contains('@')
        && s.contains('.')
        && !s.ends_with("@anulekh.app")
        && !s.ends_with("@anulekh.internal")
        && !s.starts_with("phone_")
        && !s.starts_with("user_")
}

fn logo_url() -> String {
    let base = std::env::var("PUBLIC_BASE_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "https://anulekh-axum.onrender.com".to_string());
    format!("{}/logo.png", base)
}

fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn smtp_config() -> Result<(String, String, String), String> {
    let smtp_password = std::env::var("SMTP_PASSWORD")
        .map_err(|_| "SMTP_PASSWORD configuration env variable is missing".to_string())?;
    let smtp_email = std::env::var("SMTP_EMAIL")
        .map_err(|_| "SMTP_EMAIL configuration env variable is missing".to_string())?
        .trim()
        .to_string();
    if smtp_email.is_empty() {
        return Err("SMTP_EMAIL configuration env variable is empty".to_string());
    }
    let from_name = std::env::var("SMTP_FROM_NAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Team Anulekh".to_string());
    Ok((smtp_email, smtp_password, from_name))
}

/// If `MAILER_WEBHOOK_URL` is set, sends the email via HTTPS POST (port 443, works on Render free tier).
async fn try_send_via_webhook(
    to_email: &str,
    subject: &str,
    html_body: Option<&str>,
    text_body: &str,
) -> Option<Result<(), String>> {
    let url = std::env::var("MAILER_WEBHOOK_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;

    let secret = std::env::var("MAILER_WEBHOOK_SECRET").unwrap_or_default();
    let from_name = std::env::var("SMTP_FROM_NAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Team Anulekh".to_string());
    let reply_to = std::env::var("SMTP_EMAIL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "support.anulekh@gmail.com".to_string());

    let mut payload = serde_json::json!({
        "secret": secret,
        "to": to_email,
        "subject": subject,
        "text": text_body,
        "from_name": from_name,
        "reply_to": reply_to,
    });
    if let Some(html) = html_body {
        payload["html"] = serde_json::Value::String(html.to_string());
    }

    let client = reqwest::Client::new();
    let res = client.post(&url).json(&payload).send().await;
    match res {
        Ok(resp) if resp.status().is_success() => {
            let body = resp.text().await.unwrap_or_default();
            if body.contains("\"error\"") && !body.contains("\"ok\":true") {
                Some(Err(format!("Mailer webhook error: {}", body)))
            } else {
                Some(Ok(()))
            }
        }
        Ok(resp) => {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            Some(Err(format!("Mailer webhook HTTP {}: {}", status, body)))
        }
        Err(e) => Some(Err(format!("Mailer webhook request failed: {}", e))),
    }
}

/// Sends a multipart HTML + plain-text email via HTTPS webhook (if configured) or Gmail SMTP.
pub async fn send_html_email(
    to_email: &str,
    subject: &str,
    html_body: &str,
    text_fallback: &str,
) -> Result<(), String> {
    let clean_to = to_email.trim();
    if !is_real_email(clean_to) {
        return Err("Recipient does not have a valid email address".to_string());
    }

    if let Some(webhook_result) = try_send_via_webhook(clean_to, subject, Some(html_body), text_fallback).await {
        return webhook_result;
    }

    let (smtp_email, smtp_password, from_name) = smtp_config()?;
    let from_header = format!("{} <{}>", from_name, smtp_email);

    let email = Message::builder()
        .from(from_header.parse().map_err(|e: lettre::address::AddressError| e.to_string())?)
        .reply_to(smtp_email.parse().map_err(|e: lettre::address::AddressError| e.to_string())?)
        .to(clean_to.parse().map_err(|e: lettre::address::AddressError| e.to_string())?)
        .subject(subject)
        .multipart(
            MultiPart::alternative()
                .singlepart(
                    SinglePart::builder()
                        .header(ContentType::TEXT_PLAIN)
                        .body(text_fallback.to_string()),
                )
                .singlepart(
                    SinglePart::builder()
                        .header(ContentType::TEXT_HTML)
                        .body(html_body.to_string()),
                ),
        )
        .map_err(|e| e.to_string())?;

    let creds = Credentials::new(smtp_email, smtp_password);
    let mailer = SmtpTransport::relay("smtp.gmail.com")
        .map_err(|e| e.to_string())?
        .credentials(creds)
        .port(465)
        .build();

    tokio::task::spawn_blocking(move || mailer.send(&email))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// Sends a plain-text email via HTTPS webhook (if configured) or Gmail SMTP (used by Admin Compose/Reply).
pub async fn send_plain_email(to_email: &str, subject: &str, body: &str) -> Result<(), String> {
    let clean_to = to_email.trim();
    if !is_real_email(clean_to) {
        return Err("Recipient does not have a valid email address".to_string());
    }

    if let Some(webhook_result) = try_send_via_webhook(clean_to, subject, None, body).await {
        return webhook_result;
    }

    let (smtp_email, smtp_password, from_name) = smtp_config()?;
    let from_header = format!("{} <{}>", from_name, smtp_email);

    let email = Message::builder()
        .from(from_header.parse().map_err(|e: lettre::address::AddressError| e.to_string())?)
        .reply_to(smtp_email.parse().map_err(|e: lettre::address::AddressError| e.to_string())?)
        .to(clean_to.parse().map_err(|e: lettre::address::AddressError| e.to_string())?)
        .subject(subject)
        .body(body.to_string())
        .map_err(|e| e.to_string())?;

    let creds = Credentials::new(smtp_email, smtp_password);
    let mailer = SmtpTransport::relay("smtp.gmail.com")
        .map_err(|e| e.to_string())?
        .credentials(creds)
        .port(465)
        .build();

    tokio::task::spawn_blocking(move || mailer.send(&email))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// Template 1: 6-digit OTP verification email.
pub async fn send_verification_otp(to_email: &str, otp: &str) -> Result<(), String> {
    let html = TPL_VERIFICATION_OTP
        .replace("{{LOGO_URL}}", &logo_url())
        .replace("{{OTP_CODE}}", &html_escape(otp));
    let text = format!(
        "Anulekh Email Verification\n\nUse the 6-digit verification code below to confirm your email address on Anulekh:\n\nOTP Code: {}\n\nThis code expires in 5 minutes. If you did not request this code, you can ignore this email.\n\nTeam Anulekh\nsupport.anulekh@gmail.com",
        otp
    );
    send_html_email(to_email, "Your Anulekh verification code", &html, &text).await
}

/// Template 2: Welcome email on account creation (only sent if user entered a real email).
pub async fn send_welcome_email(to_email: &str, user_name: &str, role: &str) -> Result<(), String> {
    if !is_real_email(to_email) {
        return Ok(());
    }
    let display_name = if user_name.trim().is_empty() { "Friend" } else { user_name.trim() };
    let role_label = if role.trim().eq_ignore_ascii_case("scribe") {
        "Volunteer Scribe"
    } else {
        "Student"
    };
    let html = TPL_WELCOME
        .replace("{{LOGO_URL}}", &logo_url())
        .replace("{{USER_NAME}}", &html_escape(display_name))
        .replace("{{ROLE_LABEL}}", role_label);
    let text = format!(
        "Hi {},\n\nThank you for joining Anulekh as a {}. Your account is ready to use.\n\nYou can optionally verify your email anytime in Account -> Settings so you can easily recover your password and receive exam updates.\n\nTeam Anulekh\nsupport.anulekh@gmail.com",
        display_name, role_label
    );
    send_html_email(to_email, "Welcome to Anulekh", &html, &text).await
}

/// Template 4: Scribe confirmation when they apply for a request.
pub async fn send_application_submitted_email(
    db: &DbEngine,
    scribe_id: &str,
    request_id: i64,
    req_type: &str,
) -> Result<(), String> {
    let mut u_rows = db
        .query(
            "SELECT u.email, COALESCE(p.full_name, 'Volunteer') FROM users u LEFT JOIN profiles p ON u.id = p.id WHERE u.id = ?1 LIMIT 1",
            [scribe_id.to_string()],
        )
        .await
        .map_err(|e| e.to_string())?;

    let Some(u_row) = u_rows.next().await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let scribe_email: String = u_row.get::<Option<String>>(0).ok().flatten().unwrap_or_default();
    if !is_real_email(&scribe_email) {
        return Ok(());
    }
    let scribe_name: String = u_row.get::<Option<String>>(1).ok().flatten().unwrap_or_else(|| "Volunteer".to_string());

    let (subject, date, venue) = fetch_request_summary(db, request_id, req_type).await;
    let html = TPL_APP_SUBMITTED
        .replace("{{LOGO_URL}}", &logo_url())
        .replace("{{REQUEST_ID}}", &request_id.to_string())
        .replace("{{SCRIBE_NAME}}", &html_escape(&scribe_name))
        .replace("{{SUBJECT}}", &html_escape(&subject))
        .replace("{{EXAM_DATE}}", &html_escape(&date))
        .replace("{{EXAM_VENUE}}", &html_escape(&venue));
    let text = format!(
        "Hi {},\n\nThank you for volunteering to support a student on Anulekh. We have recorded your scribe application:\nRequest ID: {}\nSubject: {}\nDate: {}\nVenue / Info: {}\n\nYou will receive a confirmation email as soon as the student or our team confirms the match. You can also check your status anytime in the Anulekh app.\n\nTeam Anulekh\nsupport.anulekh@gmail.com",
        scribe_name, request_id, subject, date, venue
    );
    send_html_email(&scribe_email, &format!("Anulekh: Scribe application received for {}", subject), &html, &text).await
}

/// Template 5: Confirmation sent when a request is matched/confirmed.
pub async fn send_request_confirmed_emails(
    db: &DbEngine,
    request_id: i64,
    req_type: &str,
) -> Result<(), String> {
    let table = if req_type == "assignment" { "assignment_requests" } else { "exam_requests" };
    let sql = if req_type == "assignment" {
        format!("SELECT student_id, scribe_id, COALESCE(subject, assignment_title, 'Assignment'), COALESCE(deadline, 'TBD'), COALESCE(description, 'Online / Written') FROM {} WHERE id = ?1 LIMIT 1", table)
    } else {
        format!("SELECT student_id, scribe_id, COALESCE(subject, 'Exam'), COALESCE(exam_date, 'TBD'), COALESCE(exam_venue, 'TBD') FROM {} WHERE id = ?1 LIMIT 1", table)
    };

    let mut rows = db.query(&sql, [request_id]).await.map_err(|e| e.to_string())?;
    let Some(row) = rows.next().await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let student_id: String = row.get::<Option<String>>(0).ok().flatten().unwrap_or_default();
    let scribe_id: String = row.get::<Option<String>>(1).ok().flatten().unwrap_or_default();
    let subject: String = row.get::<Option<String>>(2).ok().flatten().unwrap_or_else(|| "Exam".to_string());
    let exam_date: String = row.get::<Option<String>>(3).ok().flatten().unwrap_or_else(|| "TBD".to_string());
    let exam_venue: String = row.get::<Option<String>>(4).ok().flatten().unwrap_or_else(|| "TBD".to_string());

    let (student_email, student_name) = fetch_user_contact(db, &student_id).await;
    let (scribe_email, scribe_name) = if scribe_id.is_empty() {
        (String::new(), "Assigned Scribe".to_string())
    } else {
        fetch_user_contact(db, &scribe_id).await
    };

    if is_real_email(&student_email) {
        let html = TPL_REQ_CONFIRMED
            .replace("{{LOGO_URL}}", &logo_url())
            .replace("{{REQUEST_ID}}", &request_id.to_string())
            .replace("{{RECIPIENT_NAME}}", &html_escape(&student_name))
            .replace("{{SUBJECT}}", &html_escape(&subject))
            .replace("{{EXAM_DATE}}", &html_escape(&exam_date))
            .replace("{{EXAM_VENUE}}", &html_escape(&exam_venue))
            .replace("{{COUNTERPART_LABEL}}", "Assigned Scribe")
            .replace("{{COUNTERPART_NAME}}", &html_escape(&scribe_name));
        let text = format!(
            "Hi {},\n\nYour Anulekh request #{} is confirmed and matched.\nSubject: {}\nDate: {}\nVenue / Info: {}\nAssigned Scribe: {}\n\nOpen the Anulekh app to coordinate in chat.\n\nTeam Anulekh\nsupport.anulekh@gmail.com",
            student_name, request_id, subject, exam_date, exam_venue, scribe_name
        );
        let _ = send_html_email(&student_email, &format!("Anulekh: Scribe match confirmed for {}", subject), &html, &text).await;
    }

    if is_real_email(&scribe_email) {
        let html = TPL_REQ_CONFIRMED
            .replace("{{LOGO_URL}}", &logo_url())
            .replace("{{REQUEST_ID}}", &request_id.to_string())
            .replace("{{RECIPIENT_NAME}}", &html_escape(&scribe_name))
            .replace("{{SUBJECT}}", &html_escape(&subject))
            .replace("{{EXAM_DATE}}", &html_escape(&exam_date))
            .replace("{{EXAM_VENUE}}", &html_escape(&exam_venue))
            .replace("{{COUNTERPART_LABEL}}", "Student")
            .replace("{{COUNTERPART_NAME}}", &html_escape(&student_name));
        let text = format!(
            "Hi {},\n\nYou are confirmed for Anulekh request #{}.\nSubject: {}\nDate: {}\nVenue / Info: {}\nStudent: {}\n\nOpen the Anulekh app to coordinate in chat.\n\nTeam Anulekh\nsupport.anulekh@gmail.com",
            scribe_name, request_id, subject, exam_date, exam_venue, student_name
        );
        let _ = send_html_email(&scribe_email, &format!("Anulekh: Scribe match confirmed for {}", subject), &html, &text).await;
    }

    Ok(())
}

/// Template 3: Occasional Scribe Request Digest when 4 or more pending requests exist.
pub async fn send_scribe_digest_if_needed(db: &DbEngine, force: bool) -> Result<usize, String> {
    if !force {
        let guard = LAST_DIGEST_SENT.lock().unwrap();
        if let Some(last) = *guard {
            if last.elapsed() < Duration::from_secs(24 * 3600) {
                return Ok(0);
            }
        }
    }

    let mut pending_items: Vec<(String, String, String)> = vec![];
    if let Ok(mut rows) = db
        .query(
            "SELECT COALESCE(subject, 'Exam'), COALESCE(exam_date, 'TBD'), COALESCE(exam_venue, 'Venue TBD')
             FROM exam_requests WHERE status = 'pending' OR status IS NULL ORDER BY id DESC LIMIT 10",
            (),
        )
        .await
    {
        while let Ok(Some(r)) = rows.next().await {
            pending_items.push((
                r.get::<Option<String>>(0).ok().flatten().unwrap_or_else(|| "Exam".to_string()),
                r.get::<Option<String>>(1).ok().flatten().unwrap_or_else(|| "TBD".to_string()),
                r.get::<Option<String>>(2).ok().flatten().unwrap_or_else(|| "Venue TBD".to_string()),
            ));
        }
    }

    if let Ok(mut rows) = db
        .query(
            "SELECT COALESCE(subject, assignment_title, 'Assignment'), COALESCE(deadline, 'TBD'), COALESCE(academic_level, 'Assignment')
             FROM assignment_requests WHERE status = 'pending' OR status IS NULL ORDER BY id DESC LIMIT 10",
            (),
        )
        .await
    {
        while let Ok(Some(r)) = rows.next().await {
            pending_items.push((
                r.get::<Option<String>>(0).ok().flatten().unwrap_or_else(|| "Assignment".to_string()),
                r.get::<Option<String>>(1).ok().flatten().unwrap_or_else(|| "TBD".to_string()),
                r.get::<Option<String>>(2).ok().flatten().unwrap_or_else(|| "Assignment".to_string()),
            ));
        }
    }

    if !force && pending_items.len() < 4 {
        return Ok(0);
    }
    if pending_items.is_empty() {
        return Ok(0);
    }

    let list_html: String = pending_items
        .iter()
        .take(6)
        .map(|(subj, dt, loc)| {
            format!(
                "<div style=\"padding:10px 12px;margin-bottom:8px;background:#f8fafc;border:1px solid #e2e8f0;border-radius:10px;\">\
                 <div style=\"font-size:13.5px;font-weight:700;color:#0f172a;\">{}</div>\
                 <div style=\"font-size:12px;color:#475569;margin-top:2px;\">📅 {} · 📍 {}</div>\
                 </div>",
                html_escape(subj),
                html_escape(dt),
                html_escape(loc)
            )
        })
        .collect();

    let mut scribes = db
        .query(
            "SELECT u.email, COALESCE(p.full_name, 'Volunteer') FROM users u JOIN profiles p ON u.id = p.id WHERE p.role = 'scribe' AND u.email IS NOT NULL",
            (),
        )
        .await
        .map_err(|e| e.to_string())?;

    let mut sent_count = 0usize;
    while let Ok(Some(row)) = scribes.next().await {
        let email = row.get::<Option<String>>(0).ok().flatten().unwrap_or_default();
        if !is_real_email(&email) {
            continue;
        }
        let name = row.get::<Option<String>>(1).ok().flatten().unwrap_or_else(|| "Volunteer".to_string());
        let html = TPL_SCRIBE_DIGEST
            .replace("{{LOGO_URL}}", &logo_url())
            .replace("{{PENDING_COUNT}}", &pending_items.len().to_string())
            .replace("{{SCRIBE_NAME}}", &html_escape(&name))
            .replace("{{REQUEST_LIST_HTML}}", &list_html);
        let text = format!(
            "Hi {},\n\nThere are currently {} open requests from students looking for a volunteer scribe on Anulekh.\nOpen the Anulekh app to view details and apply to help a student.\n\nTeam Anulekh\nsupport.anulekh@gmail.com",
            name,
            pending_items.len()
        );
        if send_html_email(
            &email,
            &format!("{} students need a scribe on Anulekh", pending_items.len()),
            &html,
            &text,
        )
        .await
        .is_ok()
        {
            sent_count += 1;
        }
    }

    if sent_count > 0 {
        *LAST_DIGEST_SENT.lock().unwrap() = Some(Instant::now());
    }
    Ok(sent_count)
}

/// Template 6: 1-day-before-exam final reminder check.
pub async fn send_tomorrow_exam_reminders(db: &DbEngine) -> Result<usize, String> {
    let tomorrow = chrono::Local::now().date_naive() + chrono::Duration::days(1);
    let fmt_iso = tomorrow.format("%Y-%m-%d").to_string();
    let fmt_slash = tomorrow.format("%d/%m/%Y").to_string();
    let fmt_dash = tomorrow.format("%d-%m-%Y").to_string();

    let mut rows = db
        .query(
            "SELECT id, student_id, scribe_id, COALESCE(subject, 'Exam'), COALESCE(exam_date, ''), COALESCE(exam_venue, 'TBD')
             FROM exam_requests WHERE status = 'matched' AND exam_date IS NOT NULL",
            (),
        )
        .await
        .map_err(|e| e.to_string())?;

    let mut sent = 0usize;
    while let Ok(Some(row)) = rows.next().await {
        let req_id: i64 = row.get(0).unwrap_or(0);
        let student_id: String = row.get::<Option<String>>(1).ok().flatten().unwrap_or_default();
        let scribe_id: String = row.get::<Option<String>>(2).ok().flatten().unwrap_or_default();
        let subject: String = row.get::<Option<String>>(3).ok().flatten().unwrap_or_else(|| "Exam".to_string());
        let exam_date: String = row.get::<Option<String>>(4).ok().flatten().unwrap_or_default();
        let exam_venue: String = row.get::<Option<String>>(5).ok().flatten().unwrap_or_else(|| "TBD".to_string());

        if !(exam_date.contains(&fmt_iso) || exam_date.contains(&fmt_slash) || exam_date.contains(&fmt_dash)) {
            continue;
        }

        let (student_email, student_name) = fetch_user_contact(db, &student_id).await;
        if is_real_email(&student_email) && mark_reminder_if_new(req_id, &student_email, &fmt_iso) {
            let html = TPL_EXAM_REMINDER
                .replace("{{LOGO_URL}}", &logo_url())
                .replace("{{REQUEST_ID}}", &req_id.to_string())
                .replace("{{RECIPIENT_NAME}}", &html_escape(&student_name))
                .replace("{{SUBJECT}}", &html_escape(&subject))
                .replace("{{EXAM_DATE}}", &html_escape(&exam_date))
                .replace("{{EXAM_VENUE}}", &html_escape(&exam_venue))
                .replace("{{ROLE_HINT}}", "Please keep your admit card, ID proof, and stationery ready, and reach the exam center on time.");
            let text = format!(
                "Hi {},\n\nFinal reminder: your exam '{}' is tomorrow ({}) at {}.\n\nTeam Anulekh",
                student_name, subject, exam_date, exam_venue
            );
            if send_html_email(&student_email, &format!("Reminder: Your {} exam is tomorrow", subject), &html, &text).await.is_ok() {
                sent += 1;
            }
        }

        if !scribe_id.is_empty() {
            let (scribe_email, scribe_name) = fetch_user_contact(db, &scribe_id).await;
            if is_real_email(&scribe_email) && mark_reminder_if_new(req_id, &scribe_email, &fmt_iso) {
                let html = TPL_EXAM_REMINDER
                    .replace("{{LOGO_URL}}", &logo_url())
                    .replace("{{REQUEST_ID}}", &req_id.to_string())
                    .replace("{{RECIPIENT_NAME}}", &html_escape(&scribe_name))
                    .replace("{{SUBJECT}}", &html_escape(&subject))
                    .replace("{{EXAM_DATE}}", &html_escape(&exam_date))
                    .replace("{{EXAM_VENUE}}", &html_escape(&exam_venue))
                    .replace("{{ROLE_HINT}}", "Please carry a valid Government ID proof and coordinate arrival time with your student in the Anulekh app.");
                let text = format!(
                    "Hi {},\n\nFinal reminder: you are scheduled as a scribe for '{}' tomorrow ({}) at {}.\n\nTeam Anulekh",
                    scribe_name, subject, exam_date, exam_venue
                );
                if send_html_email(&scribe_email, &format!("Reminder: Scribe duty tomorrow for {}", subject), &html, &text).await.is_ok() {
                    sent += 1;
                }
            }
        }
    }
    Ok(sent)
}

/// Starts a background task that checks every 6 hours for tomorrow's matched exams.
pub fn start_reminder_scheduler(db: DbEngine) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(6 * 3600));
        loop {
            interval.tick().await;
            if let Ok(count) = send_tomorrow_exam_reminders(&db).await {
                if count > 0 {
                    tracing::info!("📧 Sent {} 1-day-before exam reminder email(s)", count);
                }
            }
        }
    });
}

/// Sends sample preview emails to `to_email` for review & approval.
/// Supports `only`: `Some("welcome")`, `Some("code_welcome")`, or `None` (all 6).
pub async fn send_preview_samples(to_email: &str, only: Option<&str>) -> Result<usize, String> {
    if !is_real_email(to_email) {
        return Err("Invalid preview email address".to_string());
    }
    let logo = logo_url();

    if only == Some("welcome") {
        send_welcome_email(to_email, "Veer Patel", "scribe").await?;
        return Ok(1);
    }

    // 1. Verification OTP
    send_verification_otp(to_email, "482915").await?;

    // 2. Welcome
    send_welcome_email(to_email, "Aditya", "scribe").await?;

    if only == Some("code_welcome") {
        return Ok(2);
    }

    // 3. Scribe Digest (4+ open requests)
    let sample_list = "<div style=\"padding:10px 12px;margin-bottom:8px;background:#f8fafc;border:1px solid #e2e8f0;border-radius:10px;\"><div style=\"font-size:13.5px;font-weight:700;color:#0f172a;\">Business Economics (B.Com Sem 3)</div><div style=\"font-size:12px;color:#475569;margin-top:2px;\">📅 2026-12-14 · 📍 Ahmedabad University Center</div></div><div style=\"padding:10px 12px;margin-bottom:8px;background:#f8fafc;border:1px solid #e2e8f0;border-radius:10px;\"><div style=\"font-size:13.5px;font-weight:700;color:#0f172a;\">Constitutional Law</div><div style=\"font-size:12px;color:#475569;margin-top:2px;\">📅 2026-12-15 · 📍 Gujarat University</div></div>";
    let digest_html = TPL_SCRIBE_DIGEST
        .replace("{{LOGO_URL}}", &logo)
        .replace("{{PENDING_COUNT}}", "5")
        .replace("{{SCRIBE_NAME}}", "Aditya")
        .replace("{{REQUEST_LIST_HTML}}", sample_list);
    send_html_email(
        to_email,
        "[Preview 3/6] Anulekh: 5 Students Need a Scribe Around You",
        &digest_html,
        "Preview of Scribe Request Digest email.",
    )
    .await?;

    // 4. Application Submitted
    let app_html = TPL_APP_SUBMITTED
        .replace("{{LOGO_URL}}", &logo)
        .replace("{{REQUEST_ID}}", "104")
        .replace("{{SCRIBE_NAME}}", "Aditya")
        .replace("{{SUBJECT}}", "Business Economics")
        .replace("{{EXAM_DATE}}", "2026-12-14 (10:00 AM)")
        .replace("{{EXAM_VENUE}}", "Ahmedabad University Center");
    send_html_email(
        to_email,
        "[Preview 4/6] Anulekh - Application Received (#104)",
        &app_html,
        "Preview of Application Submitted email.",
    )
    .await?;

    // 5. Request Confirmed
    let conf_html = TPL_REQ_CONFIRMED
        .replace("{{LOGO_URL}}", &logo)
        .replace("{{REQUEST_ID}}", "104")
        .replace("{{RECIPIENT_NAME}}", "Aditya")
        .replace("{{SUBJECT}}", "Business Economics")
        .replace("{{EXAM_DATE}}", "2026-12-14 (10:00 AM)")
        .replace("{{EXAM_VENUE}}", "Ahmedabad University Center")
        .replace("{{COUNTERPART_LABEL}}", "Student")
        .replace("{{COUNTERPART_NAME}}", "Rohan Sharma");
    send_html_email(
        to_email,
        "[Preview 5/6] Anulekh - Match Confirmed (#104)",
        &conf_html,
        "Preview of Request Confirmed email.",
    )
    .await?;

    // 6. 1-Day Before Exam Reminder
    let rem_html = TPL_EXAM_REMINDER
        .replace("{{LOGO_URL}}", &logo)
        .replace("{{REQUEST_ID}}", "104")
        .replace("{{RECIPIENT_NAME}}", "Aditya")
        .replace("{{SUBJECT}}", "Business Economics")
        .replace("{{EXAM_DATE}}", "2026-12-14 (10:00 AM)")
        .replace("{{EXAM_VENUE}}", "Ahmedabad University Center")
        .replace("{{ROLE_HINT}}", "Please carry a valid Government ID proof and coordinate arrival time with your student in the Anulekh app.");
    send_html_email(
        to_email,
        "[Preview 6/6] Anulekh Reminder: Scribe Duty Tomorrow (Business Economics)",
        &rem_html,
        "Preview of 1-Day Before Exam Reminder email.",
    )
    .await?;

    Ok(6)
}

fn mark_reminder_if_new(req_id: i64, email: &str, date_str: &str) -> bool {
    let mut set = SENT_REMINDERS.lock().unwrap();
    set.insert((req_id, email.to_lowercase(), date_str.to_string()))
}

async fn fetch_user_contact(db: &DbEngine, user_id: &str) -> (String, String) {
    if let Ok(mut rows) = db
        .query(
            "SELECT u.email, COALESCE(p.full_name, 'Anulekh User') FROM users u LEFT JOIN profiles p ON u.id = p.id WHERE u.id = ?1 LIMIT 1",
            [user_id.to_string()],
        )
        .await
    {
        if let Ok(Some(row)) = rows.next().await {
            let email = row.get::<Option<String>>(0).ok().flatten().unwrap_or_default();
            let name = row.get::<Option<String>>(1).ok().flatten().unwrap_or_else(|| "Anulekh User".to_string());
            return (email, name);
        }
    }
    (String::new(), "Anulekh User".to_string())
}

async fn fetch_request_summary(db: &DbEngine, request_id: i64, req_type: &str) -> (String, String, String) {
    let sql = if req_type == "assignment" {
        "SELECT COALESCE(subject, assignment_title, 'Assignment'), COALESCE(deadline, 'TBD'), COALESCE(description, 'Online / Written') FROM assignment_requests WHERE id = ?1 LIMIT 1"
    } else {
        "SELECT COALESCE(subject, 'Exam'), COALESCE(exam_date, 'TBD'), COALESCE(exam_venue, 'TBD') FROM exam_requests WHERE id = ?1 LIMIT 1"
    };
    if let Ok(mut rows) = db.query(sql, [request_id]).await {
        if let Ok(Some(row)) = rows.next().await {
            return (
                row.get::<Option<String>>(0).ok().flatten().unwrap_or_else(|| "Request".to_string()),
                row.get::<Option<String>>(1).ok().flatten().unwrap_or_else(|| "TBD".to_string()),
                row.get::<Option<String>>(2).ok().flatten().unwrap_or_else(|| "TBD".to_string()),
            );
        }
    }
    ("Request".to_string(), "TBD".to_string(), "TBD".to_string())
}
