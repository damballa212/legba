# Translation privacy

**History is off by default.** With AI enabled, current messages still leave Quip for processing. Tell participants which services receive their text and voice, who can see replies and how long records are kept. Review each provider's retention, training, regional processing and deletion terms for the account and model you use. Quip cannot enforce those terms.

## Provider routing

| Recipient | Data sent and controls |
| --- | --- |
| Discord and Telegram | Originals stay on the platform. Replies can contain translated text, transcripts, generated speech, author information and bilingual questions and answers. Anyone with access to the conversation may see them. Limit channel permissions and [Telegram chat access](telegram-implementation.md#setup). |
| Primary text provider | Receives the message or transcript, language instructions and, when enabled, recent translation pairs and a sender language hint. Bilingual chat sends the question and any search context. The default AI endpoint is OpenRouter, which can route requests to an upstream model provider. Review both policies. |
| Alternative text providers | Up to two configured fallbacks can receive the same prompt after a failed attempt. This includes history or search context when present. Leave fallback models unset to keep requests on the primary route. |
| Transcription provider | Receives decoded WAV audio and model settings. The text provider then receives the transcript. One [configured transcription route](providers.md#voice-notes) handles audio, including when only a written reply is requested. |
| Speech provider | Receives translated text, model and voice settings to generate speech. Leave `TTS_BASE_URL` empty to disable synthesis. |
| Tavily | Receives the question when `TAVILY_API_KEY` is set and search is enabled for the conversation. Search results may then go to the text providers. Leave the key unset to disable search. |

Use HTTPS and keep secrets out of URLs, logs and source control. [Provider settings](../src/core/config.rs) accept HTTP or HTTPS base URLs without embedded credentials, query strings or fragments. Explicit keys take precedence. Inheritance requires an identical scheme, host and effective port. Different paths on that origin can share a key.

- Translation can inherit the shared AI key. Fallbacks check the shared AI key first, then the translation key. When AI is enabled, an invalid primary route, a configured fallback model without a usable route or a voice URL without matching credentials prevents startup.
- Transcription and speech require explicit service URLs. Leave `WHISPER_BASE_URL` empty to disable transcription. Each service can inherit a key only from translation. For a different origin, provide the corresponding `WHISPER_API_KEY` or `TTS_API_KEY` to use that service.
- The [text client](../src/core/translation/providers.rs) uses native Gemini requests for `gemini-` models on the HTTPS Google Generative Language endpoint at the root, `/v1` or `/v1beta`. Other routes use the configured chat completions endpoint. A model name alone does not change the destination.

## Local records

The [operator panel](setup.md) shows linked destination IDs, settings, glossary entries and aggregate translation counts and latency. It never requests message history. Credentials and the local encryption key are stored outside PostgreSQL. Protect the operator directory and its backups separately from database dumps.

| PostgreSQL table | New records |
| --- | --- |
| `translation_events` | With or without history, Quip can record a conversation key, platform, source type, languages, model, outcome, latency, event ID and timestamp. New events omit message content, user and message IDs, display names and raw errors. Conversation keys can still identify a chat. |
| `translation_history` | With history enabled for the link or `HISTORY_ENABLED=true` for the HTTP service, accepted source text or transcripts and their translations are stored together. Quip prunes to eight pairs per conversation after writes. Prompts include up to five recent complete pairs within a combined 4,096-byte UTF-8 budget, excluding the current message. |
| `translation_speakers` | With history enabled, Quip can store a sender ID, language and last-seen time per conversation. New writes omit display names. |

History is shared across participants in a conversation. Discord and HTTP API keys are scoped separately by platform, guild and channel. Telegram uses the chat ID and adds the thread ID for [explicit forum topics](telegram-implementation.md#scope-and-limits). An API translation without a usable channel ID skips all three tables. Restrict access to the operator API because callers supply conversation identifiers.

The translation tables do not store audio. The separate profile and assistant settings persist until changed or deleted. Matching glossary terms can accompany the message to text providers. Use fictional terms when testing. Operational logs can contain identifiers, timing and provider diagnostics. Restrict access and set separate retention for logs, backups, chat settings and any [legacy records](deployment.md#upgrading-from-older-builds).

The [written delivery journal](delivery.md) also stores conversation and message identifiers, a claim ID, state and timestamps, even with history disabled. Old chat-level records stay at chat scope. Include both old and topic-specific keys in retention reviews.

## Retention and purge

The database stores destination IDs, enrollment type, settings and a link version. Invitation rows contain a digest, platform and expiry. Redemption deletes the row. Expired codes are rejected immediately and cleaned up hourly or on new issuance. Keep invitation links private. Telegram group commands may be visible to participants.

In **Privacidad**, admins can shorten the instance window for their channel or entire Telegram chat, including its topics. The limit applies to history, speakers, events and delivery tracking. Unlinking removes the link and its custom window. Any remaining records then use the instance window. Saved languages, assistant switches and glossary entries can survive unlinking. Unlinking does not erase earlier records or cancel a request already sent.

`RETENTION_DAYS` defaults to **7** and accepts integers from **1 to 365**. Invalid values prevent startup. History reads exclude expired records. The [server](../src/main.rs) schedules a [transactional purge](../src/core/translation/history.rs) immediately after startup migrations and hourly thereafter, even with history disabled. It removes history and events by `created_at` and speakers by `seen_at`. Downtime or failed sweeps can delay deletion. Check for `conversation retention sweep failed` and verify expired row counts after recovery.

The [privacy migration](../migrations/202612250001_translation_privacy.sql) leaves existing data in place. Older events may contain text and identities. Turning history off stops context reads and writes. Unexpired rows can become available again if history is re-enabled.

### Immediate deletion

For an authorized erasure, pause writers and confirm database identity, scope and backup policy. Use stored keys, including any legacy identifiers. Current keys are `telegram:<chat>`, `telegram:<chat>:topic:<id>`, `discord:<guild byte length>:<guild>:<channel>` and `api:<guild byte length>:<guild>:<channel>`.

1. For conversation records, count matching rows by `channel_id` in `translation_history`, `translation_speakers`, `translation_events` and `message_delivery`. Include all relevant topics. History pairs have no user-level filter. A conversation purge affects all participants.
2. In a transaction delete only the records within the authorized scope and verify counts before committing. Roll back on any mismatch. Removing delivery claims can allow a late duplicate reply.
3. Review links, profiles, assistant settings, glossary terms and legacy records separately. Pausing translation, forgetting a language hint and unlinking each have a narrower effect.

Handle copies on platforms, with providers and in backups separately. Purging Quip's tables does not retract replies or erase those copies.

## Rollback

Before upgrading or shortening retention, review the cutoff and preserve a protected recovery point under your backup policy. The first sweep can delete old records immediately.

- To stop saving bot context, turn off history under `/setup`. For HTTP, set `HISTORY_ENABLED=false` and restart Quip. To stop translation and bilingual AI requests, set `AI_ENABLED=false` and restart. Restore the previous valid retention setting to change future sweeps. Increasing it cannot recover deleted rows.
- For a binary rollback, pause writes and test the previous release against an isolated, compatible database copy. The migration allows null event input and speaker names. Restoring the old constraints can fail on newer rows. Use a compatible pre-upgrade snapshot if necessary, reconcile later writes and respect prior erasure requests before resuming traffic. Older code may resume storing content.

## Duplicate suppression

The [delivery journal](delivery.md) retains a scoped conversation ID, the platform message ID, a claim identifier, state and timestamp. It contains no message text. It follows the same expiry window even if conversation memory is disabled. Include `message_delivery` when handling an authorized erasure, and consider the risk of accepting a replay after deletion. Profile and assistant preferences have a separate lifetime and are keyed by conversation.
