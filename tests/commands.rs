//! Exercise the public Discord entry point without opening a connection.
use legba::interfaces::discord_gateway::commands::dispatch;
use sqlx::PgPool;

#[tokio::test]
async fn permissions_and_validation_run_before_storage() {
    let pool = PgPool::connect_lazy("postgres://localhost/unused").unwrap();
    pool.close().await;
    for (admin, input, expected) in [
        (
            false,
            "translation activate es ru",
            "Only an authorized administrator",
        ),
        (false, "traducción desactivar", "Solo un administrador"),
        (false, "translation status", "Could not read"),
        (false, "traduccion estado", "No se pudo leer"),
        (
            true,
            "TRANSLATION activar <#999> es Spanish",
            "different languages",
        ),
        (
            true,
            "traducción activar es-MX español",
            "idiomas distintos",
        ),
        (true, "translation activate es zz", "Unsupported language"),
        (true, "traduccion activar zz ja", "Idioma no reconocido"),
        (true, "translation activate es", "Usage"),
        (true, "translation activate", "Usage"),
        (true, "traduccion activar <#999>", "Uso"),
        (true, "translation deactivate <#111>", "current channel"),
        (true, "translation activate <#111> es ru", "current channel"),
        (false, "traduccion estado <#111>", "canal actual"),
        (true, "translation deactivate <#999>", "Could not save"),
        (
            true,
            "traduccion activar <#999> es ru",
            "No se pudo guardar",
        ),
    ] {
        let reply = dispatch(&pool, admin, "42", "999", input).await;
        assert!(reply.contains(expected), "{input}: {reply}");
    }
}

#[tokio::test]
async fn omitted_codes_cannot_reset_languages() {
    let pool = PgPool::connect_lazy("postgres://localhost/unused").unwrap();
    pool.close().await;
    for (input, expected) in [
        ("translation activate <#999>", "Usage"),
        ("translation activate en fr", "Could not save"),
    ] {
        let reply = dispatch(&pool, true, "42", "999", input).await;
        assert!(reply.contains(expected), "{input}: {reply}");
    }
}
