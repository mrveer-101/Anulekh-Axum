use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use crate::AppState;

#[derive(Deserialize)]
pub struct RecommendRequest {
    pub location: Option<String>,
    pub language: Option<String>,
    pub academic_level: Option<String>,
    #[allow(dead_code)]
    pub subject: Option<String>,
    #[allow(dead_code)]
    pub request_type: Option<String>, // "exam" | "assignment"
}

#[derive(Serialize)]
pub struct ScribeRecommendation {
    pub id: String,
    pub full_name: String,
    pub education_level: String,
    pub languages: String,
    pub location: String,
    pub occupation: String,
    pub verification_status: String,
    pub match_score: f64,
    pub rating_avg: f64,
    pub reviews_count: i64,
    pub rating_breakdown: RatingBreakdown,
}

#[derive(Serialize)]
pub struct RatingBreakdown {
    pub punctuality: f64,
    pub communication: f64,
    pub speed: f64,
    pub behavior: f64,
    pub overall: f64,
}

fn get_text(row: &libsql::Row, col_name: &str) -> String {
    for i in 0..row.column_count() {
        if row.column_name(i).unwrap_or("") == col_name {
            if let Ok(val) = row.get_value(i) {
                return match val {
                    libsql::Value::Text(s) => s,
                    _ => "".to_string(),
                };
            }
        }
    }
    "".to_string()
}

