mod common;
use legba::core::{
    preferences::{command, settings},
    translation::service::validate_langs,
};
use uuid::Uuid;

#[tokio::test]
async fn a_speaker_can_correct_and_forget_only_their_own_hint() {
    let db = common::test_pool().await;
    let channel = Uuid::new_v4().to_string();
    let call = |user, days, rest| command(&db, &channel, user, false, days, rest);
    assert!(
        call("a", None, "language ja")
            .await
            .unwrap()
            .contains("off")
    );
    assert!(
        call("a", Some(7), "language")
            .await
            .unwrap()
            .contains("No saved")
    );
    assert!(
        call("a", Some(7), "language ja")
            .await
            .unwrap()
            .ends_with("ja")
    );
    assert!(
        call("b", Some(7), "idioma es")
            .await
            .unwrap()
            .ends_with("es")
    );
    assert!(
        call("a", Some(7), "language de")
            .await
            .unwrap()
            .ends_with("de")
    );
    assert!(
        call("a", Some(7), "language status")
            .await
            .unwrap()
            .ends_with("de")
    );
    call("a", None, "idioma olvidar").await.unwrap();
    assert!(
        call("a", Some(7), "language")
            .await
            .unwrap()
            .contains("No saved")
    );
    assert!(call("b", Some(7), "idioma").await.unwrap().ends_with("es"));
}

#[tokio::test]
async fn each_conversation_requires_independent_opt_ins() {
    let db = common::test_pool().await;
    let a = Uuid::new_v4().to_string();
    let b = Uuid::new_v4().to_string();
    let call = |admin, rest| command(&db, &a, "1", admin, None, rest);
    for action in ["mentions on", "assistant on", "search on"] {
        assert!(
            call(false, action)
                .await
                .unwrap()
                .contains("Administrators")
        );
    }
    assert_eq!(settings(&db, &a).await.unwrap(), Default::default());
    for action in ["menciones activar", "assistant on"] {
        call(true, action).await.unwrap();
    }
    let s = settings(&db, &a).await.unwrap();
    assert!(s.mentions && s.assistant && !s.search);
    call(true, "search on").await.unwrap();
    assert!(settings(&db, &a).await.unwrap().search);
    assert_eq!(settings(&db, &b).await.unwrap(), Default::default());
    call(true, "asistente desactivar").await.unwrap();
    assert!(!settings(&db, &a).await.unwrap().assistant);
}

#[test]
fn normalize_and_validate_pairs_and_extras() {
    assert!(validate_langs("es", "es-MX", &[]).is_err());
    assert!(validate_langs("es", "fr", &["zz".into()]).is_err());
    let (_, _, extras) =
        validate_langs("es", "fr", &["en".into(), "English".into(), "es".into()]).unwrap();
    assert_eq!(extras, ["en"]);
}

#[tokio::test]
async fn profile_and_glossary_updates_stay_in_their_conversation() {
    use legba::core::profile::{Tone, load};
    let db = common::test_pool().await;
    let a = Uuid::new_v4().to_string();
    let b = Uuid::new_v4().to_string();
    let call = |rest| command(&db, &a, "1", true, None, rest);
    call("profile kansai").await.unwrap();
    assert_eq!(load(&db, &a).await.unwrap().tone, Tone::Kansai);
    assert_eq!(load(&db, &b).await.unwrap().tone, Tone::Neutral);
    let _ = tokio::join!(
        call("glossary add es:casa = en:house"),
        call("glossary add es:gato = en:cat")
    );
    let listed = call("glossary list").await.unwrap();
    assert!(listed.contains("house") && listed.contains("cat"));
    assert!(
        !command(&db, &b, "1", true, None, "glossary list")
            .await
            .unwrap()
            .contains("house")
    );
    call("glosario limpiar").await.unwrap();
    assert!(!call("glossary list").await.unwrap().contains("house"));
}

#[tokio::test]
async fn mention_read_requires_the_correct_community_and_both_switches() {
    use legba::core::{
        conversation::discord, discord::channel_config, preferences::mention_languages,
        telegram::telegram_context_id,
    };
    let pool = common::test_pool().await;
    let id = Uuid::new_v4().to_string();
    channel_config::upsert(&pool, &id, "guild", true, "es", "ja", &[])
        .await
        .unwrap();
    let key = discord("guild", &id);
    let chat = -((Uuid::new_v4().as_u128() % 1_000_000_000_000) as i64);
    let tg = telegram_context_id(chat);
    legba::core::telegram::chat_config::upsert(&pool, chat, "es", "en")
        .await
        .unwrap();
    for scope in [&tg, &key] {
        command(&pool, scope, "1", true, None, "assistant on")
            .await
            .unwrap();
    }
    assert!(
        mention_languages(&pool, &key, Some(("guild", &id)), None)
            .await
            .unwrap()
            .is_none()
    );
    for scope in [&tg, &key] {
        command(&pool, scope, "1", true, None, "mentions on")
            .await
            .unwrap();
    }
    assert!(
        mention_languages(&pool, &key, Some(("other", &id)), None)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        mention_languages(&pool, &key, Some(("guild", &id)), None)
            .await
            .unwrap()
            .unwrap()
            .1,
        "ja"
    );
    assert_eq!(
        mention_languages(&pool, &tg, None, Some(chat))
            .await
            .unwrap()
            .unwrap()
            .1,
        "en"
    );
}

#[tokio::test]
async fn telegram_topics_share_the_pair_but_require_separate_opt_ins_and_speaker_hints() {
    use legba::core::{preferences::mention_languages, telegram::chat_config};
    let db = common::test_pool().await;
    let chat = -((Uuid::new_v4().as_u128() % 1_000_000_000_000) as i64);
    let root = format!("telegram:{chat}");
    let topic = format!("{root}:topic:1");
    let other = format!("{root}:topic:2");
    chat_config::upsert(&db, chat, "es", "ja").await.unwrap();
    for setting in ["assistant on", "mentions on", "search on", "language ja"] {
        command(&db, &topic, "7", true, Some(7), setting)
            .await
            .unwrap();
    }
    let target = Some(chat);
    assert_eq!(
        mention_languages(&db, &topic, None, target).await.unwrap(),
        Some(("es".into(), "ja".into(), true))
    );
    assert!(
        mention_languages(&db, &topic, None, Some(chat - 1))
            .await
            .unwrap()
            .is_none()
    );
    for channel in [&root, &other] {
        assert!(
            mention_languages(&db, channel, None, target)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            command(&db, channel, "7", false, Some(7), "language")
                .await
                .unwrap()
                .contains("No saved")
        );
    }
}
