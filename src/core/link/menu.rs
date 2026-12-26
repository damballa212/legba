use super::*;
use crate::core::languages::{LANGUAGES, lookup};
use sqlx::PgConnection;

pub struct Menu {
    pub unlinked: bool,
    pub text: String,
    pub rows: Vec<Vec<Button>>,
}
pub struct Button {
    pub label: String,
    pub action: String,
}

impl Menu {
    fn note(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            unlinked: false,
            rows: vec![],
        }
    }
    fn row(mut self, prefix: &str, buttons: &[(&str, &str)]) -> Self {
        self.rows.push(
            buttons
                .iter()
                .map(|(label, action)| Button {
                    label: label.to_string(),
                    action: format!("{prefix}{action}"),
                })
                .collect(),
        );
        self
    }
    fn back(self, prefix: &str) -> Self {
        self.row(prefix, &[("← Quip", "home")])
    }
}

fn languages(prefix: &str, first: Option<&str>) -> Menu {
    let mut page = Menu::note(match first {
        None => "1/2 · Elige el primer idioma".to_string(),
        Some(a) => format!("2/2 · {} ↔ ¿Qué otro idioma?", a.to_uppercase()),
    });
    let choices = LANGUAGES
        .iter()
        .filter(|lang| Some(lang.code) != first)
        .map(|lang| {
            let label = format!("{} {}", lang.flag, lang.code.to_uppercase());
            let action = match first {
                Some(a) => format!("confirm:{a}:{}", lang.code),
                None => format!("first:{}", lang.code),
            };
            Button {
                label,
                action: format!("{prefix}{action}"),
            }
        })
        .collect::<Vec<_>>();
    let mut row = Vec::new();
    for button in choices {
        row.push(button);
        if row.len() == 3 {
            page.rows.push(std::mem::take(&mut row));
        }
    }
    if !row.is_empty() {
        page.rows.push(row);
    }
    page.back(prefix)
}

fn unavailable() -> Menu {
    Menu::note("Este menú caducó. Abre /setup de nuevo.")
}

async fn pair(
    conn: &mut PgConnection,
    target: &Target,
) -> AppResult<Option<(String, String, bool)>> {
    Ok(match target {
        Target::Telegram(id) => sqlx::query_as(
            "SELECT lang_a,lang_b,translation_enabled FROM telegram_chat_config WHERE chat_id=$1",
        )
        .bind(id)
        .fetch_optional(conn)
        .await?,
        Target::Discord { guild, channel } => {
            sqlx::query_as(
                "SELECT lang_a,lang_b,translation_enabled
                 FROM discord_channel_config
                 WHERE guild_id=$1
                 AND channel_id=$2",
            )
            .bind(guild)
            .bind(channel)
            .fetch_optional(conn)
            .await?
        }
    })
}

fn on(value: bool) -> &'static str {
    if value { "Sí" } else { "No" }
}

async fn dashboard(
    conn: &mut PgConnection,
    target: &Target,
    key: &str,
    config: &AppConfig,
    link: &Link,
    prefix: &str,
) -> AppResult<Menu> {
    let Some((a, b, active)) = pair(conn, target).await? else {
        return Ok(Menu::note(
            "Quip · Vinculado. Elige dos idiomas para empezar. La traducción sigue apagada.",
        )
        .row(
            prefix,
            &[("Elegir idiomas", "languages"), ("Desvincular", "unlink")],
        ));
    };
    let assistant: Option<(bool, bool)> = sqlx::query_as(
        "SELECT assistant AND mentions,search FROM conversation_assistant WHERE channel_id=$1",
    )
    .bind(key)
    .fetch_optional(conn)
    .await?;
    let (assistant, search) = assistant.unwrap_or_default();
    let mut effective = config.clone();
    effective.select_engine(&link.engine);
    let status = if !active {
        "En pausa"
    } else if !effective.ai_enabled {
        "Falta configurar IA"
    } else {
        "Activa"
    };
    let toggle = if active {
        ("Pausar", "pause")
    } else {
        ("Activar", "resume")
    };
    let scope = if matches!(target, Target::Telegram(_)) {
        "Ajustes del chat · Asistente y glosario por tema"
    } else {
        "Ajustes de este canal"
    };
    let summary = format!(
        "Quip · {status}\n{scope}\n{} ↔ {}\nTranscripción · {}   Voz · {}\nAsistente · {}   Búsqueda · {}\nHistorial · {}   Retención · {} días",
        a.to_uppercase(),
        b.to_uppercase(),
        on(link.transcription),
        on(link.speech),
        on(assistant),
        on(search),
        on(link.history),
        link.days
            .unwrap_or(config.retention_days as i32)
            .min(config.retention_days as i32)
    );
    Ok(Menu::note(summary)
        .row(prefix, &[("Idiomas", "languages"), ("Voz", "audio")])
        .row(
            prefix,
            &[("Asistente", "assistant"), ("Glosario y tono", "profile")],
        )
        .row(
            prefix,
            &[("Privacidad", "privacy"), ("Proveedor", "models")],
        )
        .row(prefix, &[("Diagnóstico", "doctor"), toggle])
        .row(prefix, &[("Desvincular", "unlink")]))
}

