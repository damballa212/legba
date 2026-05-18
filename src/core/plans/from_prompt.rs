use reqwest::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::{debug, info, instrument};
use uuid::Uuid;

use crate::core::{
    config::AppConfig,
    discord::{GuildStructure, models::permissions, parse_permissions},
    errors::{AppError, AppResult},
    plans::models::{ActionKind, Plan, PlanStatus, PlannedAction},
};

/// Generate a plan from a natural language prompt using the LLM.
#[instrument(skip(structure, config), fields(guild_id = %structure.guild_id))]
pub async fn generate_plan_from_prompt(
    prompt: &str,
    structure: &GuildStructure,
    config: &AppConfig,
) -> AppResult<Plan> {
    if !config.ai_enabled {
        return Err(AppError::Config(
            "AI is disabled. Set AI_ENABLED=true in config.".to_owned(),
        ));
    }

    let api_key = config
        .openai_api_key
        .as_ref()
        .ok_or_else(|| AppError::Config("OPENAI_API_KEY not configured".to_owned()))?
        .expose_secret()
        .to_owned();

    info!(prompt = %prompt, "generating plan from natural language prompt");

    let system = build_system_prompt(structure);
    let user = format!("Request: {prompt}");

    let payload = json!({
        "model": config.ai_model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user",   "content": user}
        ],
        "max_tokens": 2000,
        "temperature": 0.2,
        "response_format": {"type": "json_object"}
    });

    debug!(model = %config.ai_model, "calling LLM for prompt-based plan");

    let url = format!("{}/chat/completions", config.ai_base_url);
    let response = Client::new()
        .post(&url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .json(&payload)
        .send()
        .await?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(AppError::Discord(format!("AI API error {status}: {body}")));
    }

    let raw: Value = response.json().await?;
    let content = raw["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| AppError::Discord("Empty AI response".to_owned()))?;

    let tokens = raw["usage"]["total_tokens"].as_u64().unwrap_or(0);
    info!(tokens_used = tokens, "received LLM response");

    let parsed: LlmPlanResponse = serde_json::from_str(content).map_err(|e| {
        AppError::Discord(format!(
            "Failed to parse AI response as JSON: {e}\nRaw: {content}"
        ))
    })?;

    let actions: Vec<PlannedAction> = parsed
        .actions
        .into_iter()
        .map(|a| PlannedAction {
            id: Uuid::new_v4(),
            action: a,
            dry_run_note: None,
        })
        .collect();

    let description = parsed
        .description
        .unwrap_or_else(|| format!("AI-generated plan: {prompt}"));

    Ok(Plan {
        id: Uuid::new_v4(),
        guild_id: structure.guild_id.clone(),
        description: Some(description),
        status: PlanStatus::Draft,
        actions,
        created_at: time::OffsetDateTime::now_utc(),
        updated_at: time::OffsetDateTime::now_utc(),
    })
}

#[derive(Debug, Deserialize)]
struct LlmPlanResponse {
    description: Option<String>,
    actions: Vec<ActionKind>,
}