pub async fn recommend_scribes(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<RecommendRequest>,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    // 1. Fetch all approved/verified scribes from DB
    let sql = "SELECT * FROM profiles WHERE role = 'scribe'";
    let mut rows = state.db.query(sql, ()).await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // 2. Fetch scribe reviews for distinction averages
    let review_sql = "SELECT scribe_id, rating_punctuality, rating_communication, rating_speed, rating_behavior, rating_overall FROM scribe_reviews";
    let mut review_rows = state.db.query(review_sql, ()).await.ok();

    let mut review_map: std::collections::HashMap<String, (f64, f64, f64, f64, f64, i64)> = std::collections::HashMap::new();

    if let Some(ref mut r_rows) = review_rows {
        while let Ok(Some(row)) = r_rows.next().await {
            let scribe_id: String = row.get_value(0).ok().and_then(|v| match v {
                libsql::Value::Text(s) => Some(s),
                _ => None,
            }).unwrap_or_default();

            if scribe_id.is_empty() { continue; }

            let p: f64 = row.get_value(1).ok().and_then(|v| match v { libsql::Value::Real(f) => Some(f), libsql::Value::Integer(i) => Some(i as f64), _ => None }).unwrap_or(5.0);
            let c: f64 = row.get_value(2).ok().and_then(|v| match v { libsql::Value::Real(f) => Some(f), libsql::Value::Integer(i) => Some(i as f64), _ => None }).unwrap_or(5.0);
            let s: f64 = row.get_value(3).ok().and_then(|v| match v { libsql::Value::Real(f) => Some(f), libsql::Value::Integer(i) => Some(i as f64), _ => None }).unwrap_or(5.0);
            let b: f64 = row.get_value(4).ok().and_then(|v| match v { libsql::Value::Real(f) => Some(f), libsql::Value::Integer(i) => Some(i as f64), _ => None }).unwrap_or(5.0);
            let o: f64 = row.get_value(5).ok().and_then(|v| match v { libsql::Value::Real(f) => Some(f), libsql::Value::Integer(i) => Some(i as f64), _ => None }).unwrap_or(5.0);

            let entry = review_map.entry(scribe_id).or_insert((0.0, 0.0, 0.0, 0.0, 0.0, 0));
            entry.0 += p; entry.1 += c; entry.2 += s; entry.3 += b; entry.4 += o; entry.5 += 1;
        }
    }

    let mut recommendations: Vec<ScribeRecommendation> = vec![];

    let target_loc = payload.location.unwrap_or_default().to_lowercase();
    let target_lang = payload.language.unwrap_or_default().to_lowercase();
    let target_level = payload.academic_level.unwrap_or_default().to_lowercase();

    while let Ok(Some(row)) = rows.next().await {
        let id: String = get_text(&row, "id");
        let full_name: String = get_text(&row, "full_name");
        let education_level: String = get_text(&row, "education_level");
        let languages: String = get_text(&row, "languages");
        let location: String = get_text(&row, "location");
        let occupation: String = get_text(&row, "occupation");
        let status: String = get_text(&row, "verification_status");

        // Compute location score (35% weight)
        let loc_lower = location.to_lowercase();
        let mut loc_score = 30.0; // base score
        if !target_loc.is_empty() && !loc_lower.is_empty() {
            if loc_lower == target_loc {
                loc_score = 100.0;
            } else if loc_lower.contains(&target_loc) || target_loc.contains(&loc_lower) {
                loc_score = 85.0;
            } else {
                // Partial word match
                let target_words: Vec<&str> = target_loc.split_whitespace().collect();
                for w in target_words {
                    if loc_lower.contains(w) && w.len() > 2 {
                        loc_score = 65.0;
                        break;
                    }
                }
            }
        }

        // Compute language score (25% weight)
        let lang_lower = languages.to_lowercase();
        let mut lang_score = 50.0;
        if !target_lang.is_empty() {
            if lang_lower.contains(&target_lang) {
                lang_score = 100.0;
            }
        }

        // Compute academic score (20% weight)
        let edu_lower = education_level.to_lowercase();
        let mut edu_score = 70.0;
        if !target_level.is_empty() && edu_lower.contains(&target_level) {
            edu_score = 100.0;
        }

        // Compute rating breakdown (20% weight)
        let (rev_count, avg_p, avg_c, avg_s, avg_b, avg_o) = if let Some(&(sp, sc, ss, sb, so, cnt)) = review_map.get(&id) {
            let c_f = cnt as f64;
            (cnt, sp / c_f, sc / c_f, ss / c_f, sb / c_f, so / c_f)
        } else {
            (0, 5.0, 5.0, 5.0, 5.0, 5.0)
        };

        let rating_score = (avg_o / 5.0) * 100.0;

        // Composite match calculation
        let mut composite = (0.35 * loc_score) + (0.25 * lang_score) + (0.20 * edu_score) + (0.20 * rating_score);

        // Verification bonus (+10 points)
        if status == "approved" {
            composite += 10.0;
        }

        let final_match = (composite.min(100.0) * 10.0).round() / 10.0;

        recommendations.push(ScribeRecommendation {
            id,
            full_name: if full_name.is_empty() { "Volunteer Scribe".to_string() } else { full_name },
            education_level: if education_level.is_empty() { "Undergraduate".to_string() } else { education_level },
            languages: if languages.is_empty() { "English".to_string() } else { languages },
            location: if location.is_empty() { "Not Specified".to_string() } else { location },
            occupation: if occupation.is_empty() { "Student Scribe".to_string() } else { occupation },
            verification_status: status,
            match_score: final_match,
            rating_avg: (avg_o * 10.0).round() / 10.0,
            reviews_count: rev_count,
            rating_breakdown: RatingBreakdown {
                punctuality: (avg_p * 10.0).round() / 10.0,
                communication: (avg_c * 10.0).round() / 10.0,
                speed: (avg_s * 10.0).round() / 10.0,
                behavior: (avg_b * 10.0).round() / 10.0,
                overall: (avg_o * 10.0).round() / 10.0,
            },
        });
    }

    // Sort candidates descending by match_score
    recommendations.sort_by(|a, b| b.match_score.partial_cmp(&a.match_score).unwrap_or(std::cmp::Ordering::Equal));

    Ok(Json(serde_json::json!({
        "data": recommendations,
        "count": recommendations.len()
    })))
}
