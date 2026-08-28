use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use tracing::warn;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationCode {
    EmptyOutput,
    SourceEqualsTarget,
    TargetNotInChannelPair,
    OutputWrongScript,
    OutputLooksLikeSource,
}

impl ValidationCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::EmptyOutput => "empty_output",
            Self::SourceEqualsTarget => "source_equals_target",
            Self::TargetNotInChannelPair => "target_not_in_channel_pair",
            Self::OutputWrongScript => "output_wrong_script",
            Self::OutputLooksLikeSource => "output_looks_like_source",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ValidationError {
    pub code: ValidationCode,
    pub message: String,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

#[derive(Debug, Clone)]
pub struct ParsedTranslation {
    pub translated: String,
    pub source_lang: String,
    pub target_lang: String,
}

/// Parse LLM response as JSON {translated, source_lang}. Fall back to raw text + character detection.
pub fn parse_translation_response(
    raw: &str,
    input: &str,
    lang_a: &str,
    lang_b: &str,
) -> (String, String, String) {
    let trimmed = raw.trim();

    if let Some(parsed) = parsed_translation_from_json(trimmed, lang_a, lang_b) {
        return parsed;
    }

    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(trimmed)
        .trim();

    if stripped != trimmed
        && let Some(parsed) = parsed_translation_from_json(stripped, lang_a, lang_b)
    {
        return parsed;
    }

    warn!(raw = %trimmed, "LLM did not return valid JSON, falling back to character detection");
    let (source, target) = detect_langs_by_chars(input, trimmed, lang_a, lang_b);
    (trimmed.to_owned(), source, target)
}

fn parsed_translation_from_json(
    raw: &str,
    lang_a: &str,
    lang_b: &str,
) -> Option<(String, String, String)> {
    let parsed = serde_json::from_str::<Value>(raw).ok()?;
    let translated = parsed["translated"].as_str()?.trim().to_owned();
    let source = parsed["source_lang"].as_str()?.trim().to_owned();

    if translated.is_empty() || source.is_empty() {
        return None;
    }

    let target = if source == lang_a {
        lang_b.to_owned()
    } else {
        lang_a.to_owned()
    };
    Some((translated, source, target))
}

pub fn parse_and_validate_translation_response(
    raw: &str,
    input: &str,
    lang_a: &str,
    lang_b: &str,
) -> Result<ParsedTranslation, String> {
    let (translated, source_lang, target_lang) =
        parse_translation_response(raw, input, lang_a, lang_b);
    validate_translation_result(
        input,
        &translated,
        &source_lang,
        &target_lang,
        lang_a,
        lang_b,
    )
    .map_err(|e| e.to_string())?;
    Ok(ParsedTranslation {
        translated,
        source_lang,
        target_lang,
    })
}

pub fn validate_translation_result(
    input: &str,
    translated: &str,
    source_lang: &str,
    target_lang: &str,
    lang_a: &str,
    lang_b: &str,
) -> Result<(), ValidationError> {
    let translated = translated.trim();
    if translated.is_empty() {
        return Err(ValidationError {
            code: ValidationCode::EmptyOutput,
            message: "translation is empty".to_owned(),
        });
    }

    if source_lang == target_lang {
        return Err(ValidationError {
            code: ValidationCode::SourceEqualsTarget,
            message: format!("source and target languages are identical: {source_lang}"),
        });
    }

    if target_lang != lang_a && target_lang != lang_b {
        return Err(ValidationError {
            code: ValidationCode::TargetNotInChannelPair,
            message: format!("target language '{target_lang}' is not in channel pair"),
        });
    }

    if dominant_lang_by_script(input, lang_a, lang_b) == Some(target_lang.to_owned()) {
        return Err(ValidationError {
            code: ValidationCode::OutputWrongScript,
            message: format!("input already appears to be in target language '{target_lang}'"),
        });
    }

    match expected_output_script(target_lang) {
        ExpectedScript::Cyrillic if !has_cyrillic(translated) => {
            return Err(ValidationError {
                code: ValidationCode::OutputWrongScript,
                message: "expected Cyrillic output for Russian target".to_owned(),
            });
        }
        ExpectedScript::Japanese if !has_japanese(translated) => {
            return Err(ValidationError {
                code: ValidationCode::OutputWrongScript,
                message: "expected Japanese output for Japanese target".to_owned(),
            });
        }
        ExpectedScript::Latin if has_cyrillic(translated) || has_japanese(translated) => {
            return Err(ValidationError {
                code: ValidationCode::OutputWrongScript,
                message: "expected Latin-script output for Spanish target".to_owned(),
            });
        }
        ExpectedScript::Latin => {}
        ExpectedScript::Any => {}
        _ => {}
    }

    if let Some(input_lang) = dominant_lang_by_script(input, lang_a, lang_b)
        && dominant_lang_by_script(translated, lang_a, lang_b).as_deref()
            == Some(input_lang.as_str())
    {
        return Err(ValidationError {
            code: ValidationCode::OutputLooksLikeSource,
            message: format!("translation appears to remain in source language '{input_lang}'"),
        });
    }

    Ok(())
}

pub fn normalize_supported_lang(value: &str) -> Option<String> {
    let cleaned = value
        .trim()
        .chars()
        .filter(|c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}'))
        .collect::<String>()
        .to_lowercase()
        .replace('_', "-");
    let code = match cleaned.as_str() {
        "es" | "spanish" | "espanol" | "español" => "es",
        "ja" | "japanese" | "japones" | "japonés" => "ja",
        "ru" | "russian" | "ruso" | "русский" => "ru",
        "ky" | "kyrgyz" | "kirghiz" => "ky",
        "en" | "english" | "ingles" | "inglés" => "en",
        "pt" | "portuguese" | "portugues" | "portugués" => "pt",
        "fr" | "french" | "frances" | "francés" => "fr",
        "de" | "german" | "aleman" | "alemán" => "de",
        "zh" | "chinese" | "chino" => "zh",
        "ko" | "korean" | "coreano" => "ko",
        _ => cleaned.split('-').next().filter(|base| {
            matches!(
                *base,
                "es" | "ja" | "ru" | "ky" | "en" | "pt" | "fr" | "de" | "zh" | "ko"
            )
        })?,
    };
    Some(code.to_owned())
}

fn is_japanese_char(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF)
}