fn doctor_page(prefix: &str, config: &AppConfig, link: &Link) -> Menu {
    let mut cfg = config.clone();
    cfg.select_engine(&link.engine);
    Menu::note(format!("Diagnóstico local · Vinculación activa\nIA configurada · {}\nTranscripción disponible · {}\nSíntesis disponible · {}\nBúsqueda configurada · {}\nEsta comprobación no envía mensajes a los proveedores ni verifica el saldo.",
                on(cfg.ai_enabled && cfg.translation_key().is_some()),on(config.whisper_credentials().is_some()),on(config.tts_credentials().is_some()),on(config.tavily_api_key.is_some()))).back(prefix)
}

fn audio_page(prefix: &str, config: &AppConfig, link: &Link) -> Menu {
    let mut page = Menu::note(
        "Las notas de voz se comparten con el servicio de transcripción. Las respuestas habladas también usan síntesis de voz.",
    );
    if config.whisper_credentials().is_some() {
        page = page.row(
            prefix,
            &[if link.transcription {
                ("Apagar transcripción", "stt:off")
            } else {
                ("Transcribir audio", "stt:on")
            }],
        );
        if link.transcription && config.tts_credentials().is_some() {
            page = page
                .row(
                    prefix,
                    &[if link.speech {
                        ("Apagar voz", "tts:off")
                    } else {
                        ("Responder con voz", "tts:on")
                    }],
                )
                .row(
                    prefix,
                    &[
                        ("Alloy", "voice:alloy"),
                        ("Nova", "voice:nova"),
                        ("Onyx", "voice:onyx"),
                    ],
                )
                .row(prefix, &[("Voz automática", "voice:auto")]);
        }
    } else {
        page.text
            .push_str("\nEl operador debe configurar la transcripción.")
    }
    page.back(prefix)
}

fn privacy_page(prefix: &str, config: &AppConfig, link: &Link) -> Menu {
    let mut page=Menu::note("El historial guarda texto y pistas de idioma. Apagarlo no borra datos anteriores. Los metadatos también caducan. Acortar la retención puede borrar datos en la siguiente limpieza.")
                .row(prefix,&[if link.history {("Apagar historial","history:off")}else{("Guardar historial","history:on")}]);
    let options = [
        ("1 día", "days:1", 1),
        ("3 días", "days:3", 3),
        ("7 días", "days:7", 7),
        ("30 días", "days:30", 30),
    ];
    let choices = options
        .iter()
        .filter(|(_, _, n)| *n < config.retention_days)
        .map(|(l, a, _)| (*l, *a))
        .collect::<Vec<_>>();
    if !choices.is_empty() {
        page = page.row(prefix, &choices);
    }
    page.row(
        prefix,
        &[(
            &format!("Límite de la instancia ({} d)", config.retention_days),
            "days:default",
        )],
    )
    .back(prefix)
}

fn assistant_page(prefix: &str, config: &AppConfig) -> Menu {
    let mut page = Menu::note(
        "El asistente responde a menciones. La búsqueda externa comparte las preguntas con Tavily.",
    )
    .row(
        prefix,
        &[
            ("Activar asistente", "assistant:on"),
            ("Apagar", "assistant:off"),
        ],
    );
    if config.tavily_api_key.is_some() {
        page = page.row(
            prefix,
            &[("Buscar en web", "search:on"), ("Sin web", "search:off")],
        );
    }
    page.back(prefix)
}

fn profile_page(prefix: &str) -> Menu {
    Menu::note("Glosario · !quip glosario listar\nAñadir · !quip glosario agregar es:casa = en:house\nQuitar · !quip glosario quitar 1\nElige el tono de esta conversación.")
            .row(prefix,&[("Neutral","tone:neutral"),("Venezolano","tone:venezuelan")])
            .row(prefix,&[("Kansai","tone:kansai"),("Ruso","tone:russian")]).back(prefix)
}

fn models_page(prefix: &str, config: &AppConfig, link: &Link) -> Menu {
    let mut page=Menu::note(format!("Perfil de proveedor · {}\nEl modo automático permite reintentos con los proveedores de respaldo configurados por el operador.",link.engine))
                .row(prefix,&[("Automático","engine:auto"),("Solo principal","engine:primary")]);
    if config.translation_fallback_model.is_some() {
        page = page.row(prefix, &[("Solo respaldo 1", "engine:second")]);
    }
    if config.translation_fallback2_model.is_some() {
        page = page.row(prefix, &[("Solo respaldo 2", "engine:third")]);
    }
    page.back(prefix)
}

