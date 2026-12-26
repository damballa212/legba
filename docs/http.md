# HTTP reference

This inventory covers the worker [router](../src/app/router.rs). Keep operator routes private. Telegram polling requires no inbound endpoint. Only forward the webhook for legacy installations. Leave secrets out of URLs and logs.

The optional [operator panel](setup.md) uses a separate private listener. Its `GET /state` reports enrollment status. Its `POST /api` requires a matching local origin, `X-Quip: panel` and JSON. Operations after login require a session bearer token. Never proxy these routes publicly or log their bodies.

| Listener | Default address | How to check |
| --- | --- | --- |
| Worker | `127.0.0.1:8080` | `curl -fsS http://127.0.0.1:8080/health` on the worker host or inside its container |
| Panel | `127.0.0.1:8787` | Visit the [local panel](setup.md#open-and-configure). Managed Compose publishes the panel port only for the bot. |

Panel login, chat invitations and the worker API token are separate credentials. HTTP calls return data to the caller. They cannot authorize a platform chat or send a reply on its behalf.

## Health and webhook

| Method and path | Access | Result |
| --- | --- | --- |
| GET /health | Public | HTTP liveness only. Returns `{"status":"ok","service":"legba"}`. |
| POST /telegram/webhook | Telegram token and secret configured, valid `X-Telegram-Bot-Api-Secret-Token`, link required for translation | Telegram update. HTTP 200 can mean ignored or enqueued. HTTP 429 means the queue was full. See [setup](telegram-implementation.md). |

## Translation and questions

Set `API_ADMIN_TOKEN` to register these four routes. The historical token name refers to the private HTTP service. It grants no Discord permissions. Send it in `X-API-Key` or use Bearer authentication. Use `Content-Type: application/json`, configure the [text provider](../README.md#configuration) and set `AI_ENABLED=true`. Calls can incur charges. Use a private test service when trying examples.

The trimmed `text` or `question` must fit 16 KiB of UTF-8. Quip limits upstream JSON for translation, chat and web search to 512 KiB per response.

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
- Text translation and URL transcription also accept `extra_langs`, an array of source language codes. The chat route accepts a question without conversation IDs. A caller-supplied `username` grants no permissions.
- Both transcription routes require [voice configuration](providers.md#voice-notes). The [audio reader](../src/core/audio.rs) accepts HTTPS attachment URLs under `/attachments/` on `cdn.discordapp.com` or `media.discordapp.net` with no credentials or custom port. Treat signed URLs as private.
- For `transcribe-live`, Base64-encode one complete recording. This route has no streaming protocol or extra source languages. Send the actual MIME type, for example `audio/ogg`, `audio/webm`, `audio/wav`, `audio/mpeg`, `audio/flac` or `audio/mp4`. The decoded recording must be nonempty, at most 10 MiB and at most 300 seconds long.

## Errors and retries

- Disabled routes return 404. Missing credentials can return 401. Check the request type and JSON on 400, 415 or 422. Reduce payload size on 413. A busy service can return 429. Check local configuration on 500 and upstream service availability on 502. Application errors include `error` and `message`. Body parsing and capacity errors can use other formats. Avoid blindly replaying requests that could already have incurred a charge or caused a write.
