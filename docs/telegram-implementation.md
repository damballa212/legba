# Telegram ES/RU Companion Bot Implementation

## Goal

Add Telegram support to the existing Rust backend for a private group with two people and the bot. The bot translates Spanish and Russian text/voice messages in place without deleting originals.

This is not a port of the Discord administration product. Discord-specific guild, category, channel, role, permission, plan, and rollback behavior stays Discord-only.

## UX

- Incoming Spanish text gets a reply containing only the Russian translation:
  `🇷🇺 <translation>`
- Incoming Russian text gets a reply containing only the Spanish translation:
  `🇪🇸 <translation>`
- Voice messages are downloaded from Telegram, transcribed with the existing Whisper path, translated, then replied to with:
  - compact text transcript/translation
  - generated translated voice message when TTS succeeds
- The original user message is never deleted.
- Telegram replies use `reply_parameters.message_id` so the translation remains attached to the original message.
- Translations are sent with `disable_notification=true` to avoid doubling notification sound.

## Telegram API Facts Used

Source: Telegram Bot API, checked on 2026-06-23.

- Updates are received either by `getUpdates` or webhooks, not both. This backend uses webhooks because it already exposes Axum HTTP routes.
- `setWebhook` can include `secret_token`; Telegram then sends it in the `X-Telegram-Bot-Api-Secret-Token` header.
- `sendMessage` accepts `chat_id`, `text`, `disable_notification`, and `reply_parameters`.
- Voice files are exposed as `Message.voice.file_id`.
- `getFile` resolves a `file_id` to a `file_path`.
- Bot file downloads use `https://api.telegram.org/file/bot<TOKEN>/<file_path>`.
- `sendVoice` is the correct method for voice-note output. Telegram expects OGG/Opus, MP3, or M4A for voice-style playback.

## Backend Shape

New modules:

- `src/core/telegram/models.rs`
  - JSON types for `Update`, `Message`, `Chat`, `User`, `Voice`, and `File`.
- `src/core/telegram/client.rs`
  - Minimal `reqwest` wrapper for `getFile`, file download, `sendMessage`, and `sendVoice`.
- `src/core/telegram/mod.rs`
  - Public exports and pure helpers for formatting and message extraction.
- `src/interfaces/telegram/mod.rs`
  - Axum webhook handler.

Router:

- Add `POST /telegram/webhook`.
- This route is not protected by `API_ADMIN_TOKEN`.
- It is protected by Telegram's webhook secret header.

Config:

- `TELEGRAM_BOT_TOKEN` optional. Telegram route returns a config error if invoked without it.
- `TELEGRAM_WEBHOOK_SECRET` required when handling the webhook.
- `TELEGRAM_ALLOWED_CHAT_IDS` optional comma-separated allowlist. Empty means no allowlist.
- Default Telegram language pair is fixed to `es` and `ru`.

## Security Rules

- Reject webhook requests without exact `X-Telegram-Bot-Api-Secret-Token`.
- If `TELEGRAM_ALLOWED_CHAT_IDS` is configured, ignore or reject all other chat IDs.
- Ignore messages sent by bots to prevent loops.
- Do not log bot tokens, file download URLs, or message bodies at high detail.
- Do not delete user messages.
- Keep Telegram output plain text. No `parse_mode` is needed for the compact emoji format.

## Reused Existing Code

- `core::translation::prompt::build_messages`
- `core::translation::history::{get_history, get_speakers, push_history, update_speaker}`
- `interfaces::http::translate::{call_with_fallback, parse_translation_response}`
- `interfaces::http::transcribe::call_whisper`
- Audio TTS/OGG conversion extracted from `interfaces::http::transcribe` into reusable public-in-crate helpers.

## Tests

Required focused tests:

- Parse Telegram text update into a translatable inbound message.
- Ignore bot-authored messages.
- Format compact translations as `🇷🇺 ...` and `🇪🇸 ...`.
- Verify webhook secret acceptance/rejection.
- Verify allowed chat ID parsing and matching.
- Verify Telegram `sendMessage` payload includes `reply_parameters` and `disable_notification`.

Network calls to Telegram and AI providers are not made in tests.
