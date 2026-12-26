# Text, voice and search providers

The operator controls where data goes. Chat admins choose among configured routes and opt in to individual features. Review [who receives each request](privacy.md#provider-routing) before connecting a real chat. Set provider budgets separately. Catalog entries, presets and reasoning levels carry no price guarantee.

## Choosing a model

1. In **Proveedores → Principal**, select the destination first. For a custom service choose **Personalizado** and enter a trusted HTTPS API base, including its version path. Quip adds the operation path.
2. Choose a shortcut or use **Otro modelo** for an exact ID. For example the OpenAI shortcut **GPT-6.2 Sol** corresponds to `gpt-6.2-sol`. For another service use its own catalog and naming scheme. Quip sends the ID as selected.
3. Set reasoning, provide the credential and enable AI. Save and reconnect. Service changes can interrupt pending work. A blank credential field keeps its saved value.
4. Check the model in the heading and the chat's provider selection. **Consultar catálogo** loads a searchable list on demand. OpenRouter has a public list. Other catalogs use saved HTTPS settings and credentials. **Verificar modelo guardado** checks whether the saved ID appears. Neither sends a chat message. A listed model can still reject generation, structured responses or a particular reasoning setting.
5. In an authorized test chat, translate a short invented sentence. Check the reply, activity and provider usage. A local preview uses fixtures and cannot test billing, permissions or delivery.

For example, to keep translation and transcription on one OpenAI account, select OpenAI for the primary route, save its key there, then choose the OpenAI transcription preset with no separate audio key. Verify both destinations and [enable transcription in the chat](#voice-notes). Changing the text model alone leaves audio unchanged.

### Saved and effective settings

The panel skips dotenv, reads supported process settings and applies saved overrides. Removing a stored credential can suppress an inherited environment value for that setting. Use **Cambiar** to rotate a key. When moving a service, replace its old explicit key or select **Eliminar credencial guardada** and check whether a suitable key can be inherited.

| Service | If its own credential is absent |
| --- | --- |
| Primary translation and bilingual answers | Use the shared AI key on the same origin. The model and URL independently inherit missing values from **Avanzado**. |
| Each backup | Try the shared AI key first, then the effective translation key, each on a matching origin. An omitted URL defaults to the shared AI base. |
| Transcription or speech | Require an explicit service URL. Only the effective translation key can be inherited, on the same origin. |
| Web search | Requires its own Tavily key and permission in the conversation. |

An origin includes scheme, host and effective port. Different paths on one origin may share credentials. A model prefix never redirects a request. Keep keys out of URLs. The [worker configuration](../src/core/config.rs) rejects embedded credentials, fragments and query strings in provider bases. With AI enabled, incomplete configured routes can prevent startup.

## Reasoning and retries

Quip requests structured translations containing `source_lang` and `translated`, then validates the result and derives the target [locally](language-matrix.md). A compatible provider must support the request and response format. Most routes use `/chat/completions`. Native Gemini requests require a `gemini-` model on the HTTPS Google Generative Language endpoint at its root, `/v1` or `/v1beta`.

For routes that use the [reasoning request format](../src/core/translation/providers.rs), the primary preference works as follows.

| `TRANSLATION_REASONING_EFFORT` | Translation | Bilingual answers |
| --- | --- | --- |
| `low` (default) | Low | Low |
| `medium` (**Medio**) | Medium | Medium |
| `none` | Off where supported. Quip keeps low for GPT-6 Astra and Sol IDs. | Low |

**Respaldos** allows two additional text routes. Automatic selection tries the primary first and skips duplicate endpoint/model pairs. A failed request or invalid translation can send the same content to the next route. Backups use low reasoning where applicable. Choosing one route in a chat pins it and disables fallback to the others. Leave backup models unset to avoid sending data to additional services.

The text chain has a shared 15-second budget. Each reasoning route gets up to eight seconds and other routes up to five. Within that time Quip can retry once after a connection failure or an HTTP 429 with absent or zero `Retry-After`. Retries and fallback may increase cost. Platform delivery has [separate rules](delivery.md).

## Voice notes

1. In **Proveedores → Voz y búsqueda → Transcripción**, choose **GPT-Transcribe · OpenAI** or configure a compatible provider. The OpenAI preset uses `https://api.openai.com/v1` and `gpt-transcribe`. Check the audio credential before saving, especially after switching providers.
2. In **Chats**, select an active conversation. In **General**, enable **Transcribir notas de voz**. Leave **Respuestas de voz** off for written replies. In the platform's `/setup` menu use **Voz → Transcribir audio**.
3. To retain conversation context, separately enable **Privacidad → Guardar historial** with participants' consent. Transcription works with history disabled. See [retention](privacy.md#retention-and-purge).
4. For optional spoken output configure speech synthesis, a voice and platform permissions, then enable spoken replies. Check the written response first. Speech can fail independently.

Quip accepts recordings up to 10 MiB and 300 seconds. FFmpeg converts input to mono 16 kHz WAV. The transcription client posts a file to `/audio/transcriptions`. For `gpt-transcribe` it extracts `text` from JSON. Other compatible models use a text response. No second transcription provider is tried. The speech client requests PCM from `/audio/speech` and uses FFmpeg with libopus to encode the reply.

## Direct worker settings

For `legba serve` supply process variables through a protected service configuration. The [template](../.env.example) lists placeholders. A blank model or key does not provision a service. Use [guided setup](setup.md) for the panel and [deployment](deployment.md) for stored state.

| Setting | Purpose |
| --- | --- |
| `DATABASE_URL` | Required PostgreSQL connection with migration permissions. `POSTGRES_PASSWORD` belongs to Compose and is generated by the managed launcher. |
| `APP_HOST`, `APP_PORT` | Worker listener, default `127.0.0.1:8080`. `PORT` is a port fallback. The panel has its own listener. |
| `RUST_LOG` | Log filter, default `info`. Protect diagnostics and identifiers. |
| `DISCORD_BOT_TOKEN`, `DISCORD_GATEWAY_ENABLED` | A token enables Gateway unless explicitly disabled. Enabling Gateway requires a token. |
| `TELEGRAM_BOT_TOKEN`, `TELEGRAM_WEBHOOK_SECRET` | A token alone selects polling. A secret with the token selects the [legacy webhook](telegram-implementation.md#migration-and-rollback). |
| `API_ADMIN_TOKEN` | Registers private [HTTP operations](http.md). Independent of the panel password and platform admins. |
| `AI_ENABLED` | Defaults to `false`. Enable for translation and bilingual questions. |
| `AI_BASE_URL`, `AI_MODEL`, `OPENAI_API_KEY` | Shared service. Legacy defaults are `https://openrouter.ai/api/v1` and `openai/gpt-4o-mini`. Supply a key for the actual endpoint, regardless of the variable name. |
| `TRANSLATION_BASE_URL`, `TRANSLATION_MODEL`, `TRANSLATION_API_KEY` | Primary overrides for translation and bilingual answers. See [reasoning](#reasoning-and-retries) for `TRANSLATION_REASONING_EFFORT`. |
| `TRANSLATION_FALLBACK_BASE_URL`, `TRANSLATION_FALLBACK_MODEL`, `TRANSLATION_FALLBACK_API_KEY` | First optional backup. Set a model to include the route. |
| `TRANSLATION_FALLBACK2_BASE_URL`, `TRANSLATION_FALLBACK2_MODEL`, `TRANSLATION_FALLBACK2_API_KEY` | Second optional backup. Check credential inheritance above. |
| `WHISPER_BASE_URL`, `WHISPER_MODEL`, `WHISPER_API_KEY` | Audio input. The template selects `gpt-transcribe`. Omitting the model in a direct deployment retains the legacy `whisper-1` default. An empty URL disables the service. |
| `TTS_BASE_URL`, `TTS_MODEL`, `TTS_API_KEY` | Spoken output. Default model `tts-1`. An empty URL disables synthesis. |
| `TTS_VOICE`, `TTS_VOICES` | Default voice and language overrides such as `ja=nova,ru=onyx`. Confirm voice availability with the provider. A chat voice selection overrides this mapping. |
| `TAVILY_API_KEY` | Enables the search integration for opted-in assistant requests. |
| `HISTORY_ENABLED`, `RETENTION_DAYS` | HTTP history defaults off. Linked chats use individual switches. Instance retention defaults to seven days, valid range 1–365. |

For request formats see the [text client](../src/core/translation/providers.rs) and [voice client](../src/core/voice.rs). For mismatched models, credentials or missing replies see [troubleshooting](troubleshooting.md).
