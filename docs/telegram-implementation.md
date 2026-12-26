# Quip on Telegram

Quip replies to messages through a webhook. **Allowed chats start translating Spanish and Russian automatically** when AI is enabled and no pair is saved. Override these defaults with `TELEGRAM_DEFAULT_LANG_A` and `TELEGRAM_DEFAULT_LANG_B`. Use two distinct [supported codes](language-matrix.md). Existing chat pairs take precedence. Start with one test chat.

## Setup

1. Create a bot with BotFather. For groups, allow ordinary messages to reach the bot by disabling group privacy for this bot and re-adding it if needed. Grant permission to send messages and, optionally, voice notes. No group administrator role is required.
2. Follow the [local setup](../README.md#quickstart) with stable Rust, Cargo and PostgreSQL. Keep the generated or existing `.env` private. Leave Discord tokens and `API_ADMIN_TOKEN` unset for Telegram alone.
3. Set `TELEGRAM_BOT_TOKEN` and a private `TELEGRAM_WEBHOOK_SECRET`. Keep `TELEGRAM_ALLOW_ALL_CHATS=false`. List numeric chat IDs in `TELEGRAM_ALLOWED_CHAT_IDS`, separated by commas, preserving minus signs. An empty list blocks all chats. Setting the switch to true bypasses the list.
4. Put only trusted numeric user IDs in `TELEGRAM_ADMIN_USER_IDS`, separated by commas. They can change shared settings in every allowed chat. An empty list grants nobody that access. Telegram group roles do not grant it.
5. Configure text below and run `cargo run --locked`. Startup applies migrations. Restart after environment changes.
6. Expose only `POST /telegram/webhook` over public HTTPS. Register that endpoint with Telegram's `setWebhook`, passing the same secret as `secret_token`. Forward the `X-Telegram-Bot-Api-Secret-Token` header unchanged. Quip uses no polling. A successful webhook response confirms receipt. Check actual [delivery](delivery.md) in the chat.

## Providers and spending

Set `AI_ENABLED=true`, `AI_BASE_URL`, `AI_MODEL` and `OPENAI_API_KEY` for the same provider. The default endpoint is OpenRouter. See [configuration](../README.md#configuration) for translation overrides. Use a separate key for each different origin.

Set a spending limit with the provider and check usage before expanding the chat list. Leave both fallback models unset to avoid additional paid attempts. Voice, longer prompts and web search can add charges. Tell participants [which services receive their messages](privacy.md#provider-routing).

## Commands and first test

Use `!quip help` or `!quip ayuda`. The existing `!aiadmin` prefix also works. Language selection and translation status apply to the whole chat.

- Anyone can run `!quip translation status` or `!quip traducción estado`. With the example defaults in a new chat, send a short Spanish sentence and verify a Russian reply to the original message.
- Listed administrators can run `!quip translation activate es ja` to switch to Japanese or `!quip traducción activar es ru` to restore Russian. Supply exactly two distinct [language codes](language-matrix.md). Use `!quip translation deactivate` to pause translation without erasing the pair.
- Mention answers require both `!quip mentions on` and `!quip assistant on` and a successful startup username lookup via `getMe`. Use `!quip mentions off` to stop them independently. [Search](../README.md#conversation-preferences) is a separate opt-in.

## Scope and limits

Chat access, administrator IDs, language pair and translation activation apply across topics. Pausing translation affects all topics. When Telegram marks a message as a topic message and supplies a positive thread ID, Quip replies in that topic. Each such topic has separate history, language hints, assistant and search switches, profile, glossary, delivery tracking and queue ordering. Other messages use chat scope. Older chat records remain there. New topics start neutral with assistant features off.

Quip handles text and voice notes. A voice caption is translated together with the transcript, or on its own when audio is unavailable. Captions cannot run commands. Written replies split at up to 4,096 UTF-16 units, with translations or answers first. Delivery stops on the first failed part. Review [partial sends](delivery.md) before retrying.

## Voice and memory

For voice notes, put `ffmpeg` on PATH and set `WHISPER_BASE_URL`, `WHISPER_MODEL` and `WHISPER_API_KEY`. Inputs must fit both 10 MiB and 300 seconds. Quip sends the transcript and translation as text first. Set `TTS_BASE_URL`, `TTS_MODEL` and `TTS_API_KEY` only for [translated voice notes](../README.md#voice-requirements).

`HISTORY_ENABLED=false` by default. Enabling it shares recent text and transcripts among participants in the same conversation and stores speaker language hints. Set yours with `!quip language fr` or remove it with `!quip language forget`. Events can still be recorded with history off. [Retention](privacy.md#retention-and-purge) defaults to seven days.

## Migration and rollback

Before upgrading Legba, back up the database and configuration securely. Keep the database, token names and webhook registration. Saved chats inherit the [legacy profile](profiles.md). Chats using implicit defaults stay neutral. Check explicit voice endpoints and `RETENTION_DAYS` before startup. The first cleanup can delete expired rows immediately.

To disconnect one chat, keep `TELEGRAM_ALLOW_ALL_CHATS=false`, remove its ID and restart. Saved settings remain. For a release rollback, pause writes, test the previous binary and configuration against an isolated database copy and follow [database recovery](privacy.md#rollback). Restore the previous webhook registration if changed and verify a reply.
