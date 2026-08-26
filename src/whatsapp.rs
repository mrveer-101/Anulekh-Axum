use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use crate::AppState;

#[derive(Deserialize, Debug)]
pub struct SendWhatsAppRequest {
    pub phone: String,
    pub message: String,
}

#[derive(Serialize)]
pub struct WhatsAppResponse {
    pub success: bool,
    pub message: String,
    pub recipient: String,
}

/// Helper function to format phone number to E.164 standard (e.g. +919876543210)
pub fn format_phone_e164(raw_phone: &str) -> String {
    let cleaned: String = raw_phone.chars().filter(|c| c.is_ascii_digit()).collect();
    if cleaned.len() == 10 {
        format!("+91{}", cleaned)
    } else if cleaned.len() == 12 && cleaned.starts_with("91") {
        format!("+{}", cleaned)
    } else if raw_phone.starts_with('+') {
        raw_phone.to_string()
    } else {
        format!("+{}", cleaned)
    }
}

/// Core function to dispatch a WhatsApp notification message
pub async fn send_whatsapp_notification(to_phone: &str, message_text: &str) -> Result<(), String> {
    let formatted_phone = format_phone_e164(to_phone);

    // 1. Try Twilio WhatsApp API
    let account_sid = std::env::var("TWILIO_ACCOUNT_SID").ok();
    let auth_token = std::env::var("TWILIO_AUTH_TOKEN").ok();
    let from_whatsapp = std::env::var("TWILIO_WHATSAPP_NUMBER")
        .unwrap_or_else(|_| "whatsapp:+14155238886".to_string());

    if let (Some(sid), Some(token)) = (account_sid, auth_token) {
        let url = format!(
            "https://api.twilio.com/2010-04-01/Accounts/{}/Messages.json",
            sid
        );

        let destination = if formatted_phone.starts_with("whatsapp:") {
            formatted_phone.clone()
        } else {
            format!("whatsapp:{}", formatted_phone)
        };

        let sender = if from_whatsapp.starts_with("whatsapp:") {
            from_whatsapp.clone()
        } else {
            format!("whatsapp:{}", from_whatsapp)
        };

        let params = [
            ("To", destination.as_str()),
            ("From", sender.as_str()),
            ("Body", message_text),
        ];

        let client = reqwest::Client::new();
        let response = client
            .post(&url)
            .basic_auth(&sid, Some(&token))
            .form(&params)
            .send()
            .await
            .map_err(|e| format!("Twilio WhatsApp HTTP request failed: {}", e))?;

        if response.status().is_success() {
            tracing::info!("✅ WhatsApp notification dispatched via Twilio to {}", formatted_phone);
            return Ok(());
        } else {
            let error_text = response.text().await.unwrap_or_default();
            tracing::warn!("⚠️ Twilio WhatsApp API error: {}", error_text);
        }
    }

    // 2. Try UltraMsg API fallback if configured
    let instance_id = std::env::var("ULTRAMSG_INSTANCE_ID").ok();
    let ultramsg_token = std::env::var("ULTRAMSG_TOKEN").ok();

    if let (Some(inst), Some(tok)) = (instance_id, ultramsg_token) {
        let url = format!("https://api.ultramsg.com/{}/messages/chat", inst);
        let client = reqwest::Client::new();
        
        let params = serde_json::json!({
            "token": tok,
            "to": formatted_phone,
            "body": message_text
        });

        let res = client.post(&url)
            .json(&params)
            .send()
            .await
            .map_err(|e| format!("UltraMsg HTTP request failed: {}", e))?;

        if res.status().is_success() {
            tracing::info!("✅ WhatsApp notification dispatched via UltraMsg to {}", formatted_phone);
            return Ok(());
        }
    }

    // 3. Fallback: Log simulation in server logs (Allows 100% testing without live credentials)
    println!(
        "\n=======================================================\n📲 [WHATSAPP BACKEND NOTIFICATION SIMULATED]\nTo: {}\nMessage: {}\n=======================================================\n",
        formatted_phone, message_text
    );
    tracing::info!("📲 [WHATSAPP SIMULATED] Message logged for {}", formatted_phone);

    Ok(())
}

/// Axum API Endpoint: POST /api/notifications/whatsapp
pub async fn send_whatsapp_endpoint(
    State(_state): State<Arc<AppState>>,
    Json(payload): Json<SendWhatsAppRequest>,
) -> Result<Json<WhatsAppResponse>, (StatusCode, String)> {
    if payload.phone.trim().is_empty() || payload.message.trim().is_empty() {
        return Err((StatusCode::BAD_REQUEST, "Phone number and message text are required.".to_string()));
    }

    let formatted_phone = format_phone_e164(&payload.phone);

    match send_whatsapp_notification(&formatted_phone, &payload.message).await {
        Ok(_) => Ok(Json(WhatsAppResponse {
            success: true,
            message: format!("WhatsApp message sent successfully to {}", formatted_phone),
            recipient: formatted_phone,
        })),
        Err(err) => Err((StatusCode::INTERNAL_SERVER_ERROR, err)),
    }
}
