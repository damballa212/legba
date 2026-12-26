use super::{Failure, Result};
use crate::core::{
    config::AppConfig,
    link::{self, Target},
    profile,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;
fn target(scope: &str) -> Result<Target> {
    let parts: Vec<_> = scope.split(':').collect();
    match parts.as_slice() {
        ["telegram", id] => Ok(Target::Telegram(id.parse().map_err(|_| Failure::Invalid)?)),
        ["discord", _, guild, channel] => Ok(Target::Discord {
            guild: guild.to_string(),
            channel: channel.to_string(),
        }),
        _ => Err(Failure::Invalid),
    }
}
// Only conversation metadata is projected. Never expose speaker IDs, text or transcripts.
pub async fn snapshot(db: &PgPool) -> Result<Value> {
    let links=sqlx::query_scalar::<_,String>(r#"
    SELECT json_build_object(
      'scope',q.scope,'version',q.generation,'public',q.public_join,'history',q.history,
      'speech',q.speech,'transcription',q.transcription,'days',q.days,'voice',q.voice,
      'engine',q.engine,'a',coalesce(t.lang_a,d.lang_a),'b',coalesce(t.lang_b,d.lang_b),
      'active',coalesce(t.translation_enabled,d.translation_enabled,false),
      'assistant',coalesce(s.assistant AND s.mentions,false),'search',coalesce(s.search,false),
      'tone',coalesce(p.tone,'neutral'),'glossary',coalesce(p.glossary,'[]'::jsonb)
    )::text FROM quip_links q
    LEFT JOIN telegram_chat_config t ON q.scope = 'telegram:'||t.chat_id
    LEFT JOIN discord_channel_config d ON q.scope = 'discord:'||octet_length(d.guild_id)||':'||d.guild_id||':'||d.channel_id
    LEFT JOIN conversation_assistant s ON s.channel_id=q.scope
    LEFT JOIN translation_profiles p ON p.conversation_id=q.scope
    ORDER BY q.linked_at DESC"#).fetch_all(db).await?;
    let links: Vec<Value> = links
        .iter()
        .map(|v| serde_json::from_str(v).map_err(|_| Failure::Database))
        .collect::<Result<_>>()?;
    let public: bool = sqlx::query_scalar("SELECT public_join FROM quip_instance")
        .fetch_one(db)
        .await?;
    let stats:Vec<(String,i64,i64,i64)>=sqlx::query_as(
        "SELECT platform,count(*) filter (where validation_status='accepted'),
        count(*) filter (where validation_status!='accepted'),coalesce(avg(latency_ms),0)::bigint
        FROM translation_events WHERE created_at>=now()-interval '24 hours' GROUP BY platform ORDER BY platform"
    ).fetch_all(db).await?;
    Ok(json!({"links":links,"public":public,"stats":stats}))
}

pub async fn change(
    db: &PgPool,
    cfg: &AppConfig,
    scope: &str,
    generation: Uuid,
    action: &str,
) -> Result<String> {
    let target = target(scope)?;
    if let Some(value) = action.strip_prefix("term:") {
        let mut tx = db.begin().await?;
        let valid: Option<bool> = sqlx::query_scalar(
            "SELECT true FROM quip_links WHERE scope=$1 AND generation=$2 FOR UPDATE",
        )
        .bind(scope)
        .bind(generation)
        .fetch_optional(&mut *tx)
        .await?;
        if valid.is_none() {
            return Err(Failure::Stale);
        }
        if !value.starts_with("add ") && !value.starts_with("remove ") {
            return Err(Failure::Invalid);
        }
        let reply = profile::command(db, scope, true, &format!("glosario {value}"))
            .await
            .ok_or(Failure::Invalid)?;
        tx.commit().await?;
        return Ok(reply);
    }
    if !matches!(
        action.split(':').next(),
        Some(
            "pair"
                | "resume"
                | "pause"
                | "remove"
                | "voice"
                | "tone"
                | "stt"
                | "tts"
                | "days"
                | "history"
                | "engine"
                | "assistant"
                | "search"
        )
    ) {
        return Err(Failure::Invalid);
    }
    let page = link::menu(
        db,
        &target,
        scope,
        cfg,
        true,
        &format!("q:{}:{action}", generation.simple()),
        None,
    )
    .await
    .map_err(|_| Failure::Invalid)?;
    if !page.unlinked && page.rows.is_empty() {
        return Err(Failure::Stale);
    }
    Ok(if page.unlinked {
        "Conversación desvinculada."
    } else {
        "Cambios guardados."
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn both_platforms_require_current_grants_and_apply_changes() {
        let url = std::env::var("TEST_DATABASE_URL").expect("disposable database");
        let cfg = AppConfig::from_pairs([("DATABASE_URL", &url)]).unwrap();
        let db = crate::core::db::connect_pool(&url).await.unwrap();
        crate::core::db::run_migrations(&db).await.unwrap();
        for (platform, scope) in [
            ("telegram", "telegram:-994081"),
            ("discord", "discord:4:9940:994082"),
        ] {
            let chat = target(scope).unwrap();
            let code = link::invite(&db, platform).await.unwrap();
            link::menu(&db, &chat, scope, &cfg, true, "home", Some(&code))
                .await
                .unwrap();
            let fetch = || async {
                snapshot(&db).await.unwrap()["links"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["scope"] == scope)
                    .unwrap()
                    .clone()
            };
            let row = fetch().await;
            let version = Uuid::parse_str(row["version"].as_str().unwrap()).unwrap();
            assert!(
                change(&db, &cfg, scope, Uuid::new_v4(), "remove")
                    .await
                    .is_err()
            );
            for op in [
                "pair:es:en",
                "history:on",
                "pause",
                "term:add es:casa = en:house",
            ] {
                change(&db, &cfg, scope, version, op).await.unwrap();
            }
            let row = fetch().await;
            assert_eq!(row["a"], "es");
            assert_eq!(row["active"], false);
            assert_eq!(row["history"], true);
            assert_eq!(row["glossary"][0]["right"], "house");
            for op in ["term:remove 1", "remove"] {
                change(&db, &cfg, scope, version, op).await.unwrap();
            }
            for op in ["resume", "term:add es:casa = en:house"] {
                assert!(change(&db, &cfg, scope, version, op).await.is_err());
            }
        }
    }
}
