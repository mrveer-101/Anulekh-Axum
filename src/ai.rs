//! AI hall-ticket parsing with Google Gemini: `POST /api/ai/parse-hall-ticket`.
//!
//! The student app uploads a photo or PDF of an exam hall ticket / admit card (base64), and
//! [`parse_hall_ticket`] asks Gemini ([`GEMINI_MODEL`]) to extract the exam fields as JSON
//! ([`ParsedHallTicket`]) so the request form can be pre-filled. English, Hindi and Gujarati
//! documents are handled by the prompt ([`EXTRACTION_PROMPT`]).
//!
//! Environment variables:
//! - `GEMINI_API_KEY` – required; a missing or blank key returns `500`.
//!
//! No database tables are touched and the uploaded file is not stored.

use axum::{response::{IntoResponse, Response}, Json};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Wraps an error message as a JSON body `{ "error": "..." }` with the given status,
/// matching the shape the mobile client expects from every API response.
pub struct ApiError(axum::http::StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

/// Gemini model used for extraction (called through the `v1beta` `generateContent` API).
const DEFAULT_GEMINI_MODEL: &str = "gemini-3.5-flash-lite";

/// Request body of `POST /api/ai/parse-hall-ticket`.
#[derive(Deserialize)]
pub struct ParseHallTicketRequest {
    /// Base64-encoded file contents (no data: URI prefix).
    pub file_base64: String,
    /// e.g. "application/pdf", "image/jpeg", "image/png"
    pub mime_type: String,
}

/// Fields extracted from the hall ticket; each is `null` when Gemini could not read it.
/// Returned to the client as-is (also the JSON shape Gemini is asked to produce).
#[derive(Serialize, Deserialize)]
pub struct ParsedHallTicket {
    /// Exam subject / paper name (the first paper if several are listed).
    pub subject: Option<String>,
    /// Exam sitting date as `DD/MM/YYYY` and start time as `HH:MM AM/PM`.
    pub exam_date: Option<String>,
    pub exam_time: Option<String>,
    /// Exam centre name and address in one string.
    pub exam_venue: Option<String>,
    /// `"School"`, `"College"` or `"Competitive"`, plus the matching sub-category (or the exact exam name
    /// printed on the ticket for other competitive / government exams).
    pub exam_type: Option<String>,
    pub exam_sub_topic: Option<String>,
    /// Candidate's full name as printed.
    pub student_name: Option<String>,
}

/// Instructions sent to Gemini alongside the file: which fields to extract, their formats, how to
/// classify `exam_type` / `exam_sub_topic`, and to reply with a bare JSON object only.
const EXTRACTION_PROMPT: &str = r#"You are analyzing a student's exam hall ticket / admit card (image or PDF). It may be printed in English, Hindi, or Gujarati (or a mix), and the fields are often laid out in tables. Read all languages present and translate/transliterate extracted values into English.

Extract the following fields and return ONLY a JSON object with exactly these keys:
{
  "subject": string or null,      // exam subject / paper name, e.g. "General Studies" or "Mathematics-II". If multiple papers are listed, use the first one.
  "exam_date": string or null,    // the exam sitting date (not the ticket issue date) in DD/MM/YYYY format
  "exam_time": string or null,    // start time of the exam in "HH:MM AM/PM" format, if present
  "exam_venue": string or null,   // exam center name and full address, combined into one string
  "exam_type": string or null,    // one of: "School", "College", "Competitive" — infer from context. Government/public service commission exams (e.g. GPSC, UPSC, SSC, banking, recruitment boards) are "Competitive". University/college semester or degree exams are "College". Class 10/12 board or school exams are "School".
  "exam_sub_topic": string or null, // the specific sub-category of the exam_type above. For "School": one of "Class 10 Board Exam", "Class 12 Board Exam", "Half Yearly Exam", "Final Term Exam", "Unit Test / Monthly Assessment". For "College": one of "Semester End Exam", "Mid-Term Assessment", "Practical Lab Exam", "Backlog / KT Exam", "Viva Voce". For "Competitive": one of "UPSC Civil Services", "JEE Main & Advanced", "NEET UG Exam", "IBPS PO / Clerk", "SSC CGL", "CAT Admission Exam" — or if it's a different competitive/government exam (e.g. GPSC, a state PSC, a recruitment board), use the exact exam/advertisement name printed on the document instead of forcing it into one of those.
  "student_name": string or null  // candidate's/student's full name as printed on the document (labeled "Name" / "नाम" / "નામ")
}
If a field is not present or you cannot read it confidently, use null for that field. Do not include any explanation, markdown, or text outside the JSON object."#;

/// `POST /api/ai/parse-hall-ticket` – extracts exam details from an uploaded hall ticket.
///
/// Errors (all as `{ "error": "..." }`): `500` if `GEMINI_API_KEY` is missing or blank; `502 Bad Gateway`
/// if Gemini cannot be reached, rejects the request, keeps returning 503 after 3 attempts, or replies
/// with text that is not valid [`ParsedHallTicket`] JSON.
pub async fn parse_hall_ticket(
    Json(payload): Json<ParseHallTicketRequest>,
) -> Result<Json<ParsedHallTicket>, ApiError> {
    // The API key must be configured on the server.
    let api_key = std::env::var("GEMINI_API_KEY")
        .map_err(|_| ApiError(axum::http::StatusCode::INTERNAL_SERVER_ERROR, "GEMINI_API_KEY configuration env variable is missing".to_string()))?;

    if api_key.trim().is_empty() {
        return Err(ApiError(axum::http::StatusCode::INTERNAL_SERVER_ERROR, "GEMINI_API_KEY is not configured on the server".to_string()));
    }

    // Build the Gemini request: prompt + inline file, JSON-only output, low temperature for stable extraction.
    let model = std::env::var("GEMINI_MODEL").unwrap_or_else(|_| DEFAULT_GEMINI_MODEL.to_string());
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
        model
    );

    let body = serde_json::json!({
        "contents": [{
            "parts": [
                { "text": EXTRACTION_PROMPT },
                { "inline_data": { "mime_type": payload.mime_type, "data": payload.file_base64 } }
            ]
        }],
        "generationConfig": {
            "response_mime_type": "application/json",
            "temperature": 0.1
        }
    });

    let client = reqwest::Client::new();

    // Gemini occasionally returns a transient 503 "high demand" error — retry a couple times
    // with a short backoff before giving up, so the student doesn't have to re-upload manually.
    let max_attempts = 3;
    let mut response_json: Option<Value> = None;
    let mut last_error = String::new();

    for attempt in 1..=max_attempts {
        let res = client
            .post(&url)
            .header("x-goog-api-key", &api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| ApiError(axum::http::StatusCode::BAD_GATEWAY, format!("Gemini HTTP dispatch failure: {}", e)))?;

        if res.status().is_success() {
            response_json = Some(
                res.json()
                    .await
                    .map_err(|e| ApiError(axum::http::StatusCode::BAD_GATEWAY, format!("Failed to parse Gemini response: {}", e)))?,
            );
            break;
        }

        // Non-success reply: retry only on 503 (with 800 ms, then 1600 ms backoff); anything else fails now.
        let status = res.status();
        let error_body = res.text().await.unwrap_or_default();
        last_error = format!("Gemini API rejected request: {}", error_body);

        if status == axum::http::StatusCode::SERVICE_UNAVAILABLE && attempt < max_attempts {
            tokio::time::sleep(std::time::Duration::from_millis(800 * attempt as u64)).await;
            continue;
        }
        return Err(ApiError(axum::http::StatusCode::BAD_GATEWAY, last_error));
    }

    // Gemini returns the JSON object as text in the first candidate's first part; parse it into our struct.
    let response_json = response_json.ok_or(ApiError(axum::http::StatusCode::BAD_GATEWAY, last_error))?;

    let text = response_json["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()
        .ok_or(ApiError(axum::http::StatusCode::BAD_GATEWAY, "Gemini response did not contain extracted text".to_string()))?;

    let parsed: ParsedHallTicket = serde_json::from_str(text)
        .map_err(|e| ApiError(axum::http::StatusCode::BAD_GATEWAY, format!("Failed to parse extracted JSON: {} (raw: {})", e, text)))?;

    Ok(Json(parsed))
}
