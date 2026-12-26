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
            let key = cfg
                .translation_key()
                .ok_or(Failure::Input("Falta la clave de traducción."))?;
            let response = transport::client()
                .get(format!(
                    "{}/models",
                    cfg.translation_base_url.trim_end_matches('/')
                ))
                .bearer_auth(key.expose_secret())
                .send()
                .await
                .map_err(|_| Failure::Platform)?;
            let data: Value = transport::provider_json(response)
                .await
                .map_err(|_| Failure::Platform)?;
            if !data["data"]
                .as_array()
                .is_some_and(|a| a.iter().any(|m| m["id"] == cfg.translation_model))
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
