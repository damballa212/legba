use super::*;
use serde_json::Map;

pub(super) type Field = (&'static str, &'static str, &'static str);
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
pub(super) const VOICE: &[Field] = &[
    (
        "WHISPER_BASE_URL",
        "API de transcripción",
        "https://api.openai.com/v1",
    ),
    ("WHISPER_MODEL", "Modelo de transcripción", "ID del modelo"),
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
pub(super) fn fields(cfg: &Value, list: &[Field]) -> impl IntoView + use<> {
    let fields=list.iter().copied().map(|(name,label,hint)|{
        let private=secret(name);
        let known=private&&yes(&cfg[name]);
        let kind=if private{"password"}else if name=="RETENTION_DAYS"{"number"}else{"text"};
        let val=if private{String::new()}else{text(&cfg[name])};
        let edit=RwSignal::new(false);
        view!{
            <div class="fieldbox">
                {known.then(||view!{
                    <div class="flex between"><span>{label}<small class="status online">"Guardada"</small></span>
                        <button type="button" class="link" on:click=move |_|edit.update(|v|*v= !*v)>{move||if edit.get(){"Cancelar"}else{"Cambiar"}}</button>
                    </div>
                })}
                {move||(!known||edit.get()).then(||view!{
                    <label>{if known{"Nueva credencial"}else{label}}
                        <input name=name type=kind value=val.clone() min="1" max="365" required=name=="DATABASE_URL" autocomplete="off" spellcheck="false" placeholder=hint/>
                    </label>
                    {known.then(||view!{<label class="inline danger"><input type="checkbox" name=format!("clear-{name}")/>"Eliminar credencial guardada"</label>})}
                })}
            </div>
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
pub(super) fn changes(
    d: &web_sys::FormData,
    current: &Value,
    list: &[Field],
) -> Map<String, Value> {
    let mut patch = Map::new();
    for (key, _, _) in list {
        let v = field(d, key);
        if d.has(&format!("clear-{key}")) {
            patch.insert(key.to_string(), json!(""));
        } else if (secret(key) && !v.trim().is_empty())
            || (d.has(key) && !secret(key) && v != text(&current[*key]))
        {
            patch.insert(key.to_string(), json!(v));
        }
    }
    patch
}
pub fn page(p: Panel, title: &'static str, data: &Value) -> impl IntoView {
    let cfg = &data["settings"];
    let initial = title == "Inicio";
    let connections = title == "Conexiones";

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
    let current = cfg.clone();
    let save = move |e| {
        let d = form(e);
        let mut patch = changes(&d, &current, &list);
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
        <p>{if initial{"Empieza con una base de datos nueva. Puedes añadir los bots y la IA más tarde."}else if connections{"El bot se conecta a la plataforma. Vincula por separado los grupos o canales donde quieres traducir."}else{"Gestiona el acceso y la conservación de los datos."}}</p>
        <form on:submit=save>
            {(initial||general).then(||{
                let options=if initial&&!yes(&cfg["DATABASE_URL"]){vec![DB,DAYS]}else{vec![DAYS]};
                block("Datos y privacidad","De 1 a 365 días. La limpieza también se ejecuta con el historial desactivado. Haz una copia antes de actualizar.",cfg,&options)
            })}
            {(connections||initial).then(||view!{
                {BOTS.iter().enumerate().map(|(i,bot)|{
                    let tg=i==0;
                    let known=yes(&cfg[bot.0]);
                    let platform=if tg{"Telegram"}else{"Discord"};
                    view!{
                        <article class="pad">
                            <div class="flex">{chats::badge(tg)}<h2>{platform}</h2>{shell::bot_status(p,tg)}</div>
                            {(!known).then(||view!{<p>{if tg{"Crea el bot con /newbot en BotFather y pega el token."}else{"Crea el bot en el portal de Discord y activa Message Content Intent."}}</p>})}
                            {fields(cfg,&[*bot])}
                            {(!tg&&connections).then(||view!{<label class="inline"><input type="checkbox" name="gateway" checked=!known||cfg["DISCORD_GATEWAY_ENABLED"]!="false"/>"Conectar Discord cuando tenga token"</label>})}
                            {(tg&&yes(&cfg["webhook"])).then(||view!{<p>"Este servidor utiliza un webhook heredado. Consulta la guía de migración antes de cambiar el token."</p>})}
                            {known.then(||view!{<button type="button" class="link" on:click=move |_|p.act(json!({"op":"check","service":platform.to_lowercase()}))>"Comprobar token guardado →"</button>})}
                        </article>
                    }
                }).collect_view()}
            })}
            <div class="save"><button class="primary" disabled=move||p.busy.get()>{if initial{"Iniciar Quip"}else{"Guardar y reconectar"}}</button></div>
        </form>
        {connections.then(||view!{
            <div class="card pad"><h2>"Vincular conversaciones"</h2><p>"Una invitación privada por grupo o canal. Sin listas de administradores."</p><button on:click=move |_|p.modal()>"Generar invitación"</button></div>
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
