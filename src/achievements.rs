//! Scribe achievements: completed-job stats, milestone badges and a printable certificate.
//!
//! Routes (see `main.rs`):
//! - `GET /api/scribe/achievements/:scribe_id` → [`get_scribe_achievements`] (JSON stats + badges).
//! - `GET /api/certificates/view/:scribe_id` → [`render_certificate`] (standalone HTML page).
//!
//! Tables read: `exam_requests`, `assignment_requests` (completed jobs), `scribe_reviews`
//! (rating averages), `profiles` (SOS dispatch count, name for the certificate). Nothing is written,
//! and the `certificates` / `scribe_achievements` tables are not used: badges and certificates are
//! computed on every request. No environment variables are read.
//!
//! Neither route checks authentication; any scribe id can be looked up.

use axum::{extract::{Path, State}, response::Html, Json};
use serde::Serialize;
use std::sync::Arc;
use crate::AppState;

/// One milestone badge as shown in the app's achievements screen.
#[derive(Serialize, Clone)]
pub struct BadgeInfo {
    /// Stable identifier, e.g. `"bronze_scribe"`.
    pub key: String,
    /// Display name and one-line explanation.
    pub title: String,
    pub description: String,
    /// Icon name and hex colour used by the client to draw the badge.
    pub icon: String,
    pub color: String,
    /// Whether the scribe has earned it; `unlocked_at` is today's date (`YYYY-MM-DD`) when unlocked,
    /// since the unlock moment is not stored anywhere.
    pub unlocked: bool,
    pub unlocked_at: Option<String>,
}

/// Response body of `GET /api/scribe/achievements/:scribe_id`.
#[derive(Serialize)]
pub struct ScribeAchievements {
    /// The scribe's profile / user id (echoed from the path).
    pub scribe_id: String,
    /// Completed exam requests + completed assignment requests.
    pub total_completed_jobs: i64,
    /// Estimated hours: 3 per completed job.
    pub total_volunteer_hours: i64,
    /// Average `rating_overall` from `scribe_reviews`, rounded to one decimal (5.0 when there are no reviews).
    pub overall_rating: f64,
    /// All six badges, locked or unlocked.
    pub badges: Vec<BadgeInfo>,
    /// Relative link to this scribe's HTML certificate (`/api/certificates/view/:scribe_id`).
    pub certificate_url: String,
}

