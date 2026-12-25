//! Per-conversation translation preferences. Callers supply a scoped conversation key.
use super::{errors::AppResult, languages::lookup};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Neutral,
    Legacy,
    Venezuelan,
    Kansai,
    Russian,
}

impl Tone {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "neutral" | "neutro" => Self::Neutral,
            "legacy" | "heredado" => Self::Legacy,
            "venezuelan" | "venezolano" => Self::Venezuelan,
            "kansai" => Self::Kansai,
            "russian" | "ruso" => Self::Russian,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Legacy => "legacy",
            Self::Venezuelan => "venezuelan",
            Self::Kansai => "kansai",
            Self::Russian => "russian",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Entry {
    a: String,
    left: String,
    b: String,
    right: String,
}

impl Entry {
    fn parse(input: &str) -> Option<Self> {
        let (left, right) = input.split_once('=')?;
        let side = |s: &str| {
            let (code, term) = s.trim().split_once(':')?;
            let code = lookup(&code.trim().to_ascii_lowercase())?.code.to_owned();
            let term = term.trim();
            if !term.chars().any(char::is_alphanumeric)
                || term.chars().count() > 48
                || !term
                    .chars()
                    .all(|c| c.is_alphanumeric() || " -'’.".contains(c))
            {
                return None;
            }
            Some((code, term.to_owned()))
        };
        let (a, left) = side(left)?;
        let (b, right) = side(right)?;
        (a != b).then_some(Self { a, left, b, right })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub tone: Tone,
    glossary: Vec<Entry>,
}

impl Profile {
    pub fn new(tone: Tone) -> Self {
        Self {
            tone,
            ..Self::default()
        }
    }

    pub fn add_term(&mut self, input: &str) -> bool {
        let Some(entry) = Entry::parse(input) else {
            return false;
        };
        if self.glossary.len() >= 10
            || self.glossary.iter().any(|e| {
                (e.a == entry.a
                    && e.b == entry.b
                    && (e.left == entry.left || e.right == entry.right))
                    || (e.a == entry.b
                        && e.b == entry.a
                        && (e.left == entry.right || e.right == entry.left))
            })
        {
            return false;
        }
        self.glossary.push(entry);
        true
    }

    pub(crate) fn terms(&self, a: &str, b: &str) -> Option<String> {
        let entries: Vec<_> = self
            .glossary
            .iter()
            .filter(|e| (e.a == a && e.b == b) || (e.a == b && e.b == a))
            .collect();
        (!entries.is_empty()).then(|| serde_json::json!({"glossary":entries}).to_string())
    }
}

fn decode((tone, data): (String, String)) -> AppResult<Profile> {
    let mut profile = Profile::new(Tone::parse(&tone).unwrap_or_default());
    for e in serde_json::from_str::<Vec<Entry>>(&data)?
        .into_iter()
        .take(10)
    {
        profile.add_term(&format!("{}:{} = {}:{}", e.a, e.left, e.b, e.right));
    }
    Ok(profile)
}

const SELECT: &str =
    "SELECT tone, glossary::text FROM translation_profiles WHERE conversation_id = $1";

pub async fn load(pool: &PgPool, channel: &str) -> AppResult<Profile> {
    if channel.trim().is_empty() {
        return Ok(Profile::default());
    }
    let row = sqlx::query_as(SELECT)
        .bind(channel)
        .fetch_optional(pool)
        .await?;
    row.map(decode).transpose().map(Option::unwrap_or_default)
}

fn split(input: &str) -> (&str, &str) {
    let s = input.trim();
    s.split_once(char::is_whitespace)
        .map(|(word, rest)| (word, rest.trim()))
        .unwrap_or((s, ""))
}

pub async fn command(pool: &PgPool, channel: &str, is_admin: bool, rest: &str) -> Option<String> {
    let (name, args) = split(rest);
    let glossary = match name.to_ascii_lowercase().as_str() {
        "perfil" | "profile" => false,
        "glosario" | "glossary" => true,
        _ => return None,
    };
    if !is_admin {
        return Some("Solo administradores / Admins only".into());
    }
    if channel.trim().is_empty() {
        return Some("Sin conversación / Missing conversation".into());
    }
    Some(
        run(pool, channel, glossary, args)
            .await
            .unwrap_or_else(|_| "Error de preferencias / Preferences unavailable".into()),
    )
}

async fn run(pool: &PgPool, channel: &str, glossary: bool, args: &str) -> AppResult<String> {
    let (action, value) = split(args);
    let action = action.to_ascii_lowercase();
    if !glossary {
        let tone = match action.as_str() {
            "" | "show" | "ver" if value.is_empty() => load(pool, channel).await?.tone,
            _ => {
                let name = if matches!(action.as_str(), "set" | "usar") {
                    value.to_ascii_lowercase()
                } else {
                    args.to_ascii_lowercase()
                };
                let Some(tone) = Tone::parse(&name) else {
                    return Ok("Perfil / Profile: neutral | legacy | venezolano/venezuelan | kansai | ruso/russian".into());
                };
                sqlx::query("INSERT INTO translation_profiles (conversation_id,tone) VALUES ($1,$2) ON CONFLICT (conversation_id) DO UPDATE SET tone = EXCLUDED.tone")
                    .bind(channel).bind(tone.name()).execute(pool).await?;
                tone
            }
        };
        return Ok(format!("Perfil / Profile: {}", tone.name()));
    }

    if matches!(action.as_str(), "" | "list" | "listar") && value.is_empty() {
        let entries = load(pool, channel).await?.glossary;
        let mut reply = format!("Glosario / Glossary ({}/10)", entries.len());
        for (i, e) in entries.iter().enumerate() {
            reply.push_str(&format!(
                "\n{}. {}:{} = {}:{}",
                i + 1,
                e.a,
                e.left,
                e.b,
                e.right
            ));
        }
        return Ok(reply);
    }

    const HELP: &str = "Glosario / Glossary: agregar/add es:casa = en:house | quitar/remove 1 | limpiar/clear | listar/list";
    if !matches!(
        action.as_str(),
        "add" | "agregar" | "remove" | "quitar" | "clear" | "limpiar"
    ) {
        return Ok(HELP.into());
    }

    // Serialize edits so concurrent additions cannot overwrite one another.
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO translation_profiles (conversation_id) VALUES ($1) ON CONFLICT DO NOTHING",
    )
    .bind(channel)
    .execute(&mut *tx)
    .await?;
    let mut profile = decode(
        sqlx::query_as(&format!("{SELECT} FOR UPDATE"))
            .bind(channel)
            .fetch_one(&mut *tx)
            .await?,
    )?;
    match action.as_str() {
        "add" | "agregar" => {
            if !profile.add_term(value) {
                return Ok("Entrada inválida, repetida o sin espacio / Invalid entry, duplicate or full glossary (10)".into());
            }
        }
        "remove" | "quitar" => {
            let Some(i) = value
                .parse::<usize>()
                .ok()
                .filter(|i| (1..=profile.glossary.len()).contains(i))
            else {
                return Ok(HELP.into());
            };
            profile.glossary.remove(i - 1);
        }
        "clear" | "limpiar" if value.is_empty() => profile.glossary.clear(),
        _ => return Ok(HELP.into()),
    }
    sqlx::query(
        "UPDATE translation_profiles SET glossary = $2::text::jsonb WHERE conversation_id = $1",
    )
    .bind(channel)
    .bind(serde_json::to_string(&profile.glossary)?)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok("Glosario actualizado / Glossary updated".into())
}
