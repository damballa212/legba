use super::*;
use settings::{Field, fields};

const OPENAI: &str = "https://api.openai.com/v1";
const ROUTER: &str = "https://openrouter.ai/api/v1";
const PRIMARY: &[Field] = &[
    ("TRANSLATION_BASE_URL", "Proveedor", ""),
    ("TRANSLATION_MODEL", "Modelo", ""),
    ("TRANSLATION_API_KEY", "Clave de API", "Clave del proveedor"),
];
const BASE: &[Field] = &[
    ("AI_BASE_URL", "Proveedor base", ""),
    ("AI_MODEL", "Modelo base", ""),
    ("OPENAI_API_KEY", "Clave base", "Clave del proveedor"),
];
const FIRST: &[Field] = &[
    ("TRANSLATION_FALLBACK_BASE_URL", "Proveedor", ""),
    ("TRANSLATION_FALLBACK_MODEL", "Modelo", ""),
    (
        "TRANSLATION_FALLBACK_API_KEY",
        "Clave de API",
        "Clave del proveedor",
    ),
];
const SECOND: &[Field] = &[
    ("TRANSLATION_FALLBACK2_BASE_URL", "Proveedor", ""),
    ("TRANSLATION_FALLBACK2_MODEL", "Modelo", ""),
    (
        "TRANSLATION_FALLBACK2_API_KEY",
        "Clave de API",
        "Clave del proveedor",
    ),
];

