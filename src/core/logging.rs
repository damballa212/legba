use tracing_subscriber::{EnvFilter, fmt};

pub fn init_tracing(default_filter: &str) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_filter));

    let log = fmt().with_env_filter(filter);
    if std::env::var_os("QUIP_REPORT").is_some() {
        let _ = log.with_writer(std::io::stderr).try_init();
    } else {
        let _ = log.try_init();
    }
}

// Managed workers have a private pipe to their supervisor. Never send message data.
pub(crate) fn connection(platform: &str, online: bool, name: Option<&str>) {
    use std::io::Write;
    if std::env::var_os("QUIP_REPORT").is_some() {
        let _ = writeln!(
            std::io::stdout().lock(),
            "{}",
            serde_json::json!([platform, online, name])
        );
    }
}
