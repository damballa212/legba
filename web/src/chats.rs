use super::*;

pub fn badge(telegram: bool) -> impl IntoView {
    let glyph = if telegram {
        "M2 11 22 3 18 21 11 16 18 7 8 14Z"
    } else {
        "M6 5 9 4l1 1.7h4L15 4l3 1q4 5 4 12l-5 2.5-1.6-2 2.5-1.4q-6 2.1-12 0L8.5 17.5l-1.6 2L2 17Q2 10 6 5M7 12a1.5 2 0 1 0 3 0 1.5 2 0 1 0-3 0M14 12a1.5 2 0 1 0 3 0 1.5 2 0 1 0-3 0"
    };
    view! {<div class="badge" class:telegram=telegram><svg viewBox="0 0 24 24"><path fill="white" fill-rule="evenodd" d=glyph/></svg></div>}
}
const EXAMPLES: [(&str, &str, &str); 10] = [
    ("es", "Español", "¿Jugamos mañana a las ocho?"),
    ("en", "Inglés", "Shall we play tomorrow at eight?"),
    ("pt", "Portugués", "Vamos jogar amanhã às oito?"),
    ("ja", "Japonés", "明日8時に遊ばない？"),
    ("ru", "Ruso", "Сыграем завтра в восемь?"),
    ("fr", "Francés", "On joue demain à huit heures ?"),
    ("de", "Alemán", "Spielen wir morgen um acht?"),
    ("ky", "Kirguís", "Эртең саат сегизде ойнойбузбу?"),
    ("zh", "Chino", "明天八点一起玩吗？"),
    ("ko", "Coreano", "내일 여덟 시에 같이 놀까요?"),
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
        view! {<div class="line"><div>{title}{(!available).then(||view!{<small>"Revisa los requisitos de voz o del proveedor"</small>})}</div>
            <button aria-label=title role="switch" aria-checked=on.to_string() class="switch" class:on=on disabled=move||(!on&&!available)||self.p.busy.get() on:click=move |_|self.change(format!("{field}:{}",if on{"off"}else{"on"}))></button>
        </div>}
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
pub fn page(
    p: Panel,
    data: &Value,
    filter: RwSignal<usize>,
    expanded: RwSignal<Option<String>>,
) -> impl IntoView {
    let cfg = StoredValue::new(data["settings"].clone());
    let links = data["links"].as_array().cloned().unwrap_or_default();
    let count = links.len();
    let languages = StoredValue::new(data["languages"].clone());
    view! {
        <div class="bar"><div><h1>"Conversaciones"</h1><p>"Elige dónde traduce Quip y cómo responde."</p></div><button class="primary" on:click=move |_|p.modal()>"＋ Vincular chat"</button></div>
        <div class="tabs">{[format!("Todas · {count}"),"Discord".into(),"Telegram".into()].into_iter().enumerate().map(|(i,l)|view!{
            <button class:selected=move ||filter.get()==i on:click=move |_|{expanded.set(None);filter.set(i)}>{l}</button>
        }).collect_view()}</div>
        {move||{
            let i=filter.get();
            let rows=links.iter().filter(|v|i==0||text(&v["scope"]).starts_with(if i==1{"discord:"}else{"telegram:"})).cloned().collect::<Vec<_>>();
            if rows.is_empty(){return view!{
                <div class="empty card">{mark()}<h2>"Vincula tu primera conversación"</h2><p>"Elige un grupo de Telegram o un canal de Discord. Su administrador confirmará los idiomas desde /setup."</p>
                <button on:click=move |_|p.modal()>"Elegir plataforma →"</button></div>
            }.into_any()}
            rows.into_iter().enumerate().map(|(index,row)|card(Chat{p,row:StoredValue::new(row)},index==0,cfg,languages,expanded)).collect_view().into_any()
        }}
    }
}
fn card(
    chat: Chat,
    first: bool,
    cfg: StoredValue<Value>,
    languages: StoredValue<Value>,
    expanded: RwSignal<Option<String>>,
) -> impl IntoView {
    let v = chat.row.get_value();
    let scope = text(&v["scope"]);
    let telegram = scope.starts_with("telegram:");
    let id = scope.rsplit(':').next().unwrap_or_default().to_owned();
    let platform = if telegram { "Telegram" } else { "Discord" };
    let active = yes(&v["active"]);
    let has_pair = v["a"].is_string();
    let a = RwSignal::new(text(&v["a"]));
    let b = RwSignal::new(text(&v["b"]));
    let menu = move |name: &'static str, selected: RwSignal<String>| {
        let available = languages.get_value();
        view! {<select aria-label=name prop:value=move||selected.get() on:change=move |e|selected.set(event_target_value(&e))>
            <option disabled value="">"Idioma"</option>
            {available.as_array().into_iter().flatten().map(|l|{
                let code=text(l);
                let name=EXAMPLES.iter().find(|e|e.0==code).map_or(code.as_str(),|e|e.1);
                view!{<option value=code.clone()>{name.to_owned()}</option>}
            }).collect_view()}
        </select>}
    };
    let label = if telegram {
        format!("Chat {id}")
    } else {
        format!("# {id}")
    };
    let cfg = cfg.get_value();
    let enabled = cfg["AI_ENABLED"] == "true";
    let status = if !active {
        "En pausa"
    } else if !enabled {
        "IA desactivada"
    } else {
        "Activada"
    };
    let expand =
        Signal::derive(move || expanded.with(|key| key.as_ref().map_or(first, |k| k == &scope)));
    let toggle = move |_| {
        expanded.set(Some(if expand.get_untracked() {
            String::new()
        } else {
            text(&chat.row.get_value()["scope"])
        }))
    };
    let old = (a.get_untracked(), b.get_untracked());
    view! {
        <article class="card">
            <div class="top flex">{badge(telegram)}
                <button class="flat title" on:click=toggle><h2>{label}</h2><small>{platform}{if yes(&v["public"]){" · Público"}else{" · Privado"}}</small></button>
                <span class="live right" class:paused=!active||!enabled>{status}</span>
                {has_pair.then(||view!{<button on:click=move |_|chat.change(if active{"pause"}else{"resume"}.into())>{if active{"Pausar"}else{"Activar"}}</button>})}
                <button aria-label="Mostrar u ocultar conversación" class="flat" on:click=toggle>{move||if expand.get(){"−"}else{"＋"}}</button>
            </div>
            <div hidden=move||!expand.get()>
                <div class="grid">
                    <div class="pad"><h3>"Idiomas"</h3>
                        <div class="langs">{menu("Primer idioma",a)}
                            <button aria-label="Intercambiar" class="flat" on:click=move |_|{let x=a.get();a.set(b.get());b.set(x)}>"⇄"</button>
                            {menu("Segundo idioma",b)}
                        </div>
                        <button class="primary full" hidden=move||(a.get(),b.get())==old&&has_pair disabled=move||a.get()==b.get()||a.get().is_empty()||b.get().is_empty()
                            on:click=move |_|if confirm("¿Activar el nuevo par y enviar mensajes al proveedor? En Discord se reemplazarán los idiomas adicionales."){chat.change(format!("pair:{}:{}",a.get(),b.get()))}>"Guardar y activar"</button>
                        {has_pair.then(||view!{
                            {chat.toggle("Transcribir notas de voz","transcription","stt",yes(&cfg["stt"]))}
                            {chat.toggle("Respuestas de voz","speech","tts",yes(&v["transcription"])&&yes(&cfg["tts"]))}
                            {chat.toggle("Guardar historial","history","history",true)}
                            {chat.toggle("Asistente por menciones","assistant","assistant",true)}
                        })}
                    </div>
                    <div class="pad preview">
                        <div class="bar"><h3>"Vista previa"</h3><small>{move||format!("{} ⇄ {}",a.get().to_uppercase(),b.get().to_uppercase())}</small></div>
                        <div class="person"><div class="avatar">"A"</div><div><b>"Ana"</b><div class="bubble">{move||phrase(&a.get())}</div></div></div>
                        <div class="person">{mark()}<div><b>"Quip"</b><span class="mini">"BOT"</span><div class="bubble bot">{move||phrase(&b.get())}</div></div></div>
                        <small>"Ejemplo local · No usa créditos ni mensajes reales"</small>
                    </div>
                </div>
                {has_pair.then(||advanced(chat,&cfg,&v))}
                <div class="bottom bar"><small>{if telegram{"Asistente y glosario del chat general. Configura los temas desde Telegram."}else{"Los cambios solo afectan a este canal."}}</small>
                    <button class="danger" on:click=move |_|if confirm("¿Desvincular? Hará falta volver a autorizar. No se borrarán los datos anteriores."){chat.change("remove".into())}>"Desvincular"</button>
                </div>
            </div>
        </article>
    }
}
fn advanced(chat: Chat, cfg: &Value, v: &Value) -> impl IntoView + use<> {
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
        <details><summary>"Proveedor, privacidad y glosario"</summary>
            <div class="fields">
                {chat.select("Proveedor","engine",engines)}
                {chat.select("Voz","voice",vec![("auto","Automática"),("alloy","Alloy"),("nova","Nova"),("onyx","Onyx")])}
                {chat.select("Retención","days",periods)}
                {chat.select("Tono","tone",vec![("neutral","Neutral"),("venezuelan","Venezolano"),("kansai","Kansai"),("russian","Ruso")])}
            </div>
            <p>"Reducir la retención puede borrar datos en la próxima limpieza. La búsqueda comparte preguntas con Tavily."</p>
            {chat.toggle("Búsqueda web","search","search",yes(&cfg["TAVILY_API_KEY"]))}
            <h3>"Glosario"</h3>
            {v["glossary"].as_array().into_iter().flatten().enumerate().map(|(i,t)|view!{
                <div class="line">{format!("{} · {} ⇄ {} · {}",text(&t["a"]),text(&t["left"]),text(&t["right"]),text(&t["b"]))}
                    <button on:click=move |_|chat.change(format!("term:remove {}",i+1))>"Quitar"</button>
                </div>
            }).collect_view()}
            <form class="flex add" on:submit=move |e|chat.change(format!("term:add {}",field(&form(e),"entry")))>
                <input aria-label="Término" name="entry" placeholder="es:casa = en:house" required/><button>"Añadir"</button>
            </form>
        </details>
    }
}
