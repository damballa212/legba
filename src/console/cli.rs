use super::*;
use clap::{Parser, Subcommand, ValueEnum};
use std::io::IsTerminal;

#[derive(Parser)]
#[command(
    name = "quip",
    version,
    about = "Quip · Traducción para Discord y Telegram"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,
}
#[derive(ValueEnum, Clone, Copy)]
enum Service {
    Telegram,
    Discord,
}
impl Service {
    fn name(self) -> &'static str {
        match self {
            Self::Telegram => "telegram",
            Self::Discord => "discord",
        }
    }
}
#[derive(Subcommand)]
enum Action {
    /// Abre el panel privado. Sin credenciales en la línea de comandos.
    #[command(alias = "setup", alias = "configure")]
    Panel {
        #[arg(long, default_value_t = 8787)]
        port: u16,
        /// Solo para el contenedor con puerto publicado en loopback.
        #[arg(long)]
        container: bool,
    },
    /// Genera otro código de configuración inicial (terminal privada).
    Access,
    /// Importa la configuración anterior de GnuPG o Secret Service.
    Import,
    /// Ejecuta el servicio con la configuración del entorno.
    Serve,
    /// Ejecuta el servicio con los ajustes guardados.
    #[command(alias = "up")]
    Run,
    /// Comprueba ajustes. Las consultas externas requieren opciones explícitas.
    Doctor {
        #[arg(long)]
        online: bool,
        #[arg(long)]
        provider: bool,
    },
    /// Comprueba Telegram o cambia explícitamente su configuración.
    Telegram {
        #[arg(long)]
        delete_webhook: bool,
        #[arg(long)]
        disable_privacy: bool,
    },
    /// Genera una invitación de un uso.
    Invite {
        platform: Service,
        #[arg(long)]
        link: bool,
    },
    /// Consulta o modifica la inscripción de grupos.
    Mode {
        #[arg(value_parser=["private","public"])]
        access: Option<String>,
    },
    /// Lista las conversaciones vinculadas.
    Links,
    /// Revoca una vinculación.
    Unlink { scope: String },
    /// Inicia el perfil Docker con PostgreSQL local.
    Docker,
    /// Detiene el perfil Docker sin borrar los datos.
    Stop,
}

fn compose(store: &Store, stop: bool) -> Result<()> {
    let mut values = store.load()?;
    let password = if let Some(p) = values.get("POSTGRES_PASSWORD") {
        p.clone()
    } else {
        if stop || values.contains_key("DATABASE_URL") {
            return Err(Failure::Input(
                "No hay base administrada. Para PostgreSQL externo usa el panel nativo.",
            ));
        }
        let p = uuid::Uuid::new_v4().simple().to_string();
        values.insert("POSTGRES_PASSWORD".into(), p.clone());
        store.save(&values)?;
        p
    };
    let mut cmd = Command::new("docker");
    cmd.args([
        "compose",
        "--env-file",
        "/dev/null",
        "-p",
        "quip",
        "-f",
        "docker-compose.yml",
        "--profile",
        "bot",
    ])
    .env("POSTGRES_PASSWORD", password);
    if stop {
        cmd.arg("stop");
    } else {
        cmd.args(["up", "-d", "--build", "--wait", "bot"]);
    }
    let status = cmd.as_std_mut().status()?;
    if !status.success() {
        return Err(Failure::Input("Revisa Docker y los servicios de Compose."));
    }
    if !stop {
        println!("Panel · http://127.0.0.1:8787");
        if std::io::stdout().is_terminal() {
            let _ = std::process::Command::new("docker")
                .args(["exec", "-it", "quip-bot-1", "legba", "access"])
                .status();
        }
    }
    Ok(())
}