fn is_cyrillic_char(c: char) -> bool {
    matches!(c as u32, 0x0400..=0x04FF)
}

fn has_japanese(text: &str) -> bool {
    text.chars().any(is_japanese_char)
}

fn has_cyrillic(text: &str) -> bool {
    text.chars().any(is_cyrillic_char)
}

enum ExpectedScript {
    Cyrillic,
    Japanese,
    Latin,
    Any,
}

fn expected_output_script(lang: &str) -> ExpectedScript {
    match lang {
        "ru" | "ky" => ExpectedScript::Cyrillic,
        "ja" => ExpectedScript::Japanese,
        "es" | "en" | "pt" | "fr" | "de" => ExpectedScript::Latin,
        _ => ExpectedScript::Any,
    }
}

/// Common Spanish/English function words used to tell the two apart when script
/// alone can't (both use the Latin alphabet, unlike es/ru or es/ja).
const SPANISH_MARKERS: &[&str] = &[
    "el", "la", "los", "las", "un", "una", "unos", "unas", "de", "del", "que", "es", "esta",
    "está", "muy", "con", "para", "por", "pero", "como", "cómo", "mas", "más", "si", "sí", "no",
    "hola", "gracias", "buenos", "buenas", "dias", "días", "donde", "dónde", "cuando", "cuándo",
    "porque", "también", "tambien", "yo", "tú", "tu", "ella", "nosotros", "ellos", "soy", "eres",
    "somos", "son", "tengo", "tienes", "tiene", "este", "esa", "ese", "aqui", "aquí",
];
const ENGLISH_MARKERS: &[&str] = &[
    "the", "is", "are", "and", "of", "to", "you", "in", "it", "that", "was", "for", "on", "with",
    "as", "this", "but", "his", "her", "they", "have", "has", "had", "not", "what", "when",
    "where", "how", "why", "who", "hello", "hi", "thanks", "thank", "good", "morning", "yes",
    "we", "he", "she", "am", "do", "does", "did", "will", "would", "can", "could",
];

fn count_markers(text: &str, markers: &[&str]) -> usize {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| markers.contains(word))
        .count()
}

/// Disambiguates Spanish vs. English by function-word frequency. Returns `None`
/// when neither side has a clear lead, so callers can fall back to their own
/// default instead of guessing.
fn dominant_lang_es_en(text: &str) -> Option<&'static str> {
    let es_score = count_markers(text, SPANISH_MARKERS);
    let en_score = count_markers(text, ENGLISH_MARKERS);
    match es_score.cmp(&en_score) {
        std::cmp::Ordering::Greater => Some("es"),
        std::cmp::Ordering::Less => Some("en"),
        std::cmp::Ordering::Equal => None,
    }
}

