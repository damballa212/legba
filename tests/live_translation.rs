use discord_ai_admin::core::{
    config::AppConfig,
    translation::{
        ModelSlot, Speaker, call_translation_with_fallback, prompt::build_messages,
        validation::validate_translation_result,
    },
};

struct LiveCase {
    name: &'static str,
    input: &'static str,
    lang_a: &'static str,
    lang_b: &'static str,
    user_id: &'static str,
    username: &'static str,
    expected_target: &'static str,
}

#[tokio::test]
#[ignore = "calls live translation providers; run manually before deploy/push"]
async fn live_translation_matrix_validates_target_language() {
    dotenvy::dotenv().ok();
    let config = AppConfig::from_env().expect("valid env config");

    let api_key = config
        .translation_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .expect("translation API key")
        .expose_secret()
        .to_owned();
    let fallback_api_key = config
        .translation_fallback_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .map(|key| key.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());
    let fallback2_api_key = config
        .translation_fallback2_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .map(|key| key.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());

    let fallback2 = config
        .translation_fallback2_model
        .as_deref()
        .map(|model| ModelSlot {
            model,
            base_url: &config.translation_fallback2_base_url,
            api_key: &fallback2_api_key,
        });

    let speakers = vec![
        Speaker {
            user_id: "marlon".to_owned(),
            display_name: "Marlon Pernia".to_owned(),
            lang: "es".to_owned(),
        },
        Speaker {
            user_id: "ru-speaker".to_owned(),
            display_name: "Ди".to_owned(),
            lang: "ru".to_owned(),
        },
        Speaker {
            user_id: "ja-speaker".to_owned(),
            display_name: "かずき".to_owned(),
            lang: "ja".to_owned(),
        },
    ];

    let cases = [
        LiveCase {
            name: "spanish_to_russian",
            input: "Si quieres me dices que no entendiste y vuelvo a explicarlo",
            lang_a: "es",
            lang_b: "ru",
            user_id: "marlon",
            username: "Marlon Pernia",
            expected_target: "ru",
        },
        LiveCase {
            name: "russian_to_spanish",
            input: "Хаха да ладно, забудем",
            lang_a: "es",
            lang_b: "ru",
            user_id: "ru-speaker",
            username: "Ди",
            expected_target: "es",
        },
        LiveCase {
            name: "spanish_to_japanese",
            input: "Me imagino jajajaja",
            lang_a: "es",
            lang_b: "ja",
            user_id: "marlon",
            username: "Marlon Pernia",
            expected_target: "ja",
        },
        LiveCase {
            name: "japanese_to_spanish",
            input: "大丈夫！わかるよ。プレイリストに入れてくれたんでしょ？",
            lang_a: "es",
            lang_b: "ja",
            user_id: "ja-speaker",
            username: "かずき",
            expected_target: "es",
        },
        LiveCase {
            name: "spanish_speaker_practicing_russian_translates_back_to_spanish",
            input: "Хаха да ладно, забудем",
            lang_a: "es",
            lang_b: "ru",
            user_id: "marlon",
            username: "Marlon Pernia",
            expected_target: "es",
        },
        LiveCase {
            name: "japanese_speaker_practicing_spanish_translates_back_to_japanese",
            input: "Sí, me gusta mucho esa canción",
            lang_a: "es",
            lang_b: "ja",
            user_id: "ja-speaker",
            username: "かずき",
            expected_target: "ja",
        },
        LiveCase {
            name: "venezuelan_slang_to_russian",
            input: "coño marico esa vaina está arrecha de pinga",
            lang_a: "es",
            lang_b: "ru",
            user_id: "marlon",
            username: "Marlon Pernia",
            expected_target: "ru",
        },
        LiveCase {
            name: "venezuelan_slang_to_japanese",
            input: "njd chamo qué ladilla esa berrada",
            lang_a: "es",
            lang_b: "ja",
            user_id: "marlon",
            username: "Marlon Pernia",
            expected_target: "ja",
        },
    ];

    for case in cases {
        let messages = build_messages(
            case.input,
            case.lang_a,
            case.lang_b,
            &[],
            &[],
            &speakers,
            Some(case.user_id),
            Some(case.username),
        );

        let (translation, model_used) = call_translation_with_fallback(
            &config.translation_model,
            config.translation_fallback_model.as_deref(),
            &config.translation_base_url,
            &api_key,
            &config.translation_fallback_base_url,
            &fallback_api_key,
            fallback2.as_ref(),
            &messages,
            case.input,
            case.lang_a,
            case.lang_b,
        )
        .await
        .unwrap_or_else(|error| panic!("{} failed: {}", case.name, error));

        assert_eq!(
            translation.target_lang, case.expected_target,
            "{} returned wrong target via {}: {:?}",
            case.name, model_used, translation
        );
        validate_translation_result(
            case.input,
            &translation.translated,
            &translation.source_lang,
            &translation.target_lang,
            case.lang_a,
            case.lang_b,
        )
        .unwrap_or_else(|error| panic!("{} validation failed: {}", case.name, error));

        println!(
            "{} | model={} | source={} target={} | {}",
            case.name,
            model_used,
            translation.source_lang,
            translation.target_lang,
            translation.translated
        );
    }
}
