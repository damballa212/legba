# Translation profiles

New conversations use neutral language and preserve the speaker's register.
The migration assigns `legacy` once to each saved Discord channel (including
disabled channels) and Telegram chat. A chat using implicit defaults has no
saved configuration and stays neutral. Existing settings are untouched.

Administrators can inspect and change settings in the current conversation.
Both command names and actions below are supported.

| Action | English | Spanish |
| --- | --- | --- |
| Inspect | `!aiadmin profile` | `!aiadmin perfil` |
| Select | `!aiadmin profile venezuelan` | `!aiadmin perfil venezolano` |
| Reset tone | `!aiadmin profile neutral` | `!aiadmin perfil neutro` |
| Add | `!aiadmin glossary add es:casa = en:house` | `!aiadmin glosario agregar es:casa = en:house` |
| List | `!aiadmin glossary list` | `!aiadmin glosario listar` |
| Remove by current list number | `!aiadmin glossary remove 1` | `!aiadmin glosario quitar 1` |
| Clear all terms | `!aiadmin glossary clear` | `!aiadmin glosario limpiar` |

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
`conversation::discord(guild, channel)` or `telegram_context_id(chat_id)`.
An empty key reads as neutral and cannot store settings.