fn dominant_lang_by_script(text: &str, lang_a: &str, lang_b: &str) -> Option<String> {
    let japanese = text.chars().filter(|&c| is_japanese_char(c)).count();
    let cyrillic = text.chars().filter(|&c| is_cyrillic_char(c)).count();
    let latin = text.chars().filter(|&c| c.is_ascii_alphabetic()).count();

    if japanese >= 2 && japanese > cyrillic && japanese > latin / 2 {
        return Some("ja".to_owned());
    }
    if cyrillic >= 3 && cyrillic > japanese && cyrillic > latin / 2 {
        return Some(
            if lang_a == "ky" || lang_b == "ky" {
                "ky"
            } else {
                "ru"
            }
            .to_owned(),
        );
    }
    if latin >= 4 && japanese == 0 && cyrillic == 0 {
        let is_es_en_pair = matches!(
            (lang_a, lang_b),
            ("es", "en") | ("en", "es")
        );
        if is_es_en_pair {
            return dominant_lang_es_en(text).map(str::to_owned);
        }
        if lang_a == "es" || lang_b == "es" {
            return Some("es".to_owned());
        }
    }

    None
}

/// Returns true only when the message contains enough unambiguous characters
/// to reliably identify the sender's language.
pub fn is_unambiguous_lang(text: &str) -> bool {
    let japanese: usize = text.chars().filter(|&c| is_japanese_char(c)).count();
    let cyrillic: usize = text.chars().filter(|&c| is_cyrillic_char(c)).count();
    let latin: usize = text.chars().filter(|&c| c.is_ascii_alphabetic()).count();

    let total = japanese + cyrillic + latin;
    if total < 4 {
        return false;
    }

    if japanese >= 2 && latin <= 2 && cyrillic == 0 {
        return true;
    }
    if cyrillic >= 3 && latin <= 2 && japanese == 0 {
        return true;
    }
    if latin >= 4 && japanese == 0 && cyrillic == 0 {
        return true;
    }

    false
}

