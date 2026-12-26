//! The adapters derive both the author and conversation from the platform event.
//! No command accepts an arbitrary user or conversation identifier.
use crate::core::{
    errors::AppResult,
    profile,
    translation::{history::sender_language, normalize_supported_lang},
};
use sqlx::PgPool;

#[derive(Default, Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct Settings {
    pub mentions: bool,
    pub assistant: bool,
    pub search: bool,
}

pub async fn settings(pool: &PgPool, channel: &str) -> AppResult<Settings> {
    Ok(sqlx::query_as(
        "SELECT mentions,assistant,search FROM conversation_assistant WHERE channel_id=$1",
    )
    .bind(channel)
    .fetch_optional(pool)
    .await?
    .unwrap_or_default())
}

pub async fn command(
    pool: &PgPool,
    channel: &str,
    user: &str,
    is_admin: bool,
    history_days: Option<u32>,
    rest: &str,
) -> Option<String> {
    if let Some(help) = crate::core::commands::help(rest) {
        return Some(help.to_owned());
    }
    if let Some(reply) = profile::command(pool, channel, is_admin, rest).await {
        return Some(reply);
    }
    let mut args = rest.split_whitespace();
    let name = args.next()?.to_ascii_lowercase();
    let en = matches!(
        name.as_str(),
        "language" | "assistant" | "mentions" | "search"
    );
    let say = |a: &str, b: &str| if en { a.to_owned() } else { b.to_owned() };
    let failed = || {
        say(
            "Could not access settings.",
            "No se pudo acceder a los ajustes.",
        )
    };
    let value = args.next().unwrap_or("status").to_ascii_lowercase();
    if matches!(name.as_str(), "language" | "idioma") {
        if args.next().is_some() {
            return Some(say(
                "Use one language code.",
                "Usa un solo código de idioma.",
            ));
        }
        if matches!(value.as_str(), "forget" | "olvidar") {
            return Some(
                match sqlx::query(
                    "DELETE FROM translation_speakers WHERE channel_id=$1 AND user_id=$2",
                )
                .bind(channel)
                .bind(user)
                .execute(pool)
                .await
                {
                    Ok(_) => say(
                        "Language forgotten. Future messages can be learned again.",
                        "Idioma olvidado. Los próximos mensajes pueden volver a definirlo.",
                    ),
                    Err(_) => failed(),
                },
            );
        }
        let Some(days) = history_days else {
            return Some(say("History is off.", "El historial está desactivado."));
        };
        if matches!(value.as_str(), "status" | "estado") {
            return Some(match sender_language(pool, channel, user, days).await {
                Ok(Some(lang)) => format!("{} {lang}", say("Your language", "Tu idioma")),
                Ok(None) => say("No saved language.", "Sin idioma guardado."),
                Err(_) => failed(),
            });
        }
        let Some(code) = normalize_supported_lang(&value) else {
            return Some(say("Unknown language.", "Idioma desconocido."));
        };
        return Some(match sqlx::query("INSERT INTO translation_speakers(channel_id,user_id,lang,seen_at) VALUES ($1,$2,$3,now())
          ON CONFLICT(channel_id,user_id) DO UPDATE SET lang=EXCLUDED.lang,seen_at=now(),display_name=NULL")
          .bind(channel).bind(user).bind(&code).execute(pool).await{
            Ok(_)=>format!("{} {code}",say("Saved language","Idioma guardado")),
            Err(_)=>failed(),
        });
    }
    let field = match name.as_str() {
        "assistant" | "asistente" => "assistant",
        "mentions" | "menciones" => "mentions",
        "search" | "buscar" => "search",
        _ => return None,
    };
    if matches!(value.as_str(), "status" | "estado") {
        return Some(match settings(pool, channel).await {
            Ok(s) => format!(
                "{}={} · {}={} · {}={}",
                say("Mentions", "Menciones"),
                s.mentions,
                say("Assistant", "Asistente"),
                s.assistant,
                say("Search", "Búsqueda"),
                s.search
            ),
            Err(_) => failed(),
        });
    }
    if !is_admin {
        return Some(say("Administrators only.", "Solo administradores."));
    }
    let enabled = match (value.as_str(), args.next()) {
        ("on" | "activar", None) => true,
        ("off" | "desactivar", None) => false,
        _ => {
            return Some(say(
                "Use on, off or status.",
                "Usa activar, desactivar o estado.",
            ));
        }
    };
    // Field is selected exclusively from the three constants above.
    let query = format!(
        "INSERT INTO conversation_assistant(channel_id,{field}) VALUES ($1,$2) ON CONFLICT(channel_id) DO UPDATE SET {field}=EXCLUDED.{field}"
    );
    Some(
        match sqlx::query(&query)
            .bind(channel)
            .bind(enabled)
            .execute(pool)
            .await
        {
            Ok(_) => format!("{} · {name}={enabled}", say("Saved", "Guardado")),
            Err(_) => failed(),
        },
    )
}

/// Resolve mention permissions and languages from a single snapshot. A missing
/// opt-in returns no result, including when an adapter fails to fetch settings.
pub async fn mention_languages(
    pool: &PgPool,
    channel: &str,
    discord: Option<(&str, &str)>,
    telegram: Option<i64>,
) -> AppResult<Option<(String, String, bool)>> {
    let row = match (discord, telegram) {
        (Some((guild, id)), None) if crate::core::conversation::discord(guild, id) == channel => {
            sqlx::query_as(
                "SELECT c.lang_a,c.lang_b,s.search
                 FROM conversation_assistant s
                 JOIN discord_channel_config c ON c.channel_id=$2
                 AND c.guild_id=$3
                 WHERE c.translation_enabled
                 AND s.channel_id=$1
                 AND s.assistant
                 AND s.mentions",
            )
            .bind(channel)
            .bind(id)
            .bind(guild)
            .fetch_optional(pool)
            .await?
        }
        (None, Some(id)) if crate::core::telegram::context_belongs_to_chat(channel, id) => {
            sqlx::query_as(
                "SELECT c.lang_a,c.lang_b,s.search
                 FROM conversation_assistant s
                 JOIN telegram_chat_config c ON c.chat_id=$2
                 WHERE c.translation_enabled
                 AND s.channel_id=$1
                 AND s.assistant
                 AND s.mentions",
            )
            .bind(channel)
            .bind(id)
            .fetch_optional(pool)
            .await?
        }
        _ => None,
    };
    Ok(row)
}