async fn join(
    tx: &mut Transaction<'_, Postgres>,
    target: &Target,
    action: &str,
    code: Option<&str>,
) -> AppResult<Option<Menu>> {
    let public: bool = sqlx::query_scalar("SELECT public_join FROM quip_instance FOR SHARE")
        .fetch_one(&mut **tx)
        .await?;
    let scope = target.scope();
    let allowed = if let Some(code) = code {
        if action != "home" || code.len() != 32 {
            false
        } else {
            sqlx::query(
                "DELETE
                 FROM quip_invitations
                 WHERE platform=$1
                 AND digest=sha256(convert_to($2,'UTF8'))
                 AND expires_at>clock_timestamp()",
            )
            .bind(target.platform())
            .bind(code)
            .execute(&mut **tx)
            .await?
            .rows_affected()
                == 1
        }
    } else if public && action == "home" {
        return Ok(Some(Menu::note("Vincula Quip aquí y elige idiomas. Activar la traducción enviará mensajes al proveedor de IA de la instancia.").row("q:",&[("Vincular aquí","join")])));
    } else {
        public && action == "q:join"
    };
    if !allowed {
        return Ok(Some(Menu::note(
            "Se necesita una invitación válida del operador. Usa /setup con un código nuevo.",
        )));
    }
    let result = sqlx::query(
        "INSERT INTO quip_links(scope,public_join) VALUES($1,$2) ON CONFLICT DO NOTHING",
    )
    .bind(&scope)
    .bind(code.is_none())
    .execute(&mut **tx)
    .await?;
    if result.rows_affected() == 0 {
        return Ok(Some(unavailable()));
    }
    target.set_pair(tx, None, false).await?;
    Ok(None)
}

/// The adapter checks the actor against the live platform. Never take a
/// conversation ID, credentials or arbitrary provider address from a button.
pub async fn menu(
    pool: &PgPool,
    target: &Target,
    key: &str,
    config: &AppConfig,
    admin: bool,
    action: &str,
    code: Option<&str>,
) -> AppResult<Menu> {
    target.check(key)?;
    if !admin {
        return Ok(Menu::note(
            "Solo un administrador verificado puede configurar Quip aquí.",
        ));
    }
    let scope = target.scope();
    let mut tx = pool.begin().await?;
    let query = "SELECT * FROM quip_links WHERE scope=$1 FOR UPDATE";
    let existing = sqlx::query_as::<_, Link>(query)
        .bind(&scope)
        .fetch_optional(&mut *tx)
        .await?;
    let fresh = existing.is_none();
    let link = if let Some(link) = existing {
        link
    } else {
        if let Some(page) = join(&mut tx, target, action, code).await? {
            return Ok(page);
        }
        sqlx::query_as::<_, Link>(query)
            .bind(&scope)
            .fetch_one(&mut *tx)
            .await?
    };
    let prefix = format!("q:{}:", link.generation.simple());
    let op = if fresh || action == "home" {
        "home"
    } else if let Some(op) = action.strip_prefix(&prefix) {
        op
    } else {
        return Ok(unavailable());
    };
    let parts = op.split(':').collect::<Vec<_>>();
    let selected = match parts.as_slice() {
        ["home"] => None,
        ["languages"] => Some(languages(&prefix, None)),
        ["first", a] if lookup(a).is_some() => Some(languages(&prefix, Some(a))),
        ["confirm", a, b] if valid_pair(a, b) => {
            let warning = "El proveedor de IA recibirá los mensajes. Avisa a los participantes antes de activar.";
            Some(
                Menu::note(format!(
                    "¿Activar {} ↔ {}? {warning}",
                    a.to_uppercase(),
                    b.to_uppercase()
                ))
                .row(&prefix, &[("Activar traducción", &format!("pair:{a}:{b}"))])
                .back(&prefix),
            )
        }
        ["pair", a, b] if valid_pair(a, b) => {
            target.set_pair(&mut tx, Some((a, b)), true).await?;
            None
        }
        ["pause"] | ["resume"] => {
            if pair(&mut tx, target).await?.is_none() {
                return Ok(languages(&prefix, None));
            }
            target.set_pair(&mut tx, None, op == "resume").await?;
            None
        }
        ["unlink"] => {
            let warning = "¿Desvincular? Se detendrán las solicitudes nuevas. Los datos guardados no se borrarán de inmediato.";
            Some(
                Menu::note(warning)
                    .row(&prefix, &[("Sí, desvincular", "remove")])
                    .back(&prefix),
            )
        }
        ["remove"] => {
            target.set_pair(&mut tx, None, false).await?;
            sqlx::query("DELETE FROM quip_links WHERE scope=$1")
                .bind(&scope)
                .execute(&mut *tx)
                .await?;
            Some(Menu {
                unlinked: true,
                ..Menu::note("Quip desvinculado. Para volver, abre /setup.")
            })
        }
        ["doctor"] => Some(doctor_page(&prefix, config, &link)),
        ["audio"] => Some(audio_page(&prefix, config, &link)),
        ["privacy"] => Some(privacy_page(&prefix, config, &link)),
        ["assistant"] => Some(assistant_page(&prefix, config)),
        ["profile"] => Some(profile_page(&prefix)),
        ["models"] => Some(models_page(&prefix, config, &link)),
        [option, value] if update(&mut tx, &scope, key, config, &link, option, value).await? => {
            None
        }
        _ => Some(unavailable()),
    };
    let page = if let Some(page) = selected {
        page
    } else {
        let current = sqlx::query_as::<_, Link>(query)
            .bind(&scope)
            .fetch_one(&mut *tx)
            .await?;
        dashboard(&mut tx, target, key, config, &current, &prefix).await?
    };
    tx.commit().await?;
    Ok(page)
}