// Returning true hands off to the legacy environment-only service path.
pub async fn dispatch() -> Result<bool> {
    let Some(action) = Cli::parse().command else {
        return Ok(true);
    };
    if matches!(action, Action::Serve) {
        return Ok(true);
    }
    // Existing unmanaged service accounts may have no writable home.
    if std::env::var("QUIP_MANAGED").as_deref() == Ok("1")
        && std::env::var_os("QUIP_STATE_DIR").is_none()
        && matches!(
            action,
            Action::Mode { .. }
                | Action::Links
                | Action::Unlink { .. }
                | Action::Invite { link: false, .. }
        )
    {
        let map = settings::allowed(std::env::vars().collect());
        let pool = database(&map).await?;
        crate::core::link::operator(&pool, &std::env::args().skip(1).collect::<Vec<_>>())
            .await
            .map_err(|_| Failure::Invalid)?;
        return Ok(false);
    }
    let store = Store::open()?;
    if matches!(action, Action::Import) {
        store.import()?;
        println!("Ajustes importados. Se conserva el original.");
        return Ok(false);
    }
    let values = settings::read(&store)?;
    match action {
        Action::Serve | Action::Import => unreachable!(),
        Action::Panel { port, container } => {
            if !cfg!(feature = "panel") {
                return Err(Failure::Input(
                    "Compila la interfaz con ./scripts/build-web.sh y cargo build --features panel.",
                ));
            }
            if port == 0 {
                return Err(Failure::Invalid);
            }
            super::serve(store, values, container, port).await?;
        }
        Action::Access => store.issue()?,
        Action::Doctor { online, provider } => {
            let cfg = settings::parse(&values)?;
            println!(
                "Configuración válida. Telegram · {}. Discord · {}.",
                cfg.telegram_bot_token.is_some(),
                cfg.discord_bot_token.is_some()
            );
            if online {
                if cfg.telegram_bot_token.is_some() {
                    println!("{}", platform::check(&cfg, "telegram").await?);
                }
                if cfg.discord_bot_token.is_some() {
                    println!("{}", platform::check(&cfg, "discord").await?);
                }
            }
            if provider {
                println!("{}", platform::check(&cfg, "provider").await?);
            }
        }
        Action::Telegram {
            delete_webhook,
            disable_privacy,
        } => {
            let cfg = settings::parse(&values)?;
            platform::adjust_telegram(&cfg, delete_webhook, disable_privacy).await?;
            println!("{}", platform::check(&cfg, "telegram").await?);
        }
        Action::Invite {
            platform: service,
            link: true,
        } => {
            if !std::io::stdout().is_terminal() {
                return Err(Failure::Input("Usa una terminal privada."));
            }
            let invite = platform::invite(
                &database(&values).await?,
                &settings::parse(&values)?,
                service.name(),
            )
            .await?;
            println!(
                "{}\n{}",
                invite["url"].as_str().unwrap_or_default(),
                invite["command"].as_str().unwrap_or_default()
            );
        }
        Action::Run => {
            let mut runtime = Runtime {
                presence: Default::default(),
                store,
                values,
                child: None,
                db: None,
            };
            settings::parse(&runtime.values)?;
            runtime.start().await?;
            let mut child = runtime.child.take().ok_or(Failure::Storage)?;
            tokio::select! {result=child.wait()=>if !result?.success(){return Err(Failure::Platform)},_=shutdown()=>{}}
        }
        Action::Docker | Action::Stop => compose(&store, matches!(action, Action::Stop))?,
        _ => {
            let pool = database(&values).await?;
            crate::core::link::operator(&pool, &std::env::args().skip(1).collect::<Vec<_>>())
                .await
                .map_err(|_| Failure::Invalid)?;
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn documented_commands_match_the_parser() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
        for doc in [
            include_str!("../../README.md"),
            include_str!("../../docs/setup.md"),
        ] {
            for line in doc.lines().filter(|s| s.starts_with("./quip ")) {
                Cli::try_parse_from(line.split_ascii_whitespace()).unwrap();
            }
        }
        assert!(Cli::try_parse_from(["quip", "setup", "--password", "example"]).is_err());
        assert!(Cli::try_parse_from(["quip", "invite", "unknown"]).is_err());
    }
}
