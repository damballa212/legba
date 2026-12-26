# Language matrix

Select two distinct languages in [setup](setup.md#invitations-and-activation). For Spanish and Russian, Spanish input targets Russian and Russian input targets Spanish. A Discord administrator can add Portuguese as a third input with `!quip translation activate es ru pt`. Portuguese then targets Spanish. See [commands](commands.md#text-commands).

Run `cargo test --test language_matrix` for deterministic checks without a provider or database.
The ten fixtures cover 90 ordered directions. Each direction checks both channel orders,
a translated greeting, a copied sentence, incompatible output, blank output, missing
words, unchanged emoji, a name and a handle.

| Compatible writing system | Channel codes |
| --- | --- |
| Latin | es, en, pt, fr, de |
| Cyrillic | ru, ky |
| Han | zh |
| Kana or Han | ja |
| Hangul | ko |

The registry in `src/core/languages.rs` owns English labels, flags and aliases.
Configuration accepts names and regional codes such as `PT_br`. Provider responses
require a JSON object with nonempty string fields `translated` and `source_lang`.
An enclosing Markdown code fence is allowed. The source must be a canonical code
in the pair or the configured extras. A routes to B, B routes to A, and extras
route to A. Quip computes the target locally. The legacy tuple parser
can guess a direction from plain text and is outside the provider path.

## Limits

The tests exercise the provider's parser with fixed strings. They cannot measure
model accuracy, fluency or meaning. A compatible letter is enough for mixed
messages such as “Hello, Иван!”. This can also let a name mask a wrong script.
The ranges cover common characters. Latin and Cyrillic alone cannot distinguish
languages within each group. Han alone is compatible with Chinese and Japanese.
Spanish and English use an additional word count heuristic that can misread quotes.

Exact copies of longer sentences fail. Single tokens, short Han, Kana or Hangul
strings and short capitalized names can pass unchanged. This allows some short
echoes and can reject longer names. Emoji alone can be preserved but cannot
replace a message containing letters.

## Synthetic review samples

| Scenario | Input and expected output | What was checked |
| --- | --- | --- |
| Neutral text | “Good morning, how are you?” → “Buenos días, ¿cómo estás?” | The Spanish output is accepted in both channel orders. No regional instructions enter a new conversation. |
| Regional example | “ほんまに？それ最高やん！” → “¿En serio? ¡Eso está de pinga!” | The informal example belongs to the saved legacy Spanish/Japanese profile. A neutral or unrelated pair excludes the example. |
| Voice fixture | “Hola, ¿cómo estás?” → “Привет, как дела?” | A quarter second of silence travels through Opus and WAV. The mock returns the transcript, translation and PCM. The test checks voice selection, duration, envelope and Ogg output. |

The samples are expectations written for regression tests. Neither the matrix nor the synthetic voice round trip evaluates a live model, pronunciation, dialect authenticity or translation accuracy across all 90 directions.