fn build_system_prompt(s: &GuildStructure) -> String {
    // Build compact guild context
    let categories: Vec<String> = s
        .categories
        .iter()
        .map(|c| format!("  - id:{} name:\"{}\"", c.id, c.name))
        .collect();

    let channels: Vec<String> = s
        .channels
        .iter()
        .map(|ch| {
            let cat = ch
                .parent_id
                .as_deref()
                .map(|pid| {
                    s.categories
                        .iter()
                        .find(|c| c.id == pid)
                        .map(|c| format!("in:\"{}\"({})", c.name, pid))
                        .unwrap_or_else(|| format!("in:{pid}"))
                })
                .unwrap_or_else(|| "no-category".to_owned());
            format!(
                "  - id:{} name:\"{}\" type:{:?} {cat}",
                ch.id, ch.name, ch.channel_type
            )
        })
        .collect();

    let roles: Vec<String> = s
        .roles
        .iter()
        .filter(|r| !r.managed)
        .map(|r| {
            let bits = parse_permissions(&r.permissions);
            let mut named = Vec::new();
            if bits & permissions::ADMINISTRATOR != 0 { named.push("ADMINISTRATOR"); }
            if bits & permissions::MENTION_EVERYONE != 0 { named.push("MENTION_EVERYONE"); }
            if bits & (1 << 4) != 0 { named.push("MANAGE_CHANNELS"); }
            if bits & (1 << 5) != 0 { named.push("MANAGE_GUILD"); }
            if bits & (1 << 28) != 0 { named.push("MANAGE_ROLES"); }
            let named_str = if named.is_empty() { String::new() } else { format!(" [{}]", named.join(", ")) };
            // Pre-compute useful removals so the LLM doesn't have to do bit math
            let without_mention = bits & !permissions::MENTION_EVERYONE;
            let without_admin   = bits & !permissions::ADMINISTRATOR;
            format!(
                "  - id:{} name:\"{}\" perms_raw:{}{named_str} | without_MENTION_EVERYONE:{without_mention} | without_ADMINISTRATOR:{without_admin}",
                r.id, r.name, bits
            )
        })
        .collect();

    format!(
        r#"You are a Discord server administration assistant. Convert the user's natural language request into a JSON plan.

GUILD: "{guild_name}" (id:{guild_id})

CATEGORIES:
{categories}

CHANNELS:
{channels}

ROLES (non-managed):
{roles}

RESPOND WITH ONLY a JSON object in this exact format:
{{
  "description": "one-line summary of what this plan does",
  "actions": [ ...actions... ]
}}

Available action types (use "kind" field as discriminator):

move_channel:
  {{"kind":"move_channel","channel_id":"ID","channel_name":"name","old_category_id":null_or_"ID","new_category_id":"ID","new_category_name":"name"}}

create_category:
  {{"kind":"create_category","name":"name","position":null}}

create_text_channel:
  {{"kind":"create_text_channel","name":"name","category_id":"ID","topic":null,"position":null}}

create_voice_channel:
  {{"kind":"create_voice_channel","name":"name","category_id":"ID","position":null}}

rename_channel:
  {{"kind":"rename_channel","channel_id":"ID","old_name":"current","new_name":"new"}}

create_role:
  {{"kind":"create_role","name":"name","permissions":0,"color":0,"hoist":false,"mentionable":false}}

modify_role_permissions:
  {{"kind":"modify_role_permissions","role_id":"ID","role_name":"name","old_permissions":CURRENT_BITS,"new_permissions":NEW_BITS}}

update_topic:
  {{"kind":"update_topic","channel_id":"ID","old_topic":null,"new_topic":"text"}}

set_channel_permissions:
  {{"kind":"set_channel_permissions","channel_id":"ID","channel_name":"name","overwrite_id":"ROLE_OR_USER_ID","overwrite_name":"display name","overwrite_type":0,"allow":ALLOW_BITS,"deny":DENY_BITS}}
  overwrite_type: 0=role, 1=member. allow/deny are integer permission bits (0 = no change in that direction).
  Common deny bits: SEND_MESSAGES=2048, ADD_REACTIONS=64, CREATE_PUBLIC_THREADS=34359738368
  For @everyone: use overwrite_id = guild_id ("{guild_id}"), overwrite_name = "@everyone", overwrite_type = 0
  Example — make #reglas read-only for @everyone: {{"kind":"set_channel_permissions","channel_id":"CHANNEL_ID","channel_name":"reglas","overwrite_id":"{guild_id}","overwrite_name":"@everyone","overwrite_type":0,"allow":0,"deny":2048}}

RULES:
- Only use IDs that exist in the guild data above.
- For move_channel, old_category_id is the channel's current parent_id (null if it has none).
- For modify_role_permissions: use perms_raw as old_permissions. Use the pre-calculated "without_X" value as new_permissions — do NOT try to compute bit math yourself.
- For set_channel_permissions: NEVER use modify_role_permissions to restrict a single channel — always use set_channel_permissions with channel-specific overwrites.
- Do NOT invent IDs. If you need to reference a channel/category you're creating, create it first and use a placeholder only if absolutely necessary.
- Keep actions minimal and focused on the user's request.
- Return ONLY valid JSON — no markdown, no explanation outside the JSON object."#,
        guild_name = s.guild_name,
        guild_id = s.guild_id,
        categories = categories.join("\n"),
        channels = channels.join("\n"),
        roles = roles.join("\n"),
    )
}
