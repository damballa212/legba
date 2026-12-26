use gloo_net::http::Request;
use leptos::{prelude::*, task::spawn_local};
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, prelude::wasm_bindgen};
mod chats;
mod providers;
mod settings;
mod shell;
type Data = RwSignal<Value>;

#[derive(Clone, Copy)]
struct Panel {
    token: RwSignal<String>,
    data: Data,
    live: Data,
    notice: RwSignal<String>,
    busy: RwSignal<bool>,
    page: RwSignal<&'static str>,
    dialog: Data,
    registered: RwSignal<Option<bool>>,
}
fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}
fn yes(v: &Value) -> bool {
    v.as_bool().unwrap_or(false)
}
fn confirm(s: &str) -> bool {
    window().confirm_with_message(s).unwrap_or(false)
}
fn field(form: &web_sys::FormData, key: &str) -> String {
    form.get(key).as_string().unwrap_or_default()
}
fn form(ev: web_sys::SubmitEvent) -> web_sys::FormData {
    ev.prevent_default();
    let target = ev
        .target()
        .unwrap()
        .unchecked_into::<web_sys::HtmlFormElement>();
    web_sys::FormData::new_with_form(&target).unwrap()
}
fn mark() -> impl IntoView {
    view! {<span class="logo" role="img" aria-label="Quip" inner_html=include_str!("art/word.svg")></span>}
}
const TALK: &str = include_str!("art/talk.svg");

impl Panel {
    fn navigate(self, page: &'static str) {
        self.dialog.set(Value::Null);
        self.notice.set(String::new());
        self.page.set(page);
    }
    async fn request(self, body: Value) -> Result<Value, String> {
        let fail = |_| "No se pudo conectar con Quip.".to_string();
        let req = Request::post("/api")
            .header("X-Quip", "panel")
            .header(
                "Authorization",
                &format!("Bearer {}", self.token.get_untracked()),
            )
            .json(&body)
            .map_err(fail)?;
        let res = req.send().await.map_err(fail)?;
        if res.status() == 401 {
            self.clear();
        }
        let data: Value = res.json().await.map_err(fail)?;
        if !res.ok() {
            return Err(text(&data["error"]));
        }
        Ok(data)
    }
    fn clear(self) {
        self.token.set(String::new());
        self.dialog.set(Value::Null);
        self.live.set(Value::Null);
        self.data.set(Value::Null);
    }
    async fn execute(self, body: Value) -> Result<(), String> {
        let op = text(&body["op"]);
        let result = self.request(body).await?;
        match op.as_str() {
            "logout" => {
                self.clear();
                return Ok(());
            }
            "login" => {
                self.token.set(text(&result["session"]));
                self.registered.set(Some(true));
                self.navigate("Chats");
            }
            "invite" => {
                self.dialog.set(result);
                return Ok(());
            }
            "check" => {
                self.notice.set(text(&result["notice"]));
                return Ok(());
            }
            "snapshot" => {
                self.live.set(result["status"].clone());
                self.data.set(result);
                return Ok(());
            }
            _ => {
                self.notice.set(text(&result["notice"]));
            }
        }
        let snapshot = self.request(json!({"op":"snapshot"})).await?;
        self.live.set(snapshot["status"].clone());
        self.data.set(snapshot);
        Ok(())
    }
    fn act(self, body: Value) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        self.notice.set(String::new());
        spawn_local(async move {
            if let Err(error) = self.execute(body).await {
                self.notice.set(error)
            }
            self.busy.set(false);
        });
    }
    fn modal(self) {
        self.notice.set(String::new());
        self.dialog.set(json!({"choose":true}));
    }
    fn status(self) {
        spawn_local(async move {
            if let Ok(r) = Request::get("/state").send().await
                && let Ok(data) = r.json::<Value>().await
            {
                self.registered.set(Some(yes(&data["registered"])));
            } else {
                self.notice
                    .set("No se pudo abrir el panel. Recarga la página.".into());
            }
        });
    }
}
fn login(p: Panel, registered: bool) -> impl IntoView {
    let submit = move |e| {
        let data = form(e);
        let password = field(&data, "password");
        if !registered && password != field(&data, "repeat") {
            p.notice.set("Las contraseñas no coinciden.".into());
            return;
        }
        p.act(json!({"op":"login","password":password,"code":field(&data,"code")}))
    };
    let help = RwSignal::new(false);
    view! {
        <main class="enter">
            <div class="print">
                <div class="flex between">{mark()}<span class="mono">"Discord  /  Telegram"</span></div>
                <div class="hero" aria-hidden="true" inner_html=TALK></div>
                <div class="sentence">
                    <div><span class="mono">"ES"</span>"¿Jugamos?"</div>
                    <div><span class="mono">"EN"</span>"Wanna play?"</div>
                </div>
            </div>
            <div class="start"><form on:submit=submit class="login">
                <div class="landing-label mono">{if registered{"Panel privado"}else{"Primer acceso"}}</div>
                <h1>{if registered{"Entra en Quip"}else{"Crea tu contraseña"}}</h1>
                <p class="lead">{if registered{"Usa la contraseña de esta instalación."}else{"Introduce el código que generaste en el servidor. Caduca en 10 minutos."}}</p>
                {(!registered).then(||view!{
                    <div class="flex between">
                        <label for="code">"Código inicial"</label>
                        <button type="button" class="help" aria-expanded=move||help.get().to_string() on:click=move |_|help.update(|v|*v= !*v)>"¿Dónde está?"</button>
                    </div>
                    <p class="notice" hidden=move||!help.get()>"Ejecuta "<code>"legba access"</code>" en la terminal privada del servidor para generar un código de un solo uso."</p>
                    <input required id="code" autocomplete="off" name="code" placeholder="Código de un solo uso"/>
                })}
                <label class="field">"Contraseña"<input name="password" type="password" required minlength="12" maxlength="256" autocomplete=if registered{"current-password"}else{"new-password"} placeholder="Mínimo 12 caracteres"/></label>
                {(!registered).then(||view!{<label class="field">"Repite la contraseña"<input type="password" name="repeat" required autocomplete="new-password"/></label>})}
                <button class="cta long" type="submit" disabled=move||p.busy.get()>{if registered{"Entrar"}else{"Crear acceso"}}
                    <svg class="arrow" aria-hidden="true" viewBox="0 0 24 24"><path d="M2 12h19m-8-8 8 8-8 8"/></svg>
                </button>
            </form></div>
        </main>
    }
}

#[wasm_bindgen(start)]
pub fn run() {
    leptos::mount::mount_to_body(|| {
        let p = Panel {
            token: RwSignal::new(String::new()),
            live: RwSignal::new(Value::Null),
            data: RwSignal::new(Value::Null),
            busy: RwSignal::new(false),
            page: RwSignal::new("Chats"),
            notice: RwSignal::new(String::new()),
            dialog: RwSignal::new(Value::Null),
            registered: RwSignal::new(None),
        };
        p.status();
        view! {
            {move||match p.registered.get(){
                None=>view!{<div class="gate">{mark()}"Abriendo Quip…"</div>}.into_any(),
                Some(known) if p.token.get().is_empty()=>login(p,known).into_any(),
                _=>shell::layout(p).into_any()
            }}
            <div class="progress" hidden=move||!p.busy.get()></div>
            <div class="toast" role="status" hidden=move||p.notice.get().is_empty()>{move||p.notice.get()}<button aria-label="Cerrar aviso" on:click=move |_|p.notice.set(String::new())>"×"</button></div>
        }
    })
}
