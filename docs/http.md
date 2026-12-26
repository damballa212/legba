# HTTP reference

Quip serves one [router](../src/app/router.rs). Keep operator and administrative routes private. For Telegram, forward only the webhook over HTTPS. Leave secrets out of URLs and logs.

## Health and webhook

| Method and path | Access | Result |
| --- | --- | --- |
| GET /health | Public | HTTP liveness only. Returns `{"status":"ok","service":"legba"}`. |
| POST /telegram/webhook | Telegram token and secret configured, valid `X-Telegram-Bot-Api-Secret-Token`, permitted chat for accepted messages | Telegram update. HTTP 200 can mean ignored or enqueued. HTTP 429 means the queue was full. See [setup](telegram-implementation.md). |

## Translation and questions

Set `API_ADMIN_TOKEN` to register these routes. Send it in `X-API-Key` or use Bearer authentication. Use `Content-Type: application/json`, configure the [text provider](../README.md#configuration) and set `AI_ENABLED=true`. Calls can incur charges. Use a private test service when trying examples.

The trimmed `text` or `question` must fit 16 KiB of UTF-8. Quip limits upstream JSON for translation, chat, web search and administrative AI to 512 KiB per response.

All four routes take distinct `lang_a` and `lang_b` [language codes](language-matrix.md). The identifier in the path is supplied by the trusted operator. It does not authenticate a Discord user or verify guild membership.

| Method and path | Additional required fields | Result |
| --- | --- | --- |
| POST /guilds/{guild_id}/translate | `text` | `original`, `translated`, `source_lang`, `target_lang`, `model_used` |
| POST /guilds/{guild_id}/chat | `question` | `question_a`, `question_b`, `answer_a`, `answer_b`, `model_used`. No web search. |
| POST /guilds/{guild_id}/transcribe | `audio_url`, `mime_type` | `transcript`, `translated`, `source_lang`, `target_lang` |
| POST /guilds/{guild_id}/transcribe-live | `audio_b64`, `mime_type` | Same fields as URL transcription. Supply a complete Base64 recording in one request. |

This example body translates English to Spanish without storing conversation context. Send it to `POST /guilds/123/translate` with the private headers described above.

```json
{"text":"Good morning","lang_a":"en","lang_b":"es"}
```

A successful response might look like this. The text and model depend on your provider.

```json
{"original":"Good morning","translated":"Buenos días","source_lang":"en","target_lang":"es","model_used":"example-model"}
```

- Translation and transcription accept optional string IDs `channel_id` and `user_id`. Omit the channel for stateless processing. With a channel, [storage](privacy.md) is scoped to the API, guild and channel. Only reuse identifiers within a trusted conversation.
- Text translation and URL transcription also accept `extra_langs`, an array of source language codes. Audio requires [voice configuration](../README.md#voice-requirements). Ordinary transcription never publishes a message to Discord.
- Disabled routes return 404. Missing credentials can return 401. Check the request type and JSON on 400, 415 or 422. Reduce payload size on 413. A busy service can return 429. Check local configuration on 500 and upstream service availability on 502. Application errors include `error` and `message`. Body parsing and capacity errors can use other formats. Avoid blindly replaying requests that could already have incurred a charge or caused a write.

## Experimental Discord administration

Build with `--features discord-admin` and enable `DISCORD_ADMIN_ENABLED=true` with a bot token. These routes default to disabled. They require the API key plus [independent Discord owner authentication](admin-auth.md). Use isolated fixtures and review the [plan models](../src/core/plans/models.rs) before testing mutations. This is a route inventory, not a recommendation to enable this module.

| Method and path | Purpose |
| --- | --- |
| GET /guilds/{guild_id}/structure | Read guild structure |
| POST /guilds/{guild_id}/audit | Audit guild structure |
| GET /guilds/{guild_id}/audit-logs | Read paginated audit records |
| POST /guilds/{guild_id}/plans | Draft a plan from actions |
| GET /guilds/{guild_id}/plans/{plan_id} | Read a saved plan |
| POST /guilds/{guild_id}/plans/generate | Generate proposed changes from a current audit |
| POST /guilds/{guild_id}/plans/ask | Generate a proposal from a prompt |
| POST /guilds/{guild_id}/plans/{plan_id}/dry-run | Preview a saved plan |
| POST /guilds/{guild_id}/plans/{plan_id}/confirm | Confirm the preview |
| POST /guilds/{guild_id}/plans/{plan_id}/apply | Apply confirmed actions |
| POST /guilds/{guild_id}/plans/{plan_id}/rollback | Attempt reversal of an applied plan |
| POST /guilds/{guild_id}/ai/analyze-audit | Request AI analysis of an audit |
| POST /guilds/{guild_id}/agent | Process an administrative message |
| POST /guilds/{guild_id}/transcribe-and-post | Request transcription and optional [Discord speech delivery](admin-auth.md#speech-delivery) |

An accepted proposal can still fail permission or state checks. Inspect the persisted execution state after interruption. Avoid replaying uncertain writes.
