use legba::core::{
    languages::{LANGUAGES, flag, label},
    translation::{
        normalize_supported_lang,
        validation::{
            parse_and_validate_translation_response as parse, parse_translation_with_extras,
        },
    },
};
use serde_json::json;

const CASES: [(&str, &str, &str); 10] = [
    ("es", "español", "Buenos días, ¿cómo estás?"),
    ("ja", "日本語", "おはようございます、元気ですか？"),
    ("ru", "русский", "Доброе утро, как дела?"),
    ("ky", "кыргызча", "Кутман таң, кандайсың?"),
    ("en", "inglés", "Good morning, how are you?"),
    ("pt", "português", "Bom dia, como vai você?"),
    ("fr", "français", "Bonjour, comment allez-vous ?"),
    ("de", "Deutsch", "Guten Morgen, wie geht es dir?"),
    ("zh", "中文", "早上好，你好吗？"),
    ("ko", "한국어", "좋은 아침이에요, 잘 지내세요?"),
];

fn response(source: &str, translated: &str) -> String {
    json!({"source_lang":source, "translated":translated}).to_string()
}

#[test]
fn registry_covers_all_fixtures() {
    assert_eq!(LANGUAGES.len(), CASES.len());
    for (code, alias, _) in CASES {
        assert_ne!(flag(code), "🌐");
        assert_ne!(label(code), code);
        for name in [alias, label(code), code] {
            assert_eq!(normalize_supported_lang(name).as_deref(), Some(code));
        }
    }
    assert_eq!(normalize_supported_lang(" PT_br ").as_deref(), Some("pt"));
    assert_eq!(flag("pt"), "🇧🇷");
    assert_eq!(flag("xx"), "🌐");
    assert_eq!(label("xx"), "xx");
}

#[test]
fn all_directed_pairs_accept_translations_and_reject_echoes_and_wrong_scripts() {
    let mut directions = 0;
    for (source, _, input) in CASES {
        for (target, _, output) in CASES {
            if source == target {
                continue;
            }
            directions += 1;
            let raw = response(source, output);
            for (a, b) in [(source, target), (target, source)] {
                let result = parse(&raw, input, a, b)
                    .unwrap_or_else(|e| panic!("{source} -> {target}: {e}"));
                assert_eq!(result.source_lang, source);
                assert_eq!(result.target_lang, target);
                assert_eq!(result.translated, output);
            }
            let wrong = if matches!(target, "ru" | "ky") {
                "Hello there"
            } else {
                "Привет всем"
            };
            for invalid in [input, wrong, " ", "😂"] {
                assert!(
                    parse(&response(source, invalid), input, source, target).is_err(),
                    "{source} -> {target} accepted {invalid}"
                );
            }
            for token in ["😂🎉", "Mario Rossi", "QuipTester"] {
                assert!(parse(&response(source, token), token, source, target).is_ok());
            }
        }
    }
    assert_eq!(directions, 90);
}

#[test]
fn mixed_text_and_shared_han_are_compatible() {
    for (a, b, input, output) in [
        ("ru", "en", "Привет, Mario!", "Hello, Mario!"),
        ("en", "ru", "Hello, Иван!", "Привет, Иван!"),
        ("ja", "zh", "図書館", "图书馆"),
        ("zh", "ja", "车站", "駅"),
        ("ko", "es", "안녕하세요 Ana 😊", "Hola Ana 😊"),
    ] {
        assert!(parse(&response(a, output), input, a, b).is_ok());
    }
}

#[test]
fn only_configured_extra_sources_route_to_a() {
    let raw = response("pt", "Buenos días");
    assert!(parse(&raw, "Bom dia", "es", "ru").is_err());
    let extras = ["pt".to_owned()];
    let result = parse_translation_with_extras(&raw, "Bom dia", "es", "ru", &extras).unwrap();
    assert_eq!(result.source_lang, "pt");
    assert_eq!(result.target_lang, "es");
    assert!(
        parse_translation_with_extras(&response("fr", "Hola"), "Bonjour", "es", "ru", &extras)
            .is_err()
    );
    assert!(
        parse_translation_with_extras(&response("xx", "Hola"), "Hello", "es", "ru", &["xx".into()])
            .is_err()
    );
}

#[test]
fn provider_parser_requires_json_and_canonical_source() {
    for raw in [
        "Hello",
        "```Hello```",
        "{}",
        "null",
        r#"["Hello","es"]"#,
        r#"{"translated":"Hello"}"#,
        r#"{"translated":42,"source_lang":"es"}"#,
    ] {
        assert!(parse(raw, "Hola", "es", "en").is_err());
    }
    for code in ["", "ES", "es-MX", "Spanish", "fr", "xx"] {
        assert!(parse(&response(code, "Hello"), "Hola", "es", "en").is_err());
    }
    let fenced = format!("```json\n{}\n```", response("es", "Hello"));
    assert!(parse(&fenced, "Hola", "es", "en").is_ok());
}