fn service(url: &str) -> &'static str {
    match url.trim_end_matches('/') {
        OPENAI => "OpenAI",
        ROUTER => "OpenRouter",
        _ => "Personalizado",
    }
}
pub fn display(id: &str) -> String {
    let name = id.strip_prefix("openai/").unwrap_or(id);
    match name {
        "gpt-6.3-astra" => return "GPT-6.3 Astra".into(),
        "gpt-6.2-sol" => return "GPT-6.2 Sol".into(),
        "gpt-6.1-terra" => return "GPT-6.1 Terra".into(),
        "gpt-6-luna" => return "GPT-6 Luna".into(),
        "gpt-transcribe" => return "GPT-Transcribe".into(),
        "whisper-large-v3" => return "Whisper Large v3".into(),
        _ => {}
    }
    if let Some(model) = name.strip_prefix("gpt-") {
        let (version, variant) = model.split_once('-').unwrap_or((model, ""));
        return format!("GPT-{version} {}", variant.replace('-', " "))
            .trim()
            .to_owned();
    }
    id.split("/")
        .map(|s| {
            let mut cs = s.chars();
            cs.next()
                .map(|c| format!("{}{}", c.to_uppercase(), cs.as_str().replace('-', " ")))
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn url(cfg: &Value, keys: &[Field]) -> String {
    cfg[keys[0].0]
        .as_str()
        .or(cfg["AI_BASE_URL"].as_str())
        .unwrap_or(ROUTER)
        .to_owned()
}

fn editor(
    p: Panel,
    cfg: &Value,
    slot: &'static str,
    keys: &'static [Field],
) -> impl IntoView + use<> {
    let endpoint = keys[0].0;
    let model = keys[1].0;
    let primary = slot == "primary";
    let fallback = matches!(slot, "second" | "third");
    let original = url(cfg, keys);
    let saved = StoredValue::new(original.clone());
    let id = if primary
        && (cfg["AI_MODEL"].is_string() || cfg[model].is_string() || cfg["AI_ENABLED"] == "true")
    {
        text(&cfg["effective_model"])
    } else {
        text(&cfg[model])
    };
    let saved_model = StoredValue::new(id.clone());
    let initial = service(&original);
    let provider = RwSignal::new(initial.to_owned());
    let selected = RwSignal::new(id);
    let manual = RwSignal::new(false);
    let catalog = RwSignal::new(Vec::<String>::new());
    let search = RwSignal::new(String::new());
    let pending = RwSignal::new(false);
    let picker = NodeRef::<leptos::html::Select>::new();
    // Chromium can reset a native select while its options are being patched.
    // Synchronize after the render, including when only the filter changes.
    Effect::new(move |_| {
        catalog.track();
        search.track();
        provider.track();
        let id = if manual.get() {
            String::from("@manual")
        } else {
            selected.get()
        };
        if let Some(node) = picker.get() {
            node.set_value(&id);
        }
    });
    let custom = move || provider.get() == "Personalizado";
    let changed = move || provider.get() != initial;
    let choose = move |e| {
        let new = event_target_value(&e);
        let restore = new == initial;
        provider.set(new);
        selected.set(if restore {
            saved_model.get_value()
        } else {
            String::new()
        });
        manual.set(false);
        search.set(String::new());
        catalog.set(vec![]);
    };
    let fetch = move |_| {
        let target = if provider.get_untracked() == "OpenRouter" {
            "public"
        } else {
            slot
        };
        pending.set(true);
        p.notice.set(String::new());
        spawn_local(async move {
            let result = p.request(json!({"op":"catalog","slot":target})).await;
            if pending.try_set(false).is_some() {
                return;
            }
            match result {
                Ok(data) => catalog.set(
                    data["models"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(text)
                        .collect(),
                ),
                Err(err) => p.notice.set(err),
            }
        });
    };
    // Only submit explicit overrides. A URL or model inherited from the base
    // must stay inherited when saving an unrelated setting.
    let options = move || {
        let mut ids = catalog.get();
        if ids.is_empty() {
            // Shortcuts only. The selected model always comes from the
            // snapshot or the operator, never from the first suggestion.
            match provider.get().as_str() {
                "OpenAI" => ids.extend(
                    [
                        "gpt-6.3-astra",
                        "gpt-6.2-sol",
                        "gpt-6.1-terra",
                        "gpt-6-luna",
                        "gpt-5.4-mini",
                    ]
                    .map(str::to_owned),
                ),
                "OpenRouter" => ids.extend(
                    [
                        "openai/gpt-5.5",
                        "openai/gpt-5.4",
                        "openai/gpt-5.4-mini",
                        "openai/gpt-5.4-nano",
                    ]
                    .map(str::to_owned),
                ),
                _ => return vec![],
            }
        }
        let q = search.get().to_lowercase();
        let current = selected.get_untracked();
        ids.into_iter()
            .filter(|id| {
                *id != current
                    && (q.is_empty()
                        || id.to_lowercase().contains(&q)
                        || display(id).to_lowercase().contains(&q))
            })
            .collect::<Vec<_>>()
    };
    view! {
        <div class="fields route">
            <div><label>{keys[0].1}
                <select disabled=move||pending.get() on:change=choose>
                    {["OpenAI","OpenRouter","Personalizado"].into_iter().map(|s|view!{<option selected=s==initial value=s>{s}</option>}).collect_view()}
                </select>
            </label>
            {move||if custom(){view!{
                <label class="extra">"URL de la API"<input name=endpoint type="url" placeholder="https://…" value=if changed(){String::new()}else{saved.get_value()}/></label>
            }.into_any()}else{view!{
                <input type="hidden" name=endpoint disabled=!changed() value=if provider.get()=="OpenAI"{OPENAI}else{ROUTER}/>
            }.into_any()}}
            </div>
            <div>
                <label>{keys[1].1}
                    <select node_ref=picker name=move||(!manual.get() && selected.get()!=saved_model.get_value()).then_some(model) on:change=move|e|{
                        let v=event_target_value(&e);
                        manual.set(v=="@manual");
                        selected.set(if v=="@manual"{String::new()}else{v});
                    }>
                        {move||{
                            // Only the provider, catalog and filter rebuild the list.
                            // Moving an option on change invalidates the native selection.
                            let id=selected.get_untracked();
                            let other=manual.get_untracked();
                            let mut choices=options();
                            let original=saved_model.get_value();
                            if !changed() && !original.is_empty() && original!=id && !choices.contains(&original){
                                choices.insert(0,original)
                            }
                            if !id.is_empty(){choices.insert(0,id.clone())}
                            view!{
                                <option value="" disabled=primary selected=id.is_empty()&&!other>{if fallback{"Sin respaldo"}else{"Elegir modelo"}}</option>
                                {choices.into_iter().map(|v|view!{<option value=v.clone() title=v.clone() selected=v==id>{display(&v)}</option>}).collect_view()}
                                <option value="@manual" selected=other>"Otro modelo…"</option>
                            }
                        }}
                    </select>
                </label>
                {move||manual.get().then(||view!{<input class="extra" aria-label="Identificador del modelo" name=model spellcheck="false" placeholder="ID exacto del modelo"/>})}
            </div>
        </div>
        <div class="catalog">
            <button class="link" type="button" disabled=move||pending.get()||changed()&&provider.get()!="OpenRouter" on:click=fetch>
                {move||if pending.get(){"Consultando…"}else if changed()&&provider.get()!="OpenRouter"{"Guarda el proveedor para consultar su catálogo"}else{"Consultar catálogo ↓"}}
            </button>
            {move||(!catalog.get().is_empty()).then(||view!{
                <input type="search" aria-label="Buscar en el catálogo" placeholder="Filtrar el selector de modelos" on:input=move|e|search.set(event_target_value(&e))/>
                <small>{move||format!("{} opciones adicionales",options().len())}</small>
            })}
        </div>
        {move||{
            let id=selected.get();
            (primary && id.contains("gpt-6") && (id.contains("-astra") || id.contains("-sol"))).then(||view!{
                <p>"Este modelo requiere razonamiento. Si está desactivado, Quip usará Bajo."</p>
            })
        }}
        <div class="credential">{fields(cfg,&keys[2..])}</div>
        {(primary&&!yes(&cfg["TRANSLATION_API_KEY"])&&yes(&cfg["effective_key"])).then(||view!{<small>"Se usa la clave base para este destino."</small>})}
        <details><summary>"Detalles técnicos guardados"</summary>
            <code>{original}</code><code>{saved_model.get_value()}</code>
        </details>
    }
}

fn transcription(cfg: &Value) -> impl IntoView + use<> {
    let base = text(&cfg["WHISPER_BASE_URL"]);
    let id = text(&cfg["WHISPER_MODEL"]);
    let configured = !base.is_empty();
    let openai = service(&base) == "OpenAI" && id == "gpt-transcribe";
    let current = if configured { "saved" } else { "off" };
    let choice = RwSignal::new(current.to_owned());
    let saved = StoredValue::new(cfg.clone());
    let name = if id.is_empty() {
        "Modelo predeterminado".into()
    } else {
        display(&id)
    };
    view! {
        <div class="fields"><label>"Servicio de voz a texto"
            <select on:change=move|e|choice.set(event_target_value(&e))>
                {configured.then(||view!{<option value="saved" selected>{name}" · Guardado"</option>})}
                {(!openai).then(||view!{<option value="openai">"GPT-Transcribe · OpenAI"</option>})}
                <option value="custom">"Personalizado…"</option>
                <option value="off" selected=!configured>"Desactivado"</option>
            </select>
        </label></div>
        {move||match choice.get().as_str(){
            "custom"=>fields(&saved.get_value(),&settings::VOICE[..2]).into_any(),
            "openai"=>view!{
                <input type="hidden" name="WHISPER_BASE_URL" value=OPENAI/>
                <input type="hidden" name="WHISPER_MODEL" value="gpt-transcribe"/>
                <p>"Las notas de voz se enviarán a OpenAI. Cambia o elimina la clave anterior si pertenece a otro servicio."</p>
            }.into_any(),
            "off" if configured=>view!{<input type="hidden" name="WHISPER_BASE_URL" value=""/>}.into_any(),
            _=>().into_any(),
        }}
        {fields(cfg,&settings::VOICE[2..3])}
    }
}

pub fn page(p: Panel, cfg: &Value, tab: RwSignal<usize>) -> impl IntoView + use<> {
    let known = cfg["TRANSLATION_MODEL"].is_string() || cfg["AI_MODEL"].is_string();
    let enabled = cfg["AI_ENABLED"] == "true";
    let current = cfg.clone();
    let save = move |e| {
        let data = form(e);
        for (section, keys) in [(0, PRIMARY), (1, FIRST), (1, SECOND), (3, BASE)] {
            if data.has(keys[0].0) && field(&data, keys[0].0).trim().is_empty() {
                tab.set(section);
                p.notice
                    .set("Introduce la URL del proveedor personalizado.".into());
                return;
            }
        }
        if !data.has("inherit")
            && data.has("TRANSLATION_MODEL")
            && field(&data, "TRANSLATION_MODEL").trim().is_empty()
        {
            tab.set(0);
            p.notice
                .set("Selecciona el modelo que corresponde al proveedor.".into());
            return;
        }
        let list = [
            PRIMARY,
            BASE,
            FIRST,
            SECOND,
            settings::VOICE,
            &[("TRANSLATION_REASONING_EFFORT", "", "")],
        ]
        .concat();
        let mut patch = settings::changes(&data, &current, &list);
        if current["TRANSLATION_REASONING_EFFORT"].is_null()
            && field(&data, "TRANSLATION_REASONING_EFFORT") == "low"
        {
            patch.remove("TRANSLATION_REASONING_EFFORT");
        }
        if data.has("ai") != enabled {
            patch.insert("AI_ENABLED".into(), json!(data.has("ai").to_string()));
        }
        if data.has("inherit") {
            for (k, _, _) in PRIMARY {
                patch.insert(k.to_string(), json!(""));
            }
        }
        let value = |k: &str| {
            patch
                .get(k)
                .unwrap_or(&current[k])
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        if data.has("ai")
            && value("TRANSLATION_MODEL").is_empty()
            && value("AI_MODEL").is_empty()
            && (known || !enabled)
        {
            p.notice
                .set("Elige un modelo antes de activar las traducciones.".into());
            return;
        }
        if patch.is_empty() {
            p.notice.set("No hay cambios pendientes.".into());
            return;
        }
        if confirm(
            "¿Guardar y reconectar Quip? El proveedor elegido recibirá los textos y puede generar cargos.",
        ) {
            p.act(json!({"op":"save","fields":patch}));
        }
    };
    let name = if known || enabled {
        display(&text(&cfg["effective_model"]))
    } else {
        "Elige un modelo".into()
    };
    view! {
        <div class="context">"Proveedores / Traducción y respuestas"</div>
        <div class="bar"><h1>{name}</h1><span class="status" class:online=enabled>{if enabled{"IA activada"}else{"IA desactivada"}}</span></div>
        <p>{service(&url(cfg,PRIMARY))}{if cfg["TRANSLATION_MODEL"].is_string(){" · Modelo principal guardado"}else if known{" · Modelo heredado de la base"}else if enabled{" · Modelo por defecto del servidor"}else{" · Configura tu proveedor"}}</p>
        {shell::tabs(tab,&["Principal","Respaldos","Voz y búsqueda","Avanzado"])}
        <form on:submit=save novalidate>
            <section hidden=move||tab.get()!=0>
                {editor(p,cfg,"primary",PRIMARY)}
                <div class="line"><label>"Razonamiento"<select name="TRANSLATION_REASONING_EFFORT">
                    <option value="low" selected=cfg["TRANSLATION_REASONING_EFFORT"].is_null()||cfg["TRANSLATION_REASONING_EFFORT"]=="low">"Bajo"</option>
                    <option value="medium" selected=cfg["TRANSLATION_REASONING_EFFORT"]=="medium">"Medio"</option>
                    <option value="none" selected=cfg["TRANSLATION_REASONING_EFFORT"]=="none">"Desactivado"</option>
                </select></label></div>
                <label class="inline enable"><input type="checkbox" name="ai" checked=enabled/>"Activar traducciones y respuestas"</label>
                <p>"Consultar el catálogo no envía mensajes. Si cambias de proveedor, introduce su clave."</p>
            </section>
            <section hidden=move||tab.get()!=1>
                <p>"En modo automático se prueban en orden si falla el principal. Cada intento puede tener coste."</p>
                <h2>"Primer respaldo"</h2>{editor(p,cfg,"second",FIRST)}
                <h2>"Segundo respaldo"</h2>{editor(p,cfg,"third",SECOND)}
            </section>
            <section hidden=move||tab.get()!=2>
                <p>"Activa cada función en Chats. El audio necesita FFmpeg en el servidor."</p>
                <h2>"Transcripción"</h2>{transcription(cfg)}
                <h2>"Síntesis de voz"</h2>{fields(cfg,&settings::VOICE[3..8])}
                <h2>"Búsqueda"</h2>{fields(cfg,&settings::VOICE[8..])}
            </section>
            <section hidden=move||tab.get()!=3>
                <h2>"Valores base"</h2><p>"Se heredan por campo cuando el principal no tiene un valor propio. Los respaldos también pueden heredar esta URL y la clave del mismo origen."</p>
                {editor(p,cfg,"base",BASE)}
                <label class="inline"><input type="checkbox" name="inherit"/>"Borrar la URL, el modelo y la clave del principal y usar los valores base"</label>
            </section>
            <div class="save">
                <button class="primary" type="submit" disabled=move||p.busy.get()>"Guardar y reconectar"</button>
                <button type="button" on:click=move |_|p.act(json!({"op":"check","service":"provider"}))>"Verificar modelo guardado"</button>
            </div>
        </form>
    }
}
