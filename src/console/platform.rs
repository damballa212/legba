use super::{Failure, Result};
use crate::core::{
    config::AppConfig, discord::DISCORD_API_BASE, link, telegram::client::TelegramClient, transport,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use qrcode::{QrCode, render::svg};
use serde_json::{Value, json};
use sqlx::PgPool;

fn telegram(cfg: &AppConfig) -> Result<TelegramClient> {
    let token = cfg
        .telegram_bot_token
        .as_ref()
        .ok_or(Failure::Input("Configura Telegram primero."))?;
    TelegramClient::new(token.expose_secret().to_owned()).map_err(|_| Failure::Platform)
}
async fn discord_id(cfg: &AppConfig) -> Result<String> {
    let token = cfg
        .discord_bot_token
        .as_ref()
        .ok_or(Failure::Input("Configura Discord primero."))?;
    let response = transport::client()
        .get(format!("{DISCORD_API_BASE}/users/@me"))
        .header("Authorization", format!("Bot {}", token.expose_secret()))
        .send()
        .await
        .map_err(|_| Failure::Platform)?;
    let data: Value = transport::provider_json(response)
        .await
        .map_err(|_| Failure::Platform)?;
    let id = data["id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) && data["bot"] == true)
        .ok_or(Failure::Platform)?;
    Ok(id.into())
}
// Select credentials server-side. A draft URL from the browser must never
// receive a stored key. Only the public OpenRouter catalog is anonymous.
pub(super) async fn catalog(cfg: &AppConfig, slot: &str) -> Result<Vec<String>> {
    let (url, key) = match slot {
        "primary" => (cfg.translation_base_url.as_str(), cfg.translation_key()),
        "base" => (cfg.ai_base_url.as_str(), cfg.openai_api_key.as_ref()),
        "second" => (
            cfg.translation_fallback_base_url.as_str(),
            cfg.fallback_key(
                &cfg.translation_fallback_base_url,
                cfg.translation_fallback_api_key.as_ref(),
            ),
        ),
        "third" => (
            cfg.translation_fallback2_base_url.as_str(),
            cfg.fallback_key(
                &cfg.translation_fallback2_base_url,
                cfg.translation_fallback2_api_key.as_ref(),
            ),
        ),
        "public" => ("https://openrouter.ai/api/v1", None),
        _ => return Err(Failure::Invalid),
    };
    if !crate::core::config::provider_url(url).is_some_and(|u| u.scheme() == "https") {
        return Err(Failure::Input("El catálogo requiere una URL HTTPS válida."));
    }
    let mut request = transport::client().get(format!("{}/models", url.trim_end_matches('/')));
    if let Some(key) = key {
        request = request.bearer_auth(key.expose_secret());
    } else if slot != "public" {
        return Err(Failure::Input(
            "Guarda la clave de este proveedor para consultar el catálogo.",
        ));
    }
    let response = request.send().await.map_err(|_| Failure::Platform)?;
    let bytes = transport::read_bounded(response, 8 * 1024 * 1024)
        .await
        .map_err(|_| Failure::Platform)?;
    model_ids(&bytes)
}

fn model_ids(bytes: &[u8]) -> Result<Vec<String>> {
    #[derive(serde::Deserialize)]
    struct Catalog {
        data: Vec<Model>,
    }
    #[derive(serde::Deserialize)]
    struct Model {
        id: Option<String>,
    }
    let data: Catalog = serde_json::from_slice(bytes).map_err(|_| Failure::Platform)?;
    let mut ids: Vec<_> = data
        .data
        .into_iter()
        .filter_map(|m| m.id)
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 200
                && !id.contains(char::is_whitespace)
                && !id.contains(char::is_control)
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() || ids.len() > 5000 {
        return Err(Failure::Platform);
    }
    Ok(ids)
}

#[test]
fn catalog_only_exposes_distinct_model_ids() {
    let bytes =
        br#"{"data":[{"id":"test/one","owner":"private"},{"id":"test/one"},{"id":"x\ny"},{}]}"#;
    assert_eq!(model_ids(bytes).unwrap(), vec!["test/one"]);
    assert!(model_ids(br#"{"error":"denied"}"#).is_err());
}

pub async fn check(cfg: &AppConfig, platform: &str) -> Result<&'static str> {
    match platform {
        "telegram" => {
            let bot = telegram(cfg)?;
            let me: Value = bot
                .call("getMe", json!({}))
                .await
                .map_err(|_| Failure::Platform)?;
            if bot.check_polling().await.is_err() {
                return Err(Failure::Input(
                    "Revisa el webhook de Telegram antes de activar el polling.",
                ));
            }
            if me["can_read_all_group_messages"] != true {
                return Ok(
                    "Token válido. Para traducir en grupos revisa la privacidad con BotFather.",
                );
            }
            Ok("Telegram responde y permite leer los grupos.")
        }
        "discord" => {
            discord_id(cfg).await?;
            Ok("Discord reconoce el bot. Comprueba Message Content Intent en el portal.")
        }
        "provider" => {
            if !catalog(cfg, "primary")
                .await?
                .contains(&cfg.translation_model)
            {
                return Err(Failure::Input(
                    "No se encontró el modelo en el catálogo. Comprueba su identificador.",
                ));
            }
            Ok("Modelo listado. El catálogo no confirma saldo ni permisos de generación.")
        }
        _ => Err(Failure::Invalid),
    }
}
pub async fn adjust_telegram(cfg: &AppConfig, delete: bool, disable: bool) -> Result<()> {
    let client = telegram(cfg)?;
    if delete {
        client
            .call::<bool>("deleteWebhook", json!({"drop_pending_updates":false}))
            .await
            .map_err(|_| Failure::Platform)?;
    }
    if disable {
        client
            .call::<bool>("setMySettings", json!({"can_read_all_group_messages":true}))
            .await
            .map_err(|_| Failure::Platform)?;
    }
    Ok(())
}
pub async fn invite(db: &PgPool, cfg: &AppConfig, platform: &str) -> Result<Value> {
    let url = match platform {
        "telegram" => {
            let name = telegram(cfg)?
                .get_me()
                .await
                .map_err(|_| Failure::Platform)?
                .username
                .filter(|n| {
                    !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
                .ok_or(Failure::Platform)?;
            format!("https://t.me/{name}?startgroup=")
        }
        "discord" => format!(
            "https://discord.com/oauth2/authorize?client_id={}&scope=bot%20applications.commands&permissions=84992",
            discord_id(cfg).await?
        ),
        _ => return Err(Failure::Invalid),
    };
    let code = link::invite(db, platform)
        .await
        .map_err(|_| Failure::Database)?;
    let (url, command) = if platform == "telegram" {
        (url.clone() + &code, format!("/setup {code}"))
    } else {
        (url, format!("/setup code:{code}"))
    };
    let qr = QrCode::new(&url)
        .map_err(|_| Failure::Invalid)?
        .render::<svg::Color>()
        .min_dimensions(192, 192)
        .build();
    Ok(
        json!({"platform":platform,"url":url,"command":command,"qr":format!("data:image/svg+xml;base64,{}",STANDARD.encode(qr))}),
    )
}
