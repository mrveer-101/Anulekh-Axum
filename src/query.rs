//! Generic, Supabase-style table query endpoint: `POST /api/query`.
//!
//! The mobile app talks to most tables through this one endpoint instead of
//! dedicated routes, sending a JSON description of the query (similar to the
//! Supabase JS client: `from(table).select().eq(col, val).order(...).limit(n)`).
//!
//! Request body ([`QueryPayload`], camelCase keys):
//! ```json
//! {
//!   "table": "exam_requests",
//!   "action": "select",            // "select" | "insert" | "update" | "delete"
//!   "filters": [ { "column": "student_id", "value": "ab12cd34" },
//!                { "column": "status", "value": "completed", "operator": "neq" } ],
//!   "data": { "status": "matched" },  // insert/update only
//!   "sortField": "created_at", "sortAscending": false,
//!   "limit": 20, "single": false
//! }
//! ```
//!
//! How it maps to SQL:
//! - `table` must be one of [`ALLOWED_TABLES`], otherwise `400 Invalid table access`.
//! - Each filter becomes `<column> = ?N`, or `<column> != ?N` when
//!   `operator == "neq"`. Any other or missing operator means equality.
//!   All filters are joined with `AND`; there is no OR, LIKE, IN, `<`/`>` or IS NULL.
//! - Filter values and `data` values are bound as text parameters (see
//!   [`value_to_string`]); SQLite type affinity converts them back for numeric columns.
//! - `select`: `SELECT * FROM t [WHERE ...] [ORDER BY sortField ASC|DESC] [LIMIT n]`.
//!   Response `{ "data": [rows...] }`, or `{ "data": row | null }` when `single` is true
//!   (first row only; the SQL itself is not limited).
//! - `insert`: `INSERT INTO t (keys of data) VALUES (...)`; echoes `{ "data": data, "error": null }`
//!   (the generated row id is not returned).
//! - `update`: `UPDATE t SET k1 = ?1, ... [WHERE ...]`; returns `{ "data": null, "error": null }`.
//! - `delete`: `DELETE FROM t [WHERE ...]`; returns `{ "data": null, "error": null }`.
//! - Database errors are returned as `500` with the libsql error text.
//!
//! Security notes: this endpoint has no authentication or row-level checks.
//! Only `sortField` is sanitised; filter `column` names and `data` keys are
//! interpolated into the SQL text as-is. An `update` or `delete` with no filters
//! affects every row of the table. `users` is in the allow-list, so a `select`
//! on it returns the stored (plain-text) passwords.

use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
use crate::AppState;

/// Tables the mobile app may access through `/api/query`.
/// `scribe_achievements` and `certificates` are intentionally not listed.
const ALLOWED_TABLES: &[&str] = &[
    "users", "profiles", "exam_requests",
    "scribe_applications", "notifications", "chat_messages",
    "support_tickets", "scribe_reviews", "student_reviews",
    "assignment_requests",
];

/// One `WHERE` condition. All filters in a request are combined with `AND`.
#[derive(Deserialize)]
pub struct QueryFilter {
    /// Column name. Inserted into the SQL text unescaped (not a bound parameter).
    pub column: String,
    /// Value to compare against; bound as a text parameter via [`value_to_string`].
    pub value: Value,
    /// `"neq"` produces `!=`; anything else (or absent) produces `=`.
    pub operator: Option<String>, // "neq" or default "eq"
}

/// JSON body of `POST /api/query` (keys are camelCase, e.g. `sortField`).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryPayload {
    /// Target table; must be in [`ALLOWED_TABLES`].
    pub table: String,
    /// `"select"`, `"insert"`, `"update"` or `"delete"`.
    pub action: String,           // "select" | "insert" | "update"
    /// Optional `WHERE` conditions (used by select, update and delete).
    pub filters: Option<Vec<QueryFilter>>,
    /// Column → value map for insert (new row) and update (`SET` clause).
    pub data: Option<serde_json::Map<String, Value>>,
    /// Select only: column for `ORDER BY` (non-alphanumeric/underscore chars are removed).
    pub sort_field: Option<String>,
    /// Select only: sort direction; defaults to ascending.
    pub sort_ascending: Option<bool>,
    /// Select only: `LIMIT n`.
    pub limit: Option<i64>,
    /// Select only: when true, return just the first row (or `null`) instead of an array.
    pub single: Option<bool>,
}

/// `POST /api/query` – entry point: checks the table allow-list and dispatches
/// on `action`. Unknown actions return `400 Invalid query action`.
/// No authentication is performed.
pub async fn database_query(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<QueryPayload>,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    if !ALLOWED_TABLES.contains(&payload.table.as_str()) {
        return Err((axum::http::StatusCode::BAD_REQUEST, "Invalid table access".to_string()));
    }

    match payload.action.as_str() {
        "select" => handle_select(&state, &payload).await,
        "insert" => handle_insert(&state, &payload).await,
        "update" => handle_update(&state, &payload).await,
        "delete" => handle_delete(&state, &payload).await,
        _ => Err((axum::http::StatusCode::BAD_REQUEST, "Invalid query action".to_string())),
    }
}

