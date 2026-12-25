//! Canonical channel languages and their display metadata.

pub struct Language {
    pub code: &'static str,
    pub label: &'static str,
    pub flag: &'static str,
    aliases: &'static [&'static str],
}

const fn language(
    code: &'static str,
    label: &'static str,
    flag: &'static str,
    aliases: &'static [&'static str],
) -> Language {
    Language {
        code,
        label,
        flag,
        aliases,
    }
}

pub const LANGUAGES: &[Language] = &[
    language("es", "Spanish", "🇪🇸", &["espanol", "español"]),
    language("ja", "Japanese", "🇯🇵", &["japones", "japonés", "日本語"]),
    language("ru", "Russian", "🇷🇺", &["ruso", "русский"]),
    language(
        "ky",
        "Kyrgyz",
        "🇰🇬",
        &["kirghiz", "kirguís", "kirguis", "кыргызча"],
    ),
    language("en", "English", "🇺🇸", &["ingles", "inglés"]),
    language(
        "pt",
        "Portuguese",
        "🇧🇷",
        &["portugues", "portugués", "português"],
    ),
    language("fr", "French", "🇫🇷", &["frances", "francés", "français"]),
    language("de", "German", "🇩🇪", &["aleman", "alemán", "deutsch"]),
    language("zh", "Chinese", "🇨🇳", &["chino", "中文"]),
    language("ko", "Korean", "🇰🇷", &["coreano", "한국어"]),
];

pub fn lookup(code: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|lang| lang.code == code)
}

pub fn label(code: &str) -> &str {
    lookup(code).map_or(code, |lang| lang.label)
}

pub fn flag(code: &str) -> &'static str {
    lookup(code).map_or("🌐", |lang| lang.flag)
}

pub fn normalize_supported_lang(value: &str) -> Option<String> {
    let cleaned = value
        .chars()
        .filter(|c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}'))
        .collect::<String>()
        .to_lowercase();
    let name = cleaned.trim();
    let base = name.split(['-', '_']).next()?;
    lookup(base)
        .or_else(|| {
            LANGUAGES
                .iter()
                .find(|lang| lang.label.eq_ignore_ascii_case(name) || lang.aliases.contains(&name))
        })
        .map(|lang| lang.code.to_owned())
}
