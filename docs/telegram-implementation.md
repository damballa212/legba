# Quip on Telegram

Quip translates messages in allowed Telegram chats using a webhook. It replies to the original message and leaves it in place. Spanish and Russian are the default pair.

## Setup

1. Complete the [local setup](../README.md#quickstart) and [enable the text provider](../README.md#configuration). Telegram works with the Discord Gateway disabled.
2. Set `TELEGRAM_BOT_TOKEN` and `TELEGRAM_WEBHOOK_SECRET`. Set `TELEGRAM_ALLOWED_CHAT_IDS` to a comma-separated list of numeric chat IDs, preserving any minus signs.
3. Keep `TELEGRAM_ALLOW_ALL_CHATS=false` to use the list. An empty list admits no chats by default. Setting this flag to `true` admits every chat regardless of the list.
4. Start Quip with these settings. Register the public HTTPS URL ending in `/telegram/webhook` through Telegram's `setWebhook`. Set `secret_token` to the same value as `TELEGRAM_WEBHOOK_SECRET`. Quip checks the `X-Telegram-Bot-Api-Secret-Token` header on incoming POST requests.

Quip receives updates through the webhook only. The bot must receive ordinary messages in the chat for automatic translation.

## Chat commands

Any participant in an allowed chat can use these commands. Replies are in Spanish.

| Command | Result |
| --- | --- |
| `!aiadmin translation status` | Show the saved pair or the default `es` and `ru`. |
| `!aiadmin translation activate es ja` | Save Spanish and Japanese for this chat. Both language codes are required. |
| `!aiadmin traduccion activar es ru` | Set the pair back to Spanish and Russian. |

Spanish aliases include `traduccion` and `traducción`, with `activar` and `estado`. Telegram has no `deactivate` command, channel selector or extra languages. Chat access is controlled by the environment settings above.

## Message handling

- **Text** receives a compact translation with a language flag or a globe. With the default pair, Spanish gets a Russian reply and Russian gets a Spanish reply.
- **Voice notes** go through transcription and translation. Quip sends the transcript and translation as text and can send a translated voice note when speech synthesis and conversion succeed.
- **Mentions** such as `@BotUsername question` request a bilingual answer. Quip looks up its username with `getMe` at startup. If the lookup fails, mention detection is unavailable.
- **Bot messages** are ignored. Translation replies use `reply_parameters.message_id` and `disable_notification=true`.

The [webhook handler](../src/interfaces/telegram/mod.rs) reads the chat pair from PostgreSQL and falls back to the default if the lookup fails or no pair exists. The [command parser](../src/interfaces/telegram/commands.rs) handles changes. The [Telegram client](../src/core/telegram/client.rs) downloads voice notes and sends replies.