/// Builds and runs `SELECT * FROM <table> [WHERE ...] [ORDER BY ...] [LIMIT n]`.
///
/// Every column of every row is converted to JSON with [`libsql_value_to_json`].
/// Returns `{ "data": [...] }`, or `{ "data": <first row or null> }` when `single` is set.
async fn handle_select(
    state: &Arc<AppState>,
    payload: &QueryPayload,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    let mut sql = format!("SELECT * FROM {}", payload.table);
    let mut params: Vec<String> = vec![];
    let mut param_idx = 1;

    // WHERE: one numbered placeholder (?1, ?2, ...) per filter, joined with AND.
    if let Some(filters) = &payload.filters {
        if !filters.is_empty() {
            let clauses: Vec<String> = filters.iter().map(|f| {
                let op = if f.operator.as_deref() == Some("neq") { "!=" } else { "=" };
                let clause = format!("{} {} ?{}", f.column, op, param_idx);
                params.push(value_to_string(&f.value));
                param_idx += 1;
                clause
            }).collect();
            sql += &format!(" WHERE {}", clauses.join(" AND "));
        }
    }

    // ORDER BY: the sort column is stripped to [A-Za-z0-9_] because it cannot be a bound parameter.
    if let Some(field) = &payload.sort_field {
        let dir = if payload.sort_ascending.unwrap_or(true) { "ASC" } else { "DESC" };
        let clean: String = field.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
        sql += &format!(" ORDER BY {} {}", clean, dir);
    }

    // LIMIT: `limit` is an i64, so formatting it into the SQL is safe.
    if let Some(lim) = payload.limit {
        sql += &format!(" LIMIT {}", lim);
    }

    let conn = state.conn();
    let mut rows = conn.query(&sql, params).await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Turn each row into a JSON object keyed by column name.
    // A row-read error simply ends the loop (treated as "no more rows").
    let mut results: Vec<Value> = vec![];
    while let Some(row) = rows.next().await.unwrap_or(None) {
        let col_count = row.column_count();
        let mut map = serde_json::Map::new();
        for i in 0..col_count {
            let name = row.column_name(i).unwrap_or("").to_string();
            let val: libsql::Value = row.get_value(i).unwrap_or(libsql::Value::Null);
            map.insert(name, libsql_value_to_json(val));
        }
        results.push(Value::Object(map));
    }

    // `single` mimics Supabase's `.single()`: return one object instead of an array.
    if payload.single.unwrap_or(false) {
        let single_val = results.into_iter().next().unwrap_or(Value::Null);
        Ok(Json(serde_json::json!({ "data": single_val })))
    } else {
        Ok(Json(serde_json::json!({ "data": results })))
    }
}

/// Builds and runs `INSERT INTO <table> (cols...) VALUES (?1, ?2, ...)` from `data`.
///
/// `400` if `data` is missing. On success echoes the submitted `data` back as
/// `{ "data": {...}, "error": null }`; the new row's id is not returned.
async fn handle_insert(
    state: &Arc<AppState>,
    payload: &QueryPayload,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    let data = payload.data.as_ref()
        .ok_or((axum::http::StatusCode::BAD_REQUEST, "Missing data object in insert request".to_string()))?;

    // Column list comes from the JSON keys; values are bound in the same (map) order.
    let cols: Vec<&String> = data.keys().collect();
    let placeholders: Vec<String> = (1..=cols.len()).map(|i| format!("?{}", i)).collect();
    let sql = format!(
        "INSERT INTO {} ({}) VALUES ({})",
        payload.table,
        cols.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(", "),
        placeholders.join(", ")
    );
    let params: Vec<String> = data.values().map(value_to_string).collect();

    state.conn().execute(&sql, params).await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Background email hooks:
    // 1. Scribe applied for a request -> send application confirmation email.
    if payload.table == "scribe_applications" {
        let scribe_id = data.get("scribe_id").map(value_to_string).unwrap_or_default();
        let req_id = data.get("request_id").map(value_to_string).unwrap_or_default().parse::<i64>().unwrap_or(0);
        let req_type = data.get("type").map(value_to_string).unwrap_or_else(|| "exam".to_string());
        if !scribe_id.is_empty() && req_id > 0 {
            let db = state.db.clone();
            tokio::spawn(async move {
                let _ = crate::mailer::send_application_submitted_email(&db, &scribe_id, req_id, &req_type).await;
            });
        }
    } else if payload.table == "exam_requests" || payload.table == "assignment_requests" {
        // 2. New request created -> send occasional scribe digest if >= 4 pending requests.
        let db = state.db.clone();
        tokio::spawn(async move {
            let _ = crate::mailer::send_scribe_digest_if_needed(&db, false).await;
        });
    }

    Ok(Json(serde_json::json!({ "data": data, "error": null })))
}

