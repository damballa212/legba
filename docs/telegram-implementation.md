# Quip on Telegram

Quip translates messages in allowed Telegram chats using a webhook. It replies to the original message and leaves it in place. Spanish and Russian are the default pair.

## Setup

1. Complete the [local setup](../README.md#quickstart) and [enable the text provider](../README.md#configuration). Telegram works with the Discord Gateway disabled.
2. Set `TELEGRAM_BOT_TOKEN` and `TELEGRAM_WEBHOOK_SECRET`. Set `TELEGRAM_ALLOWED_CHAT_IDS` to a comma-separated list of numeric chat IDs, preserving any minus signs.
3. Keep `TELEGRAM_ALLOW_ALL_CHATS=false` to use the list. An empty list admits no chats by default. Setting this flag to `true` admits every chat regardless of the list.
4. Set `TELEGRAM_ADMIN_USER_IDS` to comma-separated numeric user IDs authorized to change languages across all allowed chats. An empty list blocks all changes. Telegram group roles do not grant this permission.
5. Start Quip with these settings. Register the public HTTPS URL ending in `/telegram/webhook` through Telegram's `setWebhook`. Set `secret_token` to the same value as `TELEGRAM_WEBHOOK_SECRET`. Quip checks the `X-Telegram-Bot-Api-Secret-Token` header on incoming POST requests.

Quip receives updates through the webhook only. Allow the bot to receive ordinary messages and send replies. Check group privacy settings and allow voice notes if you want synthesized replies. A successful webhook response acknowledges receipt. Processing runs in the background and delivery can still fail.

To stop processing a chat, set `TELEGRAM_ALLOW_ALL_CHATS=false`, remove its ID from the allowed list and restart Quip. This preserves the saved pair and existing records. See [retention and purge](privacy.md#retention-and-purge).

## Chat commands

Any participant in an allowed chat can check status. Only listed users can change shared settings. English and Spanish roots select the reply language.

| Command | Result |
| --- | --- |
| `!aiadmin translation status` | Show the saved pair or the default `es` and `ru`. |
| `!aiadmin translation activate es ja` | Save Spanish and Japanese for this chat. Both language codes are required. |
| `!aiadmin translation deactivate` | Stop automatic translation without clearing the pair. |
| `!aiadmin traduccion activar es ru` | Set the pair back to Spanish and Russian. |

Spanish aliases include `traduccion` and `traducción`, with `activar`, `desactivar` and `estado`. Telegram has no channel selector or extra languages. Chat access is controlled by the environment settings above.

## Message handling

- **Text** receives a compact translation with a language flag or a globe. With the default pair, Spanish gets a Russian reply and Russian gets a Spanish reply.
- **Voice notes** require [ffmpeg and a transcription provider](../README.md#voice-requirements). The input limits are 10 MiB and 300 seconds. Quip sends the transcript and translation as text and can send a translated voice note when speech synthesis and conversion succeed.
- **Mentions** such as `@BotUsername question` request a bilingual answer after both [mention switches](../README.md#conversation-preferences) are enabled. Quip looks up its username with `getMe` at startup. If the lookup fails, mention detection is unavailable.
- **Bot messages** are ignored. Quip truncates long text replies to 4,096 UTF-16 units, including an ellipsis. Translation replies use `reply_parameters.message_id` and `disable_notification=true`.

Translation history is off by default. When enabled, the entire chat shares context, including messages from different participants. Review [what providers receive](privacy.md#provider-routing) before enabling voice, search or history.

The [webhook handler](../src/interfaces/telegram/mod.rs) reads the chat pair from PostgreSQL and uses the default only if no pair exists. A failed lookup stops processing. The [command parser](../src/interfaces/telegram/commands.rs) handles changes. The [Telegram client](../src/core/telegram/client.rs) downloads voice notes and sends replies.
