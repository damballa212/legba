# Commands and permissions

Use commands in the destination you intend to change. The bot installation, permission to use Quip and an active language pair are separate steps. Follow the [operator guide](setup.md) for the first link.

| Who | Scope | Available controls |
| --- | --- | --- |
| Instance operator | Entire installation | Credentials, routes, enrollment policy, link management and per-chat settings in the panel |
| Discord owner or member with Administrator | Current server channel or thread | Redeem a code, select languages, pause, configure shared features and unlink |
| Telegram owner or administrator | Group or supergroup | Same shared controls. Some preferences apply to the current [forum topic](telegram-implementation.md#scope-and-limits). |
| Telegram private chat participant | Their own direct chat | Redeem a private code and configure their own conversation |
| Conversation participant | Linked destination | Help, translation status and personal language hint |

## Platform setup

- In Discord select the slash command `/setup` and supply the invitation in its `code` field. The bot must already have access to the channel. Reopen `/setup` without a code for the private menu.
- In Telegram open the group picker or use `/setup CODE` with an existing bot. For private use send `/start CODE`. Address `/setup@BotUsername` when several bots share the chat. Group commands may be visible.
- Choose **Elegir idiomas**, review the pair and confirm **Activar traducción**. Check **Diagnóstico** for available services. An expired button can be replaced by opening `/setup` again.

## Text commands

Both platforms accept `!quip` and the legacy `!aiadmin` prefix. Example codes are from the [language matrix](language-matrix.md). Commands affect the current conversation. A leading Discord channel mention can confirm the current channel. Quip rejects a different channel.

| English | Spanish | Effect |
| --- | --- | --- |
| `!quip help` | `!quip ayuda` | List common actions. |
| `!quip translation status` | `!quip traducción estado` | Check activation. The pair is displayed while enabled. |
| `!quip translation activate es ja` | `!quip traducción activar es ja` | Admins set Spanish ↔ Japanese. Supply both languages. |
| `!quip translation deactivate` | `!quip traducción desactivar` | Admins pause translation and mention answers. |
| `!quip language` | `!quip idioma` | Read your saved hint when history is on. |
| `!quip language fr` | `!quip idioma fr` | Correct your hint while history is on. It expires with your speaker record. |
| `!quip language forget` | `!quip idioma olvidar` | Delete your hint even with history off. Later messages can establish another one. |

`traduccion` also works without the accent. The command root determines the response language. On Discord, `!quip translation activate es ja ru` adds Russian as an input that translates into Spanish. Selecting a new pair in the setup menu replaces extra inputs. Telegram accepts two languages only.

## Optional features

Shared switches are for admins. Use `on`, `off` or `status` with English names and `activar`, `desactivar` or `estado` in Spanish.

| Enable | Spanish | Dependency |
| --- | --- | --- |
| `!quip assistant on` | `!quip asistente activar` | Active translation and a working text route |
| `!quip mentions on` | `!quip menciones activar` | Enable the assistant too, then mention the bot in a question |
| `!quip search on` | `!quip buscar activar` | Tavily key and assistant. The question may be sent to Tavily. Search failures allow an answer without web context. |

For tone and terms see [profiles and glossary commands](profiles.md). For voice and history, use **Voz** and **Privacidad** in `/setup`. Review [data sharing](privacy.md) before enabling them.

## Operator terminal

These commands run on the operator's host. In managed Docker use the [container command prefix](setup.md#local-docker-with-a-new-database) for commands that need the container's settings.

| Command | Action |
| --- | --- |
| `./quip setup`, `./quip panel` | Start the native panel and managed worker when configured. |
| `./quip docker`, `./quip stop` | Start or stop the managed Compose installation from the host. |
| `./quip access` | Renew the initial enrollment code in a private terminal. See [password recovery](setup.md#credentials-and-lifecycle) for an existing owner. |
| `./quip doctor` | Check local settings. Add `--online` for bot identities or `--provider` for the model catalog. |
| `./quip telegram` | Inspect Telegram configuration. Review [privacy and webhook changes](telegram-implementation.md) before adding flags. |
| `./quip invite telegram --link`, `./quip invite discord --link` | Create a private, single-use invitation. Omit `--link` for the code alone. |
| `./quip mode`, `./quip links` | Inspect enrollment policy and linked scopes. Keep IDs private. |
| `./quip unlink SCOPE` | Revoke the exact scope from `links`. Check [what remains](privacy.md#retention-and-purge). |
| `./quip run`, `./quip up` | Start just the worker with saved settings. |
| `./quip serve` | Start just the worker from [process settings](providers.md#direct-worker-settings). |
| `./quip import` | Import a previous launcher's settings after [backup](setup.md#upgrading-the-previous-launcher). |