fn detect_langs_by_chars(
    input: &str,
    output: &str,
    lang_a: &str,
    lang_b: &str,
) -> (String, String) {
    let output_has_japanese = output.chars().any(is_japanese_char);
    let output_has_cyrillic = output.chars().any(is_cyrillic_char);
    let input_has_japanese = input.chars().any(is_japanese_char);
    let input_has_cyrillic = input.chars().any(is_cyrillic_char);

    let (src, tgt) = if output_has_japanese {
        ("es", "ja")
    } else if output_has_cyrillic {
        ("es", "ru")
    } else if input_has_japanese {
        ("ja", "es")
    } else if input_has_cyrillic {
        ("ru", "es")
    } else {
        (lang_a, lang_b)
    };

    (src.to_owned(), tgt.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{
        ValidationCode, dominant_lang_es_en, is_unambiguous_lang, normalize_supported_lang,
        parse_translation_response, validate_translation_result,
    };

    #[test]
    fn normalize_supported_lang_accepts_iso_and_aliases() {
        assert_eq!(normalize_supported_lang("es").as_deref(), Some("es"));
        assert_eq!(normalize_supported_lang("ru").as_deref(), Some("ru"));
        assert_eq!(normalize_supported_lang("Russian").as_deref(), Some("ru"));
        assert_eq!(
            normalize_supported_lang("\u{2060}ruso").as_deref(),
            Some("ru")
        );
        assert_eq!(normalize_supported_lang("ru-RU").as_deref(), Some("ru"));
    }

    #[test]
    fn normalize_supported_lang_rejects_channel_names() {
        assert_eq!(normalize_supported_lang("\u{2060}ruso-espanol"), None);
    }

    #[test]
    fn validation_rejects_spanish_output_for_spanish_to_russian() {
        let (translated, source_lang, target_lang) = parse_translation_response(
            r#"{"translated":"Jaja, no pasa nada, olvidémoslo","source_lang":"es"}"#,
            "Хаха да ладно, забудем",
            "es",
            "ru",
        );

        assert_eq!(source_lang, "es");
        assert_eq!(target_lang, "ru");
        assert!(
            validate_translation_result(
                "Хаха да ладно, забудем",
                &translated,
                &source_lang,
                &target_lang,
                "es",
                "ru"
            )
            .is_err()
        );
    }

    #[test]
    fn validation_accepts_spanish_practice_translated_back_to_russian() {
        let (translated, source_lang, target_lang) = parse_translation_response(
            r#"{"translated":"Хаха, всё нормально, забудем","source_lang":"es"}"#,
            "Jaja, no pasa nada, olvidémoslo",
            "es",
            "ru",
        );

        assert_eq!(source_lang, "es");
        assert_eq!(target_lang, "ru");
        assert!(
            validate_translation_result(
                "Jaja, no pasa nada, olvidémoslo",
                &translated,
                &source_lang,
                &target_lang,
                "es",
                "ru"
            )
            .is_ok()
        );
    }

    #[test]
    fn validation_accepts_spanish_to_english_translation() {
        let (translated, source_lang, target_lang) = parse_translation_response(
            r#"{"translated":"Hello, how are you?","source_lang":"es"}"#,
            "Hola, ¿cómo estás?",
            "es",
            "en",
        );

        assert_eq!(source_lang, "es");
        assert_eq!(target_lang, "en");
        assert!(
            validate_translation_result(
                "Hola, ¿cómo estás?",
                &translated,
                &source_lang,
                &target_lang,
                "es",
                "en"
            )
            .is_ok()
        );
    }

    #[test]
    fn validation_accepts_english_to_spanish_translation() {
        let (translated, source_lang, target_lang) = parse_translation_response(
            r#"{"translated":"Hola, ¿cómo estás?","source_lang":"en"}"#,
            "Hello, how are you?",
            "es",
            "en",
        );

        assert_eq!(source_lang, "en");
        assert_eq!(target_lang, "es");
        assert!(
            validate_translation_result(
                "Hello, how are you?",
                &translated,
                &source_lang,
                &target_lang,
                "es",
                "en"
            )
            .is_ok()
        );
    }

    #[test]
    fn validation_rejects_untranslated_spanish_output_for_spanish_to_english() {
        assert!(
            validate_translation_result(
                "Hola, ¿cómo estás?",
                "Hola, ¿cómo estás?",
                "es",
                "en",
                "es",
                "en"
            )
            .is_err()
        );
    }

    #[test]
    fn dominant_lang_es_en_picks_higher_marker_count() {
        assert_eq!(dominant_lang_es_en("Hola, ¿cómo estás?"), Some("es"));
        assert_eq!(dominant_lang_es_en("Hello, how are you?"), Some("en"));
        assert_eq!(dominant_lang_es_en("Mario"), None);
    }

    #[test]
    fn validation_rejects_japanese_output_for_japanese_to_spanish() {
        let (translated, source_lang, target_lang) = parse_translation_response(
            r#"{"translated":"もしその時がきたら","source_lang":"ja"}"#,
            "もしその時がきたら",
            "es",
            "ja",
        );

        assert_eq!(source_lang, "ja");
        assert_eq!(target_lang, "es");
        assert!(
            validate_translation_result(
                "もしその時がきたら",
                &translated,
                &source_lang,
                &target_lang,
                "es",
                "ja"
            )
            .is_err()
        );
    }

    #[test]
    fn validation_rejects_spanish_output_when_target_is_russian() {
        let result = validate_translation_result(
            "Hola como estas",
            "Hola como estas",
            "es",
            "es",
            "es",
            "ru",
        );
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().code, ValidationCode::SourceEqualsTarget);
    }

    #[test]
    fn validation_rejects_spanish_output_when_target_is_japanese() {
        let result = validate_translation_result(
            "Me imagino jajajaja",
            "Jaja sí me lo imagino también",
            "es",
            "es",
            "es",
            "ja",
        );
        assert!(result.is_err());
    }

    #[test]
    fn is_unambiguous_lang_detects_japanese() {
        assert!(is_unambiguous_lang("大丈夫！わかるよ"));
    }

    #[test]
    fn is_unambiguous_lang_detects_cyrillic() {
        assert!(is_unambiguous_lang("Хаха да ладно, забудем"));
    }

    #[test]
    fn is_unambiguous_lang_detects_latin() {
        assert!(is_unambiguous_lang("Hola como estas hermano"));
    }

    #[test]
    fn is_unambiguous_lang_rejects_short_ambiguous_text() {
        assert!(!is_unambiguous_lang("ok"));
        assert!(!is_unambiguous_lang("lol"));
        assert!(!is_unambiguous_lang("😂"));
    }

    #[test]
    fn is_unambiguous_lang_rejects_mixed_scripts() {
        assert!(!is_unambiguous_lang("Hello Привет"));
    }
}
