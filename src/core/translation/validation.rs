use crate::core::languages::lookup;
pub use crate::core::languages::normalize_supported_lang;
use serde::{Deserialize, Serialize};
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

#[derive(Deserialize)]
struct Response {
    translated: String,
    source_lang: String,
}

fn decode(raw: &str) -> Option<Response> {
    let raw = raw.trim();
    let json = raw
        .strip_prefix("```json")
        .or_else(|| raw.strip_prefix("```"))
        .and_then(|body| body.strip_suffix("```"))
        .unwrap_or(raw);
    // Serde also accepts positional arrays for structs.
    if !json.trim_start().starts_with('{') {
        return None;
    }
    let mut response: Response = serde_json::from_str(json).ok()?;
    response.translated = response.translated.trim().to_owned();
    response.source_lang = response.source_lang.trim().to_owned();
    (!response.translated.is_empty() && !response.source_lang.is_empty()).then_some(response)
}

/// Legacy best-effort parser. Provider responses must use the strict parser below.
pub fn parse_translation_response(
    raw: &str,
    input: &str,
    lang_a: &str,
    lang_b: &str,
) -> (String, String, String) {
    if let Some(response) = decode(raw) {
        let target = if response.source_lang == lang_a {
            lang_b
        } else {
            lang_a
        };
        return (response.translated, response.source_lang, target.to_owned());
    }
    warn!("Missing translation JSON, inferring direction from the channel pair");
    let reverse = (!matches_script(input, lang_a) && matches_script(input, lang_b))
        || (!matches_script(raw, lang_b) && matches_script(raw, lang_a));
    let (source, target) = if reverse {
        (lang_b, lang_a)
    } else {
        (lang_a, lang_b)
    };
    (raw.trim().to_owned(), source.to_owned(), target.to_owned())
}

pub fn parse_and_validate_translation_response(
    raw: &str,
    input: &str,
    lang_a: &str,
    lang_b: &str,
) -> Result<ParsedTranslation, String> {
    parse_translation_with_extras(raw, input, lang_a, lang_b, &[])
}

pub fn parse_translation_with_extras(
    raw: &str,
    input: &str,
    lang_a: &str,
    lang_b: &str,
    extra_langs: &[String],
) -> Result<ParsedTranslation, String> {
    let Response {
        translated,
        source_lang,
    } = decode(raw).ok_or_else(|| "Invalid translation JSON".to_owned())?;
    if lookup(&source_lang).is_none()
        || (source_lang != lang_a && source_lang != lang_b && !extra_langs.contains(&source_lang))
    {
        return Err("Invalid translation source".to_owned());
    }
    let target_lang = if source_lang == lang_a {
        lang_b
    } else {
        lang_a
    }
    .to_owned();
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

    let input = input.trim();
    // Names and emoji can survive translation unchanged, even across scripts.
    if translated == input && preserved_token(input) {
        return Ok(());
    }
    if !matches_script(input, source_lang)
        || !matches_script(translated, target_lang)
        || (input.chars().any(char::is_alphabetic) && !translated.chars().any(char::is_alphabetic))
    {
        return Err(ValidationError {
            code: ValidationCode::OutputWrongScript,
            message: "text does not match the declared writing system".to_owned(),
        });
    }

    let es_en = matches!((source_lang, target_lang), ("es", "en") | ("en", "es"));
    if translated == input
        || (es_en
            && dominant_lang_es_en(translated) == Some(source_lang)
            && count_markers(
                translated,
                if source_lang == "es" {
                    SPANISH_MARKERS
                } else {
                    ENGLISH_MARKERS
                },
            ) >= 3)
    {
        return Err(ValidationError {
            code: ValidationCode::OutputLooksLikeSource,
            message: "translation appears to repeat the source".to_owned(),
        });
    }
    Ok(())
}

fn preserved_token(text: &str) -> bool {
    let words: Vec<_> = text
        .split_whitespace()
        .filter(|word| word.chars().any(char::is_alphabetic))
        .collect();
    if words.len() <= 1 {
        // Unspaced sentences are common in Chinese and Japanese.
        return text
            .chars()
            .filter(|&c| is_han(c) || is_kana(c) || is_hangul(c))
            .count()
            <= 4;
    }
    words.len() <= 4
        && words
            .iter()
            .all(|word| word.chars().next().is_some_and(char::is_uppercase))
}

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF)
}

fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3041..=0x309F | 0x30A1..=0x30FA | 0x30FC..=0x30FF | 0xFF66..=0xFF9D)
}

fn is_hangul(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7A3)
}

fn is_cyrillic(c: char) -> bool {
    matches!(c as u32, 0x0400..=0x052F)
}

fn is_latin(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c as u32, 0x00C0..=0x024F | 0x1E00..=0x1EFF)
}

// Check compatibility only. Quoted names and mixed messages may use other scripts.
fn matches_script(text: &str, lang: &str) -> bool {
    let mut letters = text.chars().filter(|c| c.is_alphabetic()).peekable();
    if letters.peek().is_none() {
        return true;
    }
    letters.any(|c| match lang {
        "ru" | "ky" => is_cyrillic(c),
        "ja" => is_kana(c) || is_han(c),
        "zh" => is_han(c),
        "ko" => is_hangul(c),
        "es" | "en" | "pt" | "fr" | "de" => is_latin(c),
        _ => false,
    })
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
    "where", "how", "why", "who", "hello", "hi", "thanks", "thank", "good", "morning", "yes", "we",
    "he", "she", "am", "do", "does", "did", "will", "would", "can", "could",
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

/// A single writing system is a history hint, not proof of language identity.
pub fn is_unambiguous_lang(text: &str) -> bool {
    let mut script = None;
    let mut count = 0;
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        let current = if is_latin(c) {
            "latin"
        } else if is_cyrillic(c) {
            "cyrillic"
        } else if is_han(c) || is_kana(c) {
            "japanese_or_chinese"
        } else if is_hangul(c) {
            "hangul"
        } else {
            return false;
        };
        if script.is_some_and(|previous| previous != current) {
            return false;
        }
        script = Some(current);
        count += 1;
    }
    count >= 4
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
