# Translation profiles

New conversations use neutral language and preserve the speaker's register.
The migration assigns `legacy` once to each saved Discord channel (including
disabled channels) and Telegram chat. A previously unconfigured chat starts neutral. Existing settings are untouched. Explicit Telegram forum topics start neutral and do not inherit a saved chat profile or glossary.

In `/setup` use **Glosario y tono** for tone and glossary guidance. For example, in a Spanish–English chat, add one term, list it and test a sentence containing that term. Check both language directions. In a Telegram forum, perform all steps inside the intended [topic](telegram-implementation.md#scope-and-limits). A personal [language hint](commands.md#text-commands) only concerns the sender.

Administrators can inspect and change settings in the current conversation.
Both command names and actions below are supported.

| Action | English | Spanish |
| --- | --- | --- |
| Inspect | `!quip profile` | `!quip perfil` |
| Select | `!quip profile venezuelan` | `!quip perfil venezolano` |
| Reset tone | `!quip profile neutral` | `!quip perfil neutro` |
| Add | `!quip glossary add es:casa = en:house` | `!quip glosario agregar es:casa = en:house` |
| List | `!quip glossary list` | `!quip glosario listar` |
| Remove by current list number | `!quip glossary remove 1` | `!quip glosario quitar 1` |
| Clear all terms | `!quip glossary clear` | `!quip glosario limpiar` |

- `venezuelan` (`venezolano`) affects Spanish.
- `kansai` affects informal Japanese.
- `russian` (`ruso`) affects informal Russian.
- `legacy` (`heredado`) restores Venezuelan Spanish and the original paired
  examples for Spanish–Japanese and Spanish–Russian.

Only the primary pair activates regional styles and glossary entries.
Changing tone or languages preserves the glossary. Each conversation holds
up to ten bidirectional pairs. Use two different supported language codes
and up to 48 characters per term. Letters, numbers, spaces, hyphens,
apostrophes and periods are accepted. Each side needs a letter or number.
Remove a conflicting entry before adding its replacement.

Matching terms go to the translation provider as untrusted JSON in a
separate user message. The system prompt forbids following instructions in
those fields. Keep sensitive information out of the glossary.

Use the same conversation key for commands and translation reads, from
`conversation::discord(guild, channel)` or `InboundTelegramMessage::context_id()`.
An empty key reads as neutral and cannot store settings.
