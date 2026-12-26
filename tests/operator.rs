mod common;

use legba::core::{
    config::AppConfig,
    link::{self, Target},
    telegram::telegram_context_id,
};
use std::process::Command;

fn operator(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_legba"))
        .env_clear()
        .env("QUIP_MANAGED", "1")
        .env("DATABASE_URL", std::env::var("TEST_DATABASE_URL").unwrap())
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "operator command failed");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

// Keep global enrollment changes in their own test executable.
#[tokio::test]
async fn public_enrollment_is_explicit_and_revocable_without_restarting() {
    let db = common::test_pool().await;
    let cfg = AppConfig::from_pairs([("DATABASE_URL", "unused")]).unwrap();
    let private = Target::Telegram(-501);
    let public = Target::Telegram(-502);
    let a = telegram_context_id(-501);
    let b = telegram_context_id(-502);
    assert_eq!(operator(&["mode"]), "private");
    let code = operator(&["invite", "telegram"]);
    assert!(code.len() == 32 && code.bytes().all(|c| c.is_ascii_hexdigit()));
    link::menu(&db, &private, &a, &cfg, true, "home", Some(&code))
        .await
        .unwrap();
    assert_eq!(operator(&["mode", "public"]), "public");
    let prompt = link::menu(&db, &public, &b, &cfg, true, "home", None)
        .await
        .unwrap();
    assert_eq!(prompt.rows[0][0].action, "q:join");
    assert!(
        link::access(&db, &public, &b, &cfg)
            .await
            .unwrap()
            .is_none()
    );
    link::menu(&db, &public, &b, &cfg, true, "q:join", None)
        .await
        .unwrap();
    assert!(
        link::access(&db, &public, &b, &cfg)
            .await
            .unwrap()
            .is_some()
    );
    assert!(operator(&["links"]).contains(&format!("{b}\tpublic")));
    assert_eq!(operator(&["mode", "private"]), "private");
    link::menu(&db, &public, &b, &cfg, true, "q:join", None)
        .await
        .unwrap();
    assert!(
        link::access(&db, &public, &b, &cfg)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        link::access(&db, &private, &a, &cfg)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(operator(&["unlink", &a]), "Unlinked");
    assert!(
        link::access(&db, &private, &a, &cfg)
            .await
            .unwrap()
            .is_none()
    );
}
