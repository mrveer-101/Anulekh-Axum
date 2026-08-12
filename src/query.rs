use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
use crate::AppState;

const ALLOWED_TABLES: &[&str] = &[
    "users", "profiles", "exam_requests",
    "scribe_applications", "notifications", "chat_messages",
    "support_tickets", "scribe_reviews", "student_reviews",
    "assignment_requests",
];

#[derive(Deserialize)]
pub struct QueryFilter {
    pub column: String,
    pub value: Value,
    pub operator: Option<String>, // "neq" or default "eq"
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryPayload {
    pub table: String,
    pub action: String,           // "select" | "insert" | "update"
    pub filters: Option<Vec<QueryFilter>>,
    pub data: Option<serde_json::Map<String, Value>>,
    pub sort_field: Option<String>,
    pub sort_ascending: Option<bool>,
    pub limit: Option<i64>,
    pub single: Option<bool>,
}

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

async fn handle_select(
    state: &Arc<AppState>,
    payload: &QueryPayload,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    let mut sql = format!("SELECT * FROM {}", payload.table);
    let mut params: Vec<String> = vec![];
    let mut param_idx = 1;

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

    if let Some(field) = &payload.sort_field {
        let dir = if payload.sort_ascending.unwrap_or(true) { "ASC" } else { "DESC" };
        let clean: String = field.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
        sql += &format!(" ORDER BY {} {}", clean, dir);
    }

    if let Some(lim) = payload.limit {
        sql += &format!(" LIMIT {}", lim);
    }

    let conn = state.conn();
    let mut rows = conn.query(&sql, params).await
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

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

    if payload.single.unwrap_or(false) {
        let single_val = results.into_iter().next().unwrap_or(Value::Null);
        Ok(Json(serde_json::json!({ "data": single_val })))
    } else {
        Ok(Json(serde_json::json!({ "data": results })))
    }
}

async fn handle_insert(
    state: &Arc<AppState>,
    payload: &QueryPayload,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    let data = payload.data.as_ref()
        .ok_or((axum::http::StatusCode::BAD_REQUEST, "Missing data object in insert request".to_string()))?;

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

    Ok(Json(serde_json::json!({ "data": data, "error": null })))
}

async fn handle_update(
    state: &Arc<AppState>,
    payload: &QueryPayload,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    let data = payload.data.as_ref()
        .ok_or((axum::http::StatusCode::BAD_REQUEST, "Missing data object in update request".to_string()))?;

    if data.is_empty() {
        return Ok(Json(serde_json::json!({ "data": null, "error": null })));
    }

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

    Ok(Json(serde_json::json!({ "data": null, "error": null })))
}

// Helpers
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

async fn handle_delete(
    state: &Arc<AppState>,
    payload: &QueryPayload,
) -> Result<Json<Value>, (axum::http::StatusCode, String)> {
    let mut sql = format!("DELETE FROM {}", payload.table);
    let mut params: Vec<String> = vec![];
    let mut param_idx = 1;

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
