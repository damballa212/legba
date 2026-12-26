use super::*;
use serde_json::Map;

type Field = (&'static str, &'static str, &'static str);
const BOTS: &[Field] = &[
    (
        "TELEGRAM_BOT_TOKEN",
        "Token de Telegram",
        "BotFather · /newbot",
    ),
    (
        "DISCORD_BOT_TOKEN",
        "Token de Discord",
        "Developer Portal · Bot",
    ),
];
const PRIMARY: &[Field] = &[
    (
        "AI_BASE_URL",
        "URL de la API",
        "https://openrouter.ai/api/v1",
    ),
    ("AI_MODEL", "Modelo", "openai/gpt-4o-mini"),
    ("OPENAI_API_KEY", "Clave del proveedor", "Clave de la API"),
];
const TRANSLATION: &[Field] = &[
    (
        "TRANSLATION_BASE_URL",
        "API de traducción",
        "Heredar URL principal",
    ),
    (
        "TRANSLATION_MODEL",
        "Modelo de traducción",
        "Heredar modelo",
    ),
    (
        "TRANSLATION_API_KEY",
        "Clave de traducción",
        "Solo si es necesaria",
    ),
    ("TRANSLATION_REASONING_EFFORT", "Razonamiento", "low / none"),
];
const FALLBACK: &[Field] = &[
    (
        "TRANSLATION_FALLBACK_BASE_URL",
        "URL de respaldo",
        "https://…",
    ),
    (
        "TRANSLATION_FALLBACK_MODEL",
        "Modelo de respaldo",
        "ID del modelo",
    ),
    (
        "TRANSLATION_FALLBACK_API_KEY",
        "Clave del respaldo",
        "Clave de la API",
    ),
    (
        "TRANSLATION_FALLBACK2_BASE_URL",
        "Segunda URL de respaldo",
        "https://…",
    ),
    (
        "TRANSLATION_FALLBACK2_MODEL",
        "Segundo modelo",
        "ID del modelo",
    ),
    (
        "TRANSLATION_FALLBACK2_API_KEY",
        "Segunda clave",
        "Clave de la API",
    ),
];
const VOICE: &[Field] = &[
    (
        "WHISPER_BASE_URL",
        "API de transcripción",
        "https://api.openai.com/v1",
    ),
    ("WHISPER_MODEL", "Modelo de transcripción", "whisper-1"),
    (
        "WHISPER_API_KEY",
        "Clave de transcripción",
        "Clave de la API",
    ),
    (
        "TTS_BASE_URL",
        "API de síntesis",
        "https://api.openai.com/v1",
    ),
    ("TTS_MODEL", "Modelo de síntesis", "tts-1"),
    ("TTS_API_KEY", "Clave de síntesis", "Clave de la API"),
    ("TTS_VOICE", "Voz predeterminada", "Automática"),
    ("TTS_VOICES", "Voces por idioma", "es=nova,en=alloy"),
    ("TAVILY_API_KEY", "Búsqueda con Tavily", "Clave de Tavily"),
];
const DB: Field = (
    "DATABASE_URL",
    "PostgreSQL",
    "postgresql://usuario:clave@host/base",
);
const DAYS: Field = ("RETENTION_DAYS", "Retención máxima en días", "7");
fn secret(k: &str) -> bool {
    k.ends_with("_KEY") || k.ends_with("_TOKEN") || k == "DATABASE_URL"
}
fn fields(cfg: &Value, list: &[Field]) -> impl IntoView + use<> {
    let fields=list.iter().copied().map(|(name,label,hint)|{
        let private=secret(name);
        let known=private&&yes(&cfg[name]);
        let kind=if private{"password"}else if name=="RETENTION_DAYS"{"number"}else{"text"};
        let val=if private{String::new()}else{text(&cfg[name])};
        view!{
            <div><label>{label}
                <input name=name type=kind value=val min="1" max="365" required=name=="DATABASE_URL" autocomplete="off" spellcheck="false" placeholder=if known{"••••••••   Guardada"}else{hint}/>
            </label>
            {known.then(||view!{<label class="inline"><input type="checkbox" name=format!("clear-{name}")/>"Eliminar credencial"</label>})}</div>
        }
    }).collect_view();
    view! {<div class="fields">{fields}</div>}
}
fn block(
    title: &'static str,
    info: &'static str,
    cfg: &Value,
    options: &[Field],
) -> impl IntoView + use<> {
    view! {<article class="pad card"><h2>{title}</h2><p>{info}</p>{fields(cfg,options)}</article>}
}
pub fn page(p: Panel, title: &'static str, data: &Value) -> impl IntoView {
    let cfg = &data["settings"];
    let initial = title == "Inicio";
    let connections = title == "Conexiones";
    let providers = title == "Proveedores";
    let general = title == "Ajustes";
    let public = yes(&data["public"]);
    let mut list = Vec::new();
    if initial && !yes(&cfg["DATABASE_URL"]) {
        list.push(DB)
    }
    if initial || general {
        list.push(DAYS)
    }
    if initial || connections {
        list.extend_from_slice(BOTS)
    }
    if initial || providers {
        list.extend_from_slice(PRIMARY)
    }
    if providers {
        list.extend_from_slice(TRANSLATION);
        list.extend_from_slice(FALLBACK);
        list.extend_from_slice(VOICE)
    }
    let current = cfg.clone();
    let save = move |e| {
        let d = form(e);
        let mut patch = Map::new();
        for (key, _, _) in &list {
            let v = field(&d, key);
            if d.has(&format!("clear-{key}")) {
                patch.insert(key.to_string(), json!(""));
            } else if (secret(key) && !v.trim().is_empty())
                || (!secret(key) && v != text(&current[*key]))
            {
                patch.insert(key.to_string(), json!(v));
            }
        }
        if initial || providers && d.has("ai") != (current["AI_ENABLED"] == "true") {
            patch.insert("AI_ENABLED".into(), json!(d.has("ai").to_string()));
        }
        if connections
            && (patch.contains_key("DISCORD_BOT_TOKEN")
                || yes(&current["DISCORD_BOT_TOKEN"])
                    && d.has("gateway") != (current["DISCORD_GATEWAY_ENABLED"] != "false"))
        {
            let gateway = d.has("gateway") && !d.has("clear-DISCORD_BOT_TOKEN");
            patch.insert("DISCORD_GATEWAY_ENABLED".into(), json!(gateway.to_string()));
        }
        if patch.is_empty() && !initial {
            p.notice.set("No hay cambios pendientes.".into());
            return;
        }
        if confirm(if initial {
            "¿Iniciar Quip? Se aplicarán migraciones y la limpieza de datos vencidos. Usa una base nueva o una copia verificada."
        } else {
            "¿Guardar y reconectar el servicio? Los trabajos en curso pueden interrumpirse. Acortar la retención eliminará registros vencidos."
        }) {
            p.act(json!({"op":"save","fields":patch}));
        }
    };
    view! {
        <h1>{if initial{"Prepara tu instancia"}else{title}}</h1>
        <p>{if initial{"Empieza con una base de datos nueva. Puedes añadir los bots y la IA más tarde."}else{"Los campos secretos vacíos conservan la clave guardada. Las credenciales se aplican al reconectar."}}</p>
        <form on:submit=save>
            {(initial||general).then(||{
                let options=if initial&&!yes(&cfg["DATABASE_URL"]){vec![DB,DAYS]}else{vec![DAYS]};
                block("Datos y privacidad","De 1 a 365 días. La limpieza también se ejecuta con el historial desactivado. Haz una copia antes de actualizar.",cfg,&options)
            })}
            {(connections||initial).then(||view!{
                <article class="card pad"><h2>"Plataformas"</h2><p>"Usa un bot de BotFather o activa Message Content Intent en Discord. El token se comprueba con la plataforma al guardar."</p>
                    {fields(cfg,BOTS)}
                    {connections.then(||view!{<label class="inline"><input type="checkbox" name="gateway" checked=!yes(&cfg["DISCORD_BOT_TOKEN"])||cfg["DISCORD_GATEWAY_ENABLED"]!="false"/>"Conectar Discord cuando tenga token"</label>})}
                    {yes(&cfg["webhook"]).then(||view!{<p>"Este servidor utiliza un webhook heredado. Consulta la guía de migración antes de cambiar el token."</p>})}
                </article>
            })}
            {(providers||initial).then(||view!{
                <article class="card pad"><h2>"Proveedor principal"</h2><p>"API compatible con OpenAI. El envío de texto puede generar cargos. Al cambiar de destino, vuelve a introducir su clave."</p>
                    {fields(cfg,PRIMARY)}
                    <label class="inline"><input type="checkbox" name="ai" checked=cfg["AI_ENABLED"]=="true"/>"Activar traducciones y respuestas de IA"</label>
                </article>
            })}
            {providers.then(||view!{
                {block("Traducción dedicada","Opcional. El modelo principal se usa cuando dejas estos campos vacíos.",cfg,TRANSLATION)}
                {block("Proveedores de respaldo","Se probarán en orden si falla la traducción. Cada intento puede tener coste.",cfg,FALLBACK)}
                {block("Voz y búsqueda","Configura los servicios y actívalos por conversación. El audio necesita FFmpeg en el servidor.",cfg,VOICE)}
            })}
            <div class="save"><button class="primary" disabled=move||p.busy.get()>{if initial{"Iniciar Quip"}else{"Guardar y reconectar"}}</button></div>
        </form>
        {connections.then(||view!{
            <div class="card pad"><h2>"Vincular conversaciones"</h2><p>"Una invitación privada por grupo o canal. Sin listas de administradores."</p><button on:click=move |_|p.modal()>"Generar invitación"</button></div>
        })}
        {(connections||providers).then(||view!{
            <div class="card pad"><h2>"Diagnóstico"</h2><p>"Consulta la plataforma con los ajustes guardados. No envía mensajes."</p><div class="flex wrap">
                {(if connections{vec![("Telegram","telegram"),("Discord","discord")]}else{vec![("Catálogo de modelos","provider")]}).into_iter().map(|(label,key)|view!{<button on:click=move |_|p.act(json!({"op":"check","service":key}))>{label}</button>}).collect_view()}
            </div></div>
        })}
        {general.then(||view!{
            <article class="card pad"><h2>"Acceso a la instancia"</h2>
                <p>{if public{"Cualquier administrador puede vincular grupos. Los usuarios de Telegram pueden vincular chats privados."}else{"Solo los administradores con una invitación pueden vincular conversaciones."}}</p>
                <button on:click=move |_|if confirm(if public{"Se revocarán los enlaces de inscripción pública. ¿Continuar?"}else{"Cualquier grupo podría usar tus créditos. ¿Activar la inscripción pública?"}){p.act(json!({"op":"mode","public":!public}))}>{if public{"Hacer privada"}else{"Permitir vinculación pública"}}</button>
            </article>
            <article class="card pad"><h2>"Proceso del bot"</h2><p>"Si el servicio se detuvo, revisa las credenciales y vuelve a conectarlo."</p><button on:click=move |_|if confirm("¿Reconectar el bot ahora?"){p.act(json!({"op":"restart"}))}>"Reconectar"</button></article>
        })}
    }
}
