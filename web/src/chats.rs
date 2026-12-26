use super::*;

pub fn badge(telegram: bool) -> impl IntoView {
    let svg = if telegram {
        include_str!("art/telegram.svg")
    } else {
        include_str!("art/discord.svg")
    };
    view! {<span class="badge" aria-hidden="true" inner_html=svg></span>}
}
const EXAMPLES: [(&str, &str, &str); 10] = [
    ("es", "Español", "¿Jugamos?"),
    ("en", "Inglés", "Wanna play?"),
    ("pt", "Portugués", "Vamos jogar?"),
    ("ja", "Japonés", "遊ぼう？"),
    ("ru", "Ruso", "Сыграем?"),
    ("fr", "Francés", "On joue ?"),
    ("de", "Alemán", "Spielen wir?"),
    ("ky", "Kirguís", "Ойнойбузбу?"),
    ("zh", "Chino", "一起玩吗？"),
    ("ko", "Coreano", "같이 할래요?"),
];
fn phrase(code: &str) -> &'static str {
    EXAMPLES
        .iter()
        .find(|x| x.0 == code)
        .map_or("Elige un idioma", |e| e.2)
}
#[derive(Clone, Copy)]
struct Chat {
    p: Panel,
    row: StoredValue<Value>,
}
impl Chat {
    fn change(self, action: String) {
        let v = self.row.get_value();
        self.p
            .act(json!({"op":"change","version":v["version"],"scope":v["scope"],"action":action}));
    }
    fn toggle(
        self,
        title: &'static str,
        key: &'static str,
        field: &'static str,
        available: bool,
    ) -> impl IntoView {
        let on = yes(&self.row.get_value()[key]);
        let info = match key {
            "transcription" => "Convierte el audio en texto antes de traducirlo.",
            "speech" => "Lee la traducción en el idioma de destino.",
            "assistant" => "Activa el asistente cuando alguien mencione a Quip.",
            "history" => "Conserva mensajes durante el plazo de retención.",
            _ => "Comparte las preguntas con Tavily.",
        };
        view! {
            <button class="option" role="switch" aria-checked=on.to_string() disabled=move||(!on&&!available)||self.p.busy.get() on:click=move |_|self.change(format!("{field}:{}",if on{"off"}else{"on"}))>
                <span>{title}<small>{if available{info}else if key=="speech"{"Activa la transcripción y configura la síntesis en Proveedores."}else{"Configura este servicio en Proveedores."}}</small></span>
                <span class="toggle"></span>
            </button>
        }
    }
    fn select(
        self,
        title: &'static str,
        key: &'static str,
        options: Vec<(&'static str, &'static str)>,
    ) -> impl IntoView {
        let item = self.row.get_value();
        let current = if item[key].is_number() {
            item[key].to_string()
        } else {
            text(&item[key])
        };
        view! {<label>{title}<select on:change=move |e|self.change(format!("{key}:{}",event_target_value(&e)))>
            {options.into_iter().map(|(v,l)|view!{<option selected=v==current value=v>{l}</option>}).collect_view()}
        </select></label>}
    }
}
fn label(scope: &str) -> String {
    let id = scope.rsplit(':').next().unwrap_or_default();
    if scope.starts_with("discord:") {
        format!("#{id}")
    } else if let Some(group) = id.strip_prefix('-') {
        format!("Grupo {group}")
    } else {
        format!("Chat {id}")
    }
}
pub fn page(
    p: Panel,
    data: &Value,
    tab: RwSignal<usize>,
    selected: RwSignal<String>,
) -> impl IntoView {
    let cfg = StoredValue::new(data["settings"].clone());
    let links = data["links"].as_array().cloned().unwrap_or_default();
    let languages = StoredValue::new(data["languages"].clone());
    let rows = StoredValue::new(links);
    let current = Signal::derive(move || {
        let key = selected.get();
        rows.with_value(|list| {
            list.iter()
                .find(|v| v["scope"] == key)
                .or(list.first())
                .map(|v| text(&v["scope"]))
                .unwrap_or_default()
        })
    });
    view! {
        <div class="deskInner">
            <aside class="side">
                <h2 class="chatsTitle">"Conversaciones"</h2>
                {["Discord","Telegram"].into_iter().map(|platform|{
                    let tg=platform=="Telegram";
                    let list=rows.with_value(|list|list.iter().filter(|v|text(&v["scope"]).starts_with("telegram:")==tg).cloned().collect::<Vec<_>>());
                    let configured=yes(&cfg.get_value()[if tg{"TELEGRAM_BOT_TOKEN"}else{"DISCORD_BOT_TOKEN"}]);
                    (!list.is_empty()||configured).then(||view!{
                        <button class="group" on:click=move |_|p.navigate("Conexiones")>{badge(tg)}<span>{platform}{shell::bot_status(p,tg)}</span></button>
                        {list.into_iter().map(|v|{
                            let key=text(&v["scope"]);
                            let scope=key.clone();
                            let name=label(&key);
                            let pair=if v["a"].is_string(){format!("{} ⇄ {}",text(&v["a"]),text(&v["b"])).to_uppercase()}else{"Sin idiomas".into()};
                            let active=yes(&v["active"]);
                            view!{<button class="item" class:active=move||current.get()==scope on:click=move |_|{selected.set(key.clone());tab.set(0)}>
                                <span><strong>{name}</strong><small>{pair}</small></span>
                                <span class="wave" class:stopped=!active role="img" aria-label=if active{"Habilitada"}else{"En pausa"}><i></i><i></i><i></i><i></i></span>
                            </button>}
                        }).collect_view()}
                    })
                }).collect_view()}
                <button class="new" on:click=move |_|p.modal()>"＋ Vincular chat"</button>
                <div class="bottom">{if yes(&data["public"]){"Vinculación pública"}else{"Solo por invitación"}}</div>
            </aside>
            <div class="workspace">{move||{
                let scope=current.get();
                let row=rows.with_value(|list|list.iter().find(|v|v["scope"]==scope).cloned());
                if let Some(row)=row{
                    return card(Chat{p,row:StoredValue::new(row)},cfg,languages,tab).into_any()
                }
                let settings=cfg.get_value();
                let configured=yes(&settings["TELEGRAM_BOT_TOKEN"])||yes(&settings["DISCORD_BOT_TOKEN"]);
                view!{
                    <div class="context">"Chats"</div>
                    <h1>{if configured{"Vincula una conversación"}else{"Conecta tu bot"}}</h1>
                    <p>{if configured{"Aún no hay grupos o canales vinculados. Genera una invitación para el administrador del chat y actualiza la lista al terminar."}else{"Añade el token de Telegram o Discord para empezar."}}</p>
                    <button class="primary" on:click=move |_|if configured{p.modal()}else{p.navigate("Conexiones")}>{if configured{"Crear invitación →"}else{"Abrir conexiones →"}}</button>
                    <div class="proof welcome"><span class="mono">"Traducción de ejemplo"</span><h2>"¿Jugamos?"<div>"Wanna play?"</div></h2><div class="print-mini" aria-hidden="true" inner_html=TALK></div></div>
                }.into_any()
            }}</div>
        </div>
    }
}
fn card(
    chat: Chat,
    cfg: StoredValue<Value>,
    languages: StoredValue<Value>,
    tab: RwSignal<usize>,
) -> impl IntoView {
    let v = chat.row.get_value();
    let scope = text(&v["scope"]);
    let telegram = scope.starts_with("telegram:");

    let platform = if telegram { "Telegram" } else { "Discord" };
    let active = yes(&v["active"]);
    let has_pair = v["a"].is_string();
    let a = RwSignal::new(text(&v["a"]));
    let b = RwSignal::new(text(&v["b"]));
    let menu = move |name: &'static str, selected: RwSignal<String>| {
        let available = languages.get_value();
        view! {<label class="lang"><span class="mono">{move||selected.get()}</span><select aria-label=name prop:value=move||selected.get() on:change=move |e|selected.set(event_target_value(&e))>
            <option disabled value="">"Idioma"</option>
            {available.as_array().into_iter().flatten().map(|l|{
                let code=text(l);
                let name=EXAMPLES.iter().find(|e|e.0==code).map_or(code.as_str(),|e|e.1);
                view!{<option value=code.clone()>{name.to_owned()}</option>}
            }).collect_view()}
        </select></label>}
    };
    let cfg = cfg.get_value();
    let enabled = cfg["AI_ENABLED"] == "true";
    let old = (a.get_untracked(), b.get_untracked());
    view! {
        <div class="context">{platform}" / "{if yes(&v["public"]){"Público"}else{"Privado"}}" · "{shell::bot_status(chat.p,telegram)}</div>
        <div class="flex between">
            <h1>{label(&scope)}</h1>
            {has_pair.then(||view!{<button class="pause" class:on=active disabled=move||chat.p.busy.get() on:click=move |_|chat.change(if active{"pause"}else{"resume"}.into())>{if active{"Pausar"}else{"Activar"}}</button>})}
        </div>
        {(!enabled).then(||view!{<p>"La IA está desactivada. "<button class="link" on:click=move |_|chat.p.navigate("Proveedores")>"Configurar proveedor →"</button></p>})}
        <div class="pair">
            {menu("Primer idioma",a)}
            <button aria-label="Intercambiar idiomas" class="swap" on:click=move |_|{let x=a.get();a.set(b.get());b.set(x)}>
                <svg viewBox="0 0 32 24"><path d="M2 7H28l-6-6m8 16H4l6 6"/></svg>
            </button>
            {menu("Segundo idioma",b)}
        </div>
        <button class="primary apply" hidden=move||(a.get(),b.get())==old&&has_pair disabled=move||a.get()==b.get()||a.get().is_empty()||b.get().is_empty()
            on:click=move |_|if confirm("¿Activar el nuevo par y enviar mensajes al proveedor? En Discord se reemplazarán los idiomas adicionales."){chat.change(format!("pair:{}:{}",a.get(),b.get()))}>"Guardar y activar"</button>
        <div class="proof">
            <span class="mono">"Traducción de ejemplo"</span>
            <h2>{move||phrase(&a.get())}<div>{move||phrase(&b.get())}</div></h2>
            <div class="print-mini" aria-hidden="true" inner_html=TALK></div>
        </div>
        {has_pair.then(||advanced(chat,&cfg,&v,tab))}
        <div class="bar unlink"><small>{if telegram{"Configura los temas del grupo desde Telegram."}else{"Los cambios solo afectan a este canal."}}</small>
            <button class="danger" on:click=move |_|if confirm("¿Desvincular? Hará falta volver a autorizar. No se borrarán los datos anteriores."){chat.change("remove".into())}>"Desvincular"</button>
        </div>
    }
}
fn advanced(chat: Chat, cfg: &Value, v: &Value, tab: RwSignal<usize>) -> impl IntoView + use<> {
    let mut engines = vec![("auto", "Automático"), ("primary", "Solo principal")];
    if cfg["TRANSLATION_FALLBACK_MODEL"].is_string() {
        engines.push(("second", "Respaldo 1"));
    }
    if cfg["TRANSLATION_FALLBACK2_MODEL"].is_string() {
        engines.push(("third", "Respaldo 2"));
    }
    let days = text(&cfg["RETENTION_DAYS"]).parse().unwrap_or(7);
    let periods = [
        ("default", "Límite de la instancia"),
        ("1", "1 día"),
        ("3", "3 días"),
        ("7", "7 días"),
        ("30", "30 días"),
    ]
    .into_iter()
    .filter(|(d, _)| d.parse::<i32>().unwrap_or(0) <= days)
    .collect();
    view! {
        {shell::tabs(tab,&["General","Voz","Privacidad","Glosario"])}
        <div hidden=move||tab.get()!=0>
            {chat.toggle("Transcribir notas de voz","transcription","stt",yes(&cfg["stt"]))}
            {chat.toggle("Respuestas de voz","speech","tts",yes(&v["transcription"])&&yes(&cfg["tts"]))}
            {chat.toggle("Responder a menciones","assistant","assistant",true)}
            {chat.toggle("Búsqueda web","search","search",yes(&cfg["TAVILY_API_KEY"]))}
            <div class="fields">
                {chat.select("Proveedor","engine",engines)}
                {chat.select("Tono","tone",vec![("neutral","Neutral"),("venezuelan","Venezolano"),("kansai","Kansai"),("russian","Ruso")])}
            </div>
        </div>
        <div hidden=move||tab.get()!=1>
            <div class="fields">{chat.select("Voz de las respuestas","voice",vec![("auto","Automática"),("alloy","Alloy"),("nova","Nova"),("onyx","Onyx")])}</div>
            <p>"Activa las respuestas de voz en General. La síntesis usa el proveedor de audio de la instancia."</p>
        </div>
        <div hidden=move||tab.get()!=2>
            {chat.toggle("Guardar historial","history","history",true)}
            <div class="fields">{chat.select("Retención","days",periods)}</div>
            <p>"Reducir la retención puede borrar datos en la próxima limpieza."</p>
        </div>
        <div hidden=move||tab.get()!=3>
            <p>"Define cómo traducir un término entre dos idiomas."</p>
            {v["glossary"].as_array().into_iter().flatten().enumerate().map(|(i,t)|view!{
                <div class="line">{format!("{} · {} ⇄ {} · {}",text(&t["a"]),text(&t["left"]),text(&t["right"]),text(&t["b"]))}
                    <button on:click=move |_|chat.change(format!("term:remove {}",i+1))>"Quitar"</button>
                </div>
            }).collect_view()}
            <form class="flex add" on:submit=move |e|chat.change(format!("term:add {}",field(&form(e),"entry")))>
                <input aria-label="Término" name="entry" placeholder="es:casa = en:house" required/><button>"Añadir"</button>
            </form>
        </div>
    }
}
