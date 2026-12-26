//! Local-only operator plane. Never attach this router to the bot's public listener.
mod cli;
mod conversations;
mod platform;
mod settings;
mod store;
mod web;

use crate::core::db::{connect_pool, run_migrations};
pub use cli::dispatch;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use store::{Settings, Store};
use tokio::process::{Child, Command};

#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error("No se pudo abrir el almacenamiento privado de Quip.")]
    Storage,
    #[error("Comprueba la conexión y los permisos de PostgreSQL.")]
    Database,
    #[error("La plataforma no respondió. Revisa la conexión y las credenciales.")]
    Platform,
    #[error("Credenciales incorrectas o sesión vencida.")]
    Auth,
    #[error("Demasiados intentos. Espera un minuto.")]
    Limit,
    #[error("Acción no disponible. Revisa las opciones y los servicios configurados.")]
    Invalid,
    #[error("Esta vinculación ha cambiado. Actualiza la lista.")]
    Stale,
    #[error("{0}")]
    Input(&'static str),
}
impl From<std::io::Error> for Failure {
    fn from(_: std::io::Error) -> Self {
        Self::Storage
    }
}
impl From<sqlx::Error> for Failure {
    fn from(_: sqlx::Error) -> Self {
        Self::Database
    }
}
type Result<T> = std::result::Result<T, Failure>;

async fn database(values: &Settings) -> Result<PgPool> {
    let config = settings::parse(values)?;
    let db = connect_pool(config.database_url.expose_secret())
        .await
        .map_err(|_| Failure::Database)?;
    run_migrations(&db).await.map_err(|_| Failure::Database)?;
    Ok(db)
}

// Keep the control plane available while a credential change reconnects the worker.
// A separate process also shuts down old queues and their copies of the previous keys.
struct Runtime {
    store: Store,
    values: Settings,
    db: Option<PgPool>,
    child: Option<Child>,
}
impl Runtime {
    async fn start(&mut self) -> Result<()> {
        if let Some(mut child) = self.child.take()
            && child.try_wait()?.is_none()
        {
            child.kill().await?;
        }
        self.child = Some(
            Command::new(std::env::current_exe()?)
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .envs(
                    self.values
                        .iter()
                        .filter(|(key, _)| key.as_str() != "POSTGRES_PASSWORD"),
                )
                .env("QUIP_MANAGED", "1")
                .arg("serve")
                .kill_on_drop(true)
                .spawn()?,
        );
        Ok(())
    }
    async fn save(&mut self, fields: Settings) -> Result<()> {
        let next = settings::patch(&self.values, &fields)?;
        let cfg = settings::parse(&next)?;
        for (key, service) in [
            ("TELEGRAM_BOT_TOKEN", "telegram"),
            ("DISCORD_BOT_TOKEN", "discord"),
        ] {
            if next.contains_key(key) && self.values.get(key) != next.get(key) {
                platform::check(&cfg, service).await?;
            }
        }
        let db = match &self.db {
            Some(db) => db.clone(),
            None => database(&next).await?,
        };
        let mut edits = self.store.load()?;
        for key in fields.keys() {
            edits.insert(key.clone(), next.get(key).cloned().unwrap_or_default());
        }
        self.store.save(&edits)?;
        self.db = Some(db);
        self.values = next;
        self.start().await
    }
    async fn snapshot(&mut self) -> Result<Value> {
        let mut view = if let Some(db) = &self.db {
            conversations::snapshot(db).await?
        } else {
            json!({})
        };
        let live = match self.child.as_mut() {
            Some(child) => child.try_wait()?.is_none(),
            None => false,
        };
        view["running"] = json!(live);
        view["ready"] = json!(self.db.is_some());
        let mut settings = settings::visible(&self.values);
        if let Ok(cfg) = settings::parse(&self.values) {
            settings["stt"] = json!(cfg.whisper_credentials().is_some());
            settings["tts"] = json!(cfg.tts_credentials().is_some());
            settings["AI_ENABLED"] = json!(cfg.ai_enabled.to_string());
            settings["RETENTION_DAYS"] = json!(cfg.retention_days.to_string());
        }
        view["settings"] = settings;
        view["languages"] = json!(
            crate::core::languages::LANGUAGES
                .iter()
                .map(|l| l.code)
                .collect::<Vec<_>>()
        );
        Ok(view)
    }
    fn pool(&self) -> Result<&PgPool> {
        self.db.as_ref().ok_or(Failure::Database)
    }
}

async fn serve(store: Store, values: Settings, container: bool, port: u16) -> Result<()> {
    let address = if container { "0.0.0.0" } else { "127.0.0.1" };
    let listener = tokio::net::TcpListener::bind((address, port))
        .await
        .map_err(|_| Failure::Input("El puerto del panel está ocupado."))?;
    let lock = std::fs::File::create(store.0.join("panel.lock"))?;
    lock.try_lock()
        .map_err(|_| Failure::Input("Ya se está ejecutando un panel en este directorio."))?;
    println!("Quip · http://127.0.0.1:{port}");
    if !store.registered() {
        use std::io::IsTerminal;
        if std::io::stdout().is_terminal() {
            store.issue()?;
        } else {
            println!("Abre una terminal privada para generar el código inicial con legba access.");
        }
    }
    let mut runtime = Runtime {
        store,
        values,
        child: None,
        db: None,
    };
    if runtime.values.contains_key("DATABASE_URL") {
        match database(&runtime.values).await {
            Ok(db) => {
                runtime.db = Some(db);
                runtime.start().await?;
            }
            Err(_) => eprintln!(
                "El servicio requiere revisar la configuración o PostgreSQL. El panel sigue disponible."
            ),
        }
    }
    axum::serve(listener, web::router(runtime, port))
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}

async fn shutdown() {
    #[cfg(unix)]
    {
        if let Ok(mut term) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            tokio::select! {_=term.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