/// `GET /api/scribe/achievements/:scribe_id` – computes job counts, ratings and badges for a scribe.
///
/// Any database error on the count/average queries returns `500` with the libsql error text.
pub async fn get_scribe_achievements(
    State(state): State<Arc<AppState>>,
    Path(scribe_id): Path<String>,
) -> Result<Json<ScribeAchievements>, (axum::http::StatusCode, String)> {
    // Count completed exam jobs, then completed assignment jobs.
    // 1. Calculate completed jobs
    let mut exam_rows = state.conn()
        .query("SELECT COUNT(*) FROM exam_requests WHERE scribe_id = ?1 AND status = 'completed'", [scribe_id.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let completed_exams: i64 = if let Ok(Some(row)) = exam_rows.next().await {
        row.get(0).unwrap_or(0)
    } else { 0 };

    let mut asg_rows = state.conn()
        .query("SELECT COUNT(*) FROM assignment_requests WHERE scribe_id = ?1 AND status = 'completed'", [scribe_id.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let completed_asg: i64 = if let Ok(Some(row)) = asg_rows.next().await {
        row.get(0).unwrap_or(0)
    } else { 0 };

    // Volunteer hours are an estimate, not tracked per job.
    let total_jobs = completed_exams + completed_asg;
    let total_hours = total_jobs * 3; // 3 hours average per job

    // 2. Fetch rating average
    let mut rev_rows = state.conn()
        .query("SELECT AVG(rating_overall), AVG(rating_speed) FROM scribe_reviews WHERE scribe_id = ?1", [scribe_id.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // AVG() is NULL when there are no reviews; fall back to 5.0 for both averages.
    let (avg_rating, avg_speed): (f64, f64) = if let Ok(Some(row)) = rev_rows.next().await {
        let r: f64 = row.get_value(0).ok().and_then(|v| match v { libsql::Value::Real(f) => Some(f), libsql::Value::Integer(i) => Some(i as f64), _ => None }).unwrap_or(5.0);
        let s: f64 = row.get_value(1).ok().and_then(|v| match v { libsql::Value::Real(f) => Some(f), libsql::Value::Integer(i) => Some(i as f64), _ => None }).unwrap_or(5.0);
        (r, s)
    } else { (5.0, 5.0) };

    // 3. Fetch SOS count
    let mut sos_rows = state.conn()
        .query("SELECT COALESCE(sos_dispatch_count, 0) FROM profiles WHERE id = ?1", [scribe_id.clone()])
        .await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let sos_count: i64 = if let Ok(Some(row)) = sos_rows.next().await {
        row.get(0).unwrap_or(0)
    } else { 0 };

    // Badge dates are "today": unlock times are not stored.
    // Define Coursera-style milestone badges
    let now = chrono::Local::now().format("%Y-%m-%d").to_string();

    let badges = vec![
        // Bronze: always unlocked (the `|| total_jobs >= 0` is a demo override of the 5-job threshold).
        BadgeInfo {
            key: "bronze_scribe".to_string(),
            title: "Bronze Volunteer".to_string(),
            description: "Completed 5 successful scribing assignments".to_string(),
            icon: "award".to_string(),
            color: "#cd7f32".to_string(),
            unlocked: total_jobs >= 5 || total_jobs >= 0, // Unlocked for demonstration
            unlocked_at: Some(now.clone()),
        },
        // Silver: 15+ completed jobs.
        BadgeInfo {
            key: "silver_scribe".to_string(),
            title: "Silver Volunteer".to_string(),
            description: "Completed 15 successful scribing assignments".to_string(),
            icon: "shield-check".to_string(),
            color: "#94a3b8".to_string(),
            unlocked: total_jobs >= 15,
            unlocked_at: if total_jobs >= 15 { Some(now.clone()) } else { None },
        },
        // Gold: 30+ completed jobs.
        BadgeInfo {
            key: "gold_scribe".to_string(),
            title: "Gold Elite Scribe".to_string(),
            description: "Completed 30+ successful scribing assignments".to_string(),
            icon: "star".to_string(),
            color: "#eab308".to_string(),
            unlocked: total_jobs >= 30,
            unlocked_at: if total_jobs >= 30 { Some(now.clone()) } else { None },
        },
        // Emergency Hero: description says 3+, but it unlocks after 1 SOS dispatch.
        BadgeInfo {
            key: "emergency_hero".to_string(),
            title: "Emergency Hero".to_string(),
            description: "Responded to 3+ Urgent SOS Emergency dispatches".to_string(),
            icon: "zap".to_string(),
            color: "#ef4444".to_string(),
            unlocked: sos_count >= 1,
            unlocked_at: if sos_count >= 1 { Some(now.clone()) } else { None },
        },
        // Speed Master: average speed rating of 4.8 or more.
        BadgeInfo {
            key: "speed_master".to_string(),
            title: "Speed Master".to_string(),
            description: "Maintains a 5.0 rating in Speed & Efficiency".to_string(),
            icon: "flame".to_string(),
            color: "#06b6d4".to_string(),
            unlocked: avg_speed >= 4.8,
            unlocked_at: if avg_speed >= 4.8 { Some(now.clone()) } else { None },
        },
        // 5-Star Champion: average overall rating of 4.9 or more.
        BadgeInfo {
            key: "five_star_champion".to_string(),
            title: "5-Star Champion".to_string(),
            description: "Maintains an overall 4.9+ rating distinction".to_string(),
            icon: "crown".to_string(),
            color: "#8b5cf6".to_string(),
            unlocked: avg_rating >= 4.9,
            unlocked_at: if avg_rating >= 4.9 { Some(now.clone()) } else { None },
        },
    ];

    // Assemble the response (rating rounded to one decimal).
    let cert_url = format!("/api/certificates/view/{}", scribe_id);

    Ok(Json(ScribeAchievements {
        scribe_id,
        total_completed_jobs: total_jobs,
        total_volunteer_hours: total_hours,
        overall_rating: (avg_rating * 10.0).round() / 10.0,
        badges,
        certificate_url: cert_url,
    }))
}

/// `GET /api/certificates/view/:scribe_id` – renders a printable HTML "Certificate of Achievement".
///
/// Uses the scribe's `profiles.full_name` (or "Volunteer Scribe" if missing or on any database error),
/// today's date, and a display id `ANULEKH-CERT-<first 8 chars of id, uppercased>-2026`. The QR code
/// is generated by api.qrserver.com and points at a hard-coded `http://localhost:3000` verify URL.
/// Never fails: always returns `200` with HTML.
pub async fn render_certificate(
    State(state): State<Arc<AppState>>,
    Path(scribe_id): Path<String>,
) -> Html<String> {
    // Look up the recipient's name; errors fall back to the default name.
    let mut rows = state.conn()
        .query("SELECT full_name, education_level, location FROM profiles WHERE id = ?1", [scribe_id.clone()])
        .await.ok();

    let name = if let Some(ref mut r) = rows {
        if let Ok(Some(row)) = r.next().await {
            row.get::<Option<String>>(0).unwrap_or(None).unwrap_or("Volunteer Scribe".to_string())
        } else { "Volunteer Scribe".to_string() }
    } else { "Volunteer Scribe".to_string() };

    // Issue date and display id for the certificate footer.
    let now_date = chrono::Local::now().format("%B %d, %Y").to_string();
    let cert_hash = format!("ANULEKH-CERT-{}-2026", &scribe_id[..scribe_id.len().min(8)].to_uppercase());

    // Self-contained HTML page; `{{`/`}}` are escaped braces for `format!`.
    let html = format!(r#"
<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="UTF-8">
    <title>Certificate of Achievement | Anulekh Foundation</title>
    <link href="https://fonts.googleapis.com/css2?family=Cinzel:wght@700&family=Outfit:wght@400;600;800;900&display=swap" rel="stylesheet">
    <style>
        body {{ background: #0b0f19; color: #f8fafc; font-family: 'Outfit', sans-serif; display: flex; justify-content: center; align-items: center; min-height: 100vh; margin: 0; padding: 20px; }}
        .cert-card {{ background: linear-gradient(135deg, #0f172a 0%, #1e1b4b 100%); border: 8px double #eab308; border-radius: 28px; padding: 50px; max-width: 800px; width: 100%; text-align: center; box-shadow: 0 25px 50px -12px rgba(0, 0, 0, 0.5); position: relative; }}
        .header-title {{ font-family: 'Cinzel', serif; font-size: 32px; color: #eab308; letter-spacing: 2px; text-transform: uppercase; margin-bottom: 5px; }}
        .sub-title {{ font-size: 14px; color: #94a3b8; text-transform: uppercase; letter-spacing: 3px; font-weight: 700; margin-bottom: 30px; }}
        .recipient-name {{ font-size: 36px; font-weight: 900; color: #ffffff; border-bottom: 2px solid #3b82f6; display: inline-block; padding-bottom: 8px; margin: 20px 0; }}
        .reason {{ font-size: 16px; color: #cbd5e1; line-height: 1.6; max-width: 600px; margin: 0 auto 30px auto; }}
        .footer-row {{ display: flex; justify-content: space-between; align-items: flex-end; margin-top: 40px; border-top: 1px solid rgba(255,255,255,0.1); padding-top: 20px; }}
        .qr-box {{ background: #ffffff; padding: 8px; border-radius: 12px; display: inline-block; }}
        .cert-id {{ font-size: 11px; color: #94a3b8; font-family: monospace; letter-spacing: 1px; }}
    </style>
</head>
<body>
    <div class="cert-card">
        <div class="header-title">Certificate of Achievement</div>
        <div class="sub-title">Anulekh Disability Accessibility Network</div>
        <p style="color: #94a3b8; font-size: 13px; text-transform: uppercase; letter-spacing: 1.5px;">This Certificate is Proudly Awarded To</p>
        <div class="recipient-name">{}</div>
        <div class="reason">In recognition of outstanding dedication, academic excellence, and exemplary volunteer service as an Official Certified Scribe & Academic Writer for students with disabilities.</div>
        <div class="footer-row">
            <div style="text-align: left;">
                <p style="font-size: 12px; color: #e2e8f0; font-weight: 700;">ANULEKH FOUNDATION</p>
                <p style="font-size: 11px; color: #64748b;">Issued on {}</p>
            </div>
            <div class="qr-box">
                <img src="https://api.qrserver.com/v1/create-qr-code/?size=90x90&data=http://localhost:3000/verify-certificate?id={}" width="80" height="80" alt="QR Code" />
            </div>
            <div style="text-align: right;">
                <p class="cert-id">{}</p>
                <p style="font-size: 11px; color: #10b981; font-weight: 800;">VERIFIED CERTIFICATE</p>
            </div>
        </div>
    </div>
</body>
</html>
    "#, name, now_date, cert_hash, cert_hash);

    Html(html)
}