/// Builds and runs `UPDATE <table> SET col = ?1, ... [WHERE ...]`.
///
/// `400` if `data` is missing; an empty `data` object is a no-op. Without
/// filters the update applies to every row. Returns `{ "data": null, "error": null }`.
async fn handle_update(
    state: &Arc<AppState>,
    payload: &QueryPayload,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    let data = payload.data.as_ref()
        .ok_or((axum::http::StatusCode::BAD_REQUEST, "Missing data object in update request".to_string()))?;

    if data.is_empty() {
        return Ok(Json(serde_json::json!({ "data": null, "error": null })));
    }

    // SET clause takes placeholders ?1..?k; WHERE placeholders continue from ?k+1.
    let mut param_idx = 1;
    let set_clauses: Vec<String> = data.keys().map(|col| {
        let clause = format!("{} = ?{}", col, param_idx);
        param_idx += 1;
        clause
    }).collect();

    let mut params: Vec<String> = data.values().map(value_to_string).collect();
    let mut sql = format!("UPDATE {} SET {}", payload.table, set_clauses.join(", "));

    if let Some(filters) = &payload.filters {
        if !filters.is_empty() {
            let clauses: Vec<String> = filters.iter().map(|f| {
                let op = if f.operator.as_deref() == Some("neq") { "!=" } else { "=" };
                let clause = format!("{} {} ?{}", f.column, op, param_idx);
                params.push(value_to_string(&f.value));
                param_idx += 1;
                clause
            }).collect();
            sql += &format!(" WHERE {}", clauses.join(" AND "));
        }
    }

    state.conn().execute(&sql, params).await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Background email hook: when a request is confirmed/matched, notify student & scribe.
    if payload.table == "exam_requests" || payload.table == "assignment_requests" {
        let is_matched = data
            .get("status")
            .map(value_to_string)
            .map(|s| s.eq_ignore_ascii_case("matched"))
            .unwrap_or(false);
        if is_matched {
            if let Some(filters) = &payload.filters {
                if let Some(id_filter) = filters.iter().find(|f| f.column == "id") {
                    if let Ok(req_id) = value_to_string(&id_filter.value).parse::<i64>() {
                        let req_type = if payload.table == "assignment_requests" { "assignment" } else { "exam" };
                        let db = state.db.clone();
                        tokio::spawn(async move {
                            let _ = crate::mailer::send_request_confirmed_emails(&db, req_id, req_type).await;
                        });
                    }
                }
            }
        }
    }

    Ok(Json(serde_json::json!({ "data": null, "error": null })))
}

// Helpers
/// Converts a JSON value to the text that is bound as a SQL parameter.
///
/// Strings are used as-is; numbers and booleans use their JSON text (`true`/`false`);
/// arrays and objects are stored as JSON text; `null` becomes an empty string
/// (so a JSON `null` cannot store SQL `NULL` through this endpoint).
fn value_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b)   => b.to_string(),
        Value::Array(_)  => v.to_string(),
        Value::Null      => "".to_string(),
        _                => v.to_string(),
    }
}

/// Converts a libsql column value to JSON. Non-finite floats and BLOBs become `null`.
fn libsql_value_to_json(v: libsql::Value) -> Value {
    match v {
        libsql::Value::Text(s)    => Value::String(s),
        libsql::Value::Integer(i) => Value::Number(i.into()),
        libsql::Value::Real(f)    => serde_json::Number::from_f64(f)
            .map(Value::Number).unwrap_or(Value::Null),
        libsql::Value::Null       => Value::Null,
        libsql::Value::Blob(_)    => Value::Null,
    }
}

/// Builds and runs `DELETE FROM <table> [WHERE ...]`.
///
/// Warning: with no filters this deletes every row in the table.
/// Returns `{ "data": null, "error": null }`.
async fn handle_delete(
    state: &Arc<AppState>,
    payload: &QueryPayload,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    let mut sql = format!("DELETE FROM {}", payload.table);
    let mut params: Vec<String> = vec![];
    let mut param_idx = 1;

    // WHERE: same filter-to-SQL mapping as handle_select.
    if let Some(filters) = &payload.filters {
        if !filters.is_empty() {
            let clauses: Vec<String> = filters.iter().map(|f| {
                let op = if f.operator.as_deref() == Some("neq") { "!=" } else { "=" };
                let clause = format!("{} {} ?{}", f.column, op, param_idx);
                params.push(value_to_string(&f.value));
                param_idx += 1;
                clause
            }).collect();
            sql += &format!(" WHERE {}", clauses.join(" AND "));
        }
    }

    state.conn().execute(&sql, params).await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(serde_json::json!({ "data": null, "error": null })))
}
