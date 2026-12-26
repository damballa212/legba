# Quip on Discord

Quip translates messages in server channels after an administrator enables translation. It ignores bots and direct messages. No public HTTP endpoint is required.

## Setup

1. Create a Discord application and bot. Enable **Message Content Intent** in the Developer Portal. Install the bot on the server with the `bot` scope.
2. Limit the bot to a test channel. Grant **View Channel**, **Read Message History**, **Send Messages** and **Embed Links**. Add **Send Messages in Threads** only for threads. Leave **Administrator**, **Manage Channels**, **Manage Roles** and **Manage Messages** off.
3. Follow the [local setup](../README.md#quickstart) with stable Rust, Cargo and PostgreSQL. Keep the generated or existing `.env` private.
4. Set `DISCORD_BOT_TOKEN` and `DISCORD_GATEWAY_ENABLED=true`. Leave `API_ADMIN_TOKEN` unset and Telegram settings empty for Discord alone.
5. Configure text below, then run `cargo run --locked`. Startup applies migrations. Restart after environment changes.

## Providers and spending

Set `AI_ENABLED=true`, `AI_BASE_URL`, `AI_MODEL` and `OPENAI_API_KEY` for the same provider. The default endpoint is OpenRouter. See [configuration](../README.md#configuration) for translation overrides. Use a separate key for each different origin.

Set a spending limit with the provider and check usage after the first translation. Leave both fallback models unset to avoid additional paid attempts. Voice, longer prompts and web search can add charges. Review [what each provider receives](privacy.md#provider-routing) with participants before enabling a channel.

## Commands and first test

Use `!quip help` or `!quip ayuda`. The existing `!aiadmin` prefix also works. Run commands in the target channel. Members can check status. The server owner or a member with Administrator can change shared settings.

1. Run `!quip translation activate es ja` for Spanish and Japanese. Omitting both codes replaces the saved pair with `DISCORD_DEFAULT_LANG_A` and `DISCORD_DEFAULT_LANG_B` (initially `es` and `ja`). Append `ru` to translate Russian into Spanish. See [supported languages](language-matrix.md).
2. Check `!quip translation status` or `!quip traducción estado`. Send a short Spanish sentence and verify a Japanese reply.
3. Run `!quip translation deactivate` to stop automatic translation. Mentions work independently with a saved pair. They require both `!quip mentions on` and `!quip assistant on`. Use `!quip mentions off` to stop them. [Search](../README.md#conversation-preferences) is a separate opt-in.

## Voice and memory

For ordinary messages Quip translates the text and processes the first matching audio attachment separately. A mixed message can incur two translation requests plus transcription. If transcription is disabled or fails, the text can still be translated. Long translations and bilingual answers can span multiple replies.

For voice replies, add **Attach Files** and **Send Voice Messages**. Put `ffmpeg` on PATH and configure `WHISPER_BASE_URL`, `WHISPER_MODEL` and `WHISPER_API_KEY` for transcription. Inputs must fit both 10 MiB and 300 seconds. Quip posts the transcript and translation before attempting speech. Configure `TTS_BASE_URL`, `TTS_MODEL` and `TTS_API_KEY` only for [spoken replies](../README.md#voice-requirements).

`HISTORY_ENABLED=false` by default. Enabling it shares recent text and transcripts across channel participants and stores speaker language hints. Use `!quip language fr` to set your hint or `!quip language forget` to remove it. Events can still be recorded with history off. [Retention](privacy.md#retention-and-purge) defaults to seven days.

## Migration and rollback

Before upgrading Legba, back up the database and configuration securely. Keep the database, token names and [existing executable name](../README.md#legba-compatibility). Saved channels inherit the [legacy profile](profiles.md). Check explicit voice endpoints and `RETENTION_DAYS` before startup. The first cleanup can delete expired rows immediately.

Set `DISCORD_GATEWAY_ENABLED=false` and restart to disconnect Discord while preserving settings. For a release rollback, pause writes, test the previous binary and configuration against an isolated database copy and follow [database recovery](privacy.md#rollback) before resuming. Verify channel status and one translation.
