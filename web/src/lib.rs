use gloo_net::http::Request;
use leptos::{prelude::*, task::spawn_local};
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, prelude::wasm_bindgen};
mod chats;
mod settings;
mod shell;
type Data = RwSignal<Value>;

#[derive(Clone, Copy)]
struct Panel {
    token: RwSignal<String>,
    data: Data,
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
fn icon(d: &'static str) -> impl IntoView {
    view! {<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round"><path d=d/></svg>}
}
fn mark() -> impl IntoView {
    view! {<svg class="logo" viewBox="0 0 36 36" aria-hidden="true"><path fill="currentColor" d="M18 1C8 1 1 8 1 17s7 16 17 16c3 0 6-.6 8-1.8l8 3-2.6-8C33.7 23 35 20 35 17 35 8 28 1 18 1"/><path stroke="#24183c" stroke-width="3.6" stroke-linecap="round" d="M11 15v4m7-9v14m7-10v6"/></svg>}
}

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
                self.navigate("Conversaciones");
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
                self.data.set(result);
                return Ok(());
            }
            _ => {
                self.notice.set(text(&result["notice"]));
            }
        }
        self.data.set(self.request(json!({"op":"snapshot"})).await?);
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
    view! {
        <div class="gate">
            <form on:submit=submit class="login card">
                <div class="brand">{mark()}"Quip"</div>
                <h1>{if registered{"Accede al panel"}else{"Configura tu panel"}}</h1>
                <p>{if registered{"Gestiona tus conversaciones y proveedores."}else{"Crea la contraseña del operador. El código inicial aparece en la terminal y caduca en 10 minutos."}}</p>
                {(!registered).then(||view!{<label>"Código inicial"<input required autocomplete="off" name="code" placeholder="Código de un uso"/></label>})}
                <label>"Contraseña"<input name="password" type="password" required minlength="12" maxlength="256" autocomplete=if registered{"current-password"}else{"new-password"} placeholder="Al menos 12 caracteres"/></label>
                {(!registered).then(||view!{<label>"Repite la contraseña"<input type="password" name="repeat" required autocomplete="new-password"/></label>})}
                <button class="primary" disabled=move||p.busy.get()>{if registered{"Entrar"}else{"Crear acceso"}}</button>
                <small>"Panel privado de esta instalación"</small>
            </form>
        </div>
    }
}

#[wasm_bindgen(start)]
pub fn run() {
    leptos::mount::mount_to_body(|| {
        let p = Panel {
            token: RwSignal::new(String::new()),
            data: RwSignal::new(Value::Null),
            busy: RwSignal::new(false),
            page: RwSignal::new("Conversaciones"),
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