fn valid_pair(a: &str, b: &str) -> bool {
    a != b && lookup(a).is_some() && lookup(b).is_some()
}

async fn update(
    conn: &mut PgConnection,
    scope: &str,
    key: &str,
    cfg: &AppConfig,
    link: &Link,
    field: &str,
    value: &str,
) -> AppResult<bool> {
    match (field, value) {
        ("assistant", "on" | "off") => {
            sqlx::query("INSERT INTO conversation_assistant(channel_id,mentions,assistant) VALUES($1,$2,$2) ON CONFLICT(channel_id)
                 DO UPDATE
                 SET mentions=$2,assistant=$2")
                .bind(key).bind(value=="on").execute(conn).await?;
        }
        ("search", "on" | "off") if value == "off" || cfg.tavily_api_key.is_some() => {
            sqlx::query("INSERT INTO conversation_assistant(channel_id,search) VALUES($1,$2) ON CONFLICT(channel_id)
                 DO UPDATE
                 SET search=$2")
                .bind(key).bind(value=="on").execute(conn).await?;
        }
        ("tone", "neutral" | "venezuelan" | "russian" | "kansai") => {
            sqlx::query("INSERT INTO translation_profiles(conversation_id,tone) VALUES($1,$2) ON CONFLICT(conversation_id)
                 DO UPDATE
                 SET tone=$2")
                .bind(key).bind(value).execute(conn).await?;
        }
        ("history", "on" | "off") => {
            sqlx::query("UPDATE quip_links SET history=$2 WHERE scope=$1")
                .bind(scope)
                .bind(value == "on")
                .execute(conn)
                .await?;
        }
        ("stt", "on" | "off") if value == "off" || cfg.whisper_credentials().is_some() => {
            sqlx::query(
                "UPDATE quip_links SET transcription=$2,speech=speech AND $2 WHERE scope=$1",
            )
            .bind(scope)
            .bind(value == "on")
            .execute(conn)
            .await?;
        }
        ("tts", "on" | "off")
            if value == "off" || (link.transcription && cfg.tts_credentials().is_some()) =>
        {
            sqlx::query("UPDATE quip_links SET speech=$2 WHERE scope=$1")
                .bind(scope)
                .bind(value == "on")
                .execute(conn)
                .await?;
        }
        ("days", "1" | "3" | "7" | "30" | "default") => {
            let n = value.parse::<i32>().ok();
            if n.is_some_and(|n| n > cfg.retention_days as i32) {
                return Ok(false);
            }
            sqlx::query("UPDATE quip_links SET days=$2 WHERE scope=$1")
                .bind(scope)
                .bind(n)
                .execute(conn)
                .await?;
        }
        ("voice", "alloy" | "onyx" | "nova" | "auto") => {
            sqlx::query("UPDATE quip_links SET voice=nullif($2,'auto') WHERE scope=$1")
                .bind(scope)
                .bind(value)
                .execute(conn)
                .await?;
        }
        ("engine", "primary" | "auto" | "second" | "third") => {
            if (value == "second" && cfg.translation_fallback_model.is_none())
                || (value == "third" && cfg.translation_fallback2_model.is_none())
            {
                return Ok(false);
            }
            sqlx::query("UPDATE quip_links SET engine=$2 WHERE scope=$1")
                .bind(scope)
                .bind(value)
                .execute(conn)
                .await?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
