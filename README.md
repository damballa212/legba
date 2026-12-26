# Quip

[Discord setup](docs/discord.md) · [Telegram setup](docs/telegram-implementation.md) · [Operations](docs/deployment.md) · [HTTP reference](docs/http.md) · [Synthetic demo](docs/demo.md) · [Beta notes](docs/beta.md) · [Contributing](CONTRIBUTING.md)

**Beta candidate.** The guides below describe this checkout. Use the same revision for source, migrations and examples. The [beta notes](docs/beta.md) cover risks and recovery.

Quip helps people who speak different languages follow the same conversation in Discord and Telegram. It translates eligible messages automatically using a language pair saved in PostgreSQL.

- **Discord** translates in enabled server channels. Quip replies to the source message with one or more embeds and keeps the original.
- **Telegram** replies to messages in allowed chats and keeps the originals. Each chat uses one language pair. See the [Telegram guide](docs/telegram-implementation.md).
- **Optional features** include voice transcription, synthesized speech, bilingual answers to bot mentions and web search for those answers. Availability depends on the configured providers.

**Before upgrading**, verify a database backup and set your retention period. On startup Quip can delete legacy conversation records older than seven days by default.

**Translation history is off by default.** Quip still sends content to configured providers and records translation metadata. Review [data sharing, retention and rollback](docs/privacy.md) before enabling AI or upgrading an existing database.

One Rust process serves HTTP and optionally runs the Discord Gateway. The platforms share translation and chat logic. Discord administration is experimental and disabled by default.

## Quickstart

For example, a Discord administrator runs `!quip translation activate es en`. Ana writes “¿Jugamos mañana?” and Quip replies “Shall we play tomorrow?” in the same channel. Both messages stay visible. This example is synthetic.

### Fresh local database

Start from the checkout root with stable Rust, Cargo, Python 3.10+, Docker Compose and free local ports 5432 and 8080. Use a clean shell without inherited bot, database or provider settings. For an unmerged candidate, check out the corresponding pull request branch first.

```sh
python3 scripts/init_local.py
docker compose up -d --wait postgres
cargo run --locked
```

The initializer creates a private `.env` with a random password for a new PostgreSQL 17 volume. It refuses to overwrite an existing file. Keep it private. Both HTTP and the published database port default to loopback. Quip applies migrations on startup. With the generated settings only health is available.

### Existing database

Skip the initializer. Preserve an existing `.env` or create one with `(umask 077 && cp -n .env.example .env)`. Set `DATABASE_URL` privately. For an existing Compose volume also set `POSTGRES_PASSWORD` to its current password. Changing the file cannot rotate that password. Check the [upgrade and recovery guide](docs/deployment.md) before running `cargo run --locked`.

### Check the service

From another terminal run the following check.

```sh
curl -fsS http://127.0.0.1:8080/health
```

Expect `{"status":"ok","service":"legba"}`. This checks HTTP liveness only.

## Configuration

Use [the environment template](.env.example) as a starting point. [AppConfig](src/core/config.rs) defines the defaults. Restart Quip after changing environment variables.

| Feature | Settings |
| --- | --- |
| Translation and bilingual answers | Set `AI_ENABLED=true`. Set `AI_BASE_URL`, `AI_MODEL` and `OPENAI_API_KEY` together. The default endpoint is OpenRouter. Use a key issued for the selected endpoint. |
| Translation and chat overrides | `TRANSLATION_BASE_URL`, `TRANSLATION_MODEL` and `TRANSLATION_API_KEY` override the shared settings. |
| Optional retries | Set `TRANSLATION_FALLBACK_MODEL` or `TRANSLATION_FALLBACK2_MODEL` with the corresponding `_BASE_URL` and `_API_KEY`. Both URLs default to `AI_BASE_URL`. Leave models unset to disable retries through other providers. |
| Voice | See [voice requirements](#voice-requirements) for transcription and optional speech synthesis. |
| Web search | Set `TAVILY_API_KEY` and opt in per channel or chat to send mention questions to Tavily. |
| Translation history | `HISTORY_ENABLED=false` and `RETENTION_DAYS=7` by default. The [retention sweep](docs/privacy.md#retention-and-purge) also runs with history off. |
| Telegram | Configure the [webhook and chat access](docs/telegram-implementation.md#setup) independently of the Discord Gateway. |

Blank provider settings use defaults. Keys can be inherited only within the same origin (scheme, host and effective port). Set a dedicated key for each different origin. Check [provider routing](docs/privacy.md#provider-routing) before sharing any content.

Enable the translation API under `/guilds` with `API_ADMIN_TOKEN` via a bearer token or `X-API-Key`. Keep the API private. See the [route inventory and request examples](docs/http.md). Only the Telegram webhook needs public ingress for Telegram.

### Platform modes and upgrades

| Mode | Required beyond PostgreSQL |
| --- | --- |
| Discord | `DISCORD_BOT_TOKEN`. The gateway starts by default when a token is present. |
| Telegram | `TELEGRAM_BOT_TOKEN` and `TELEGRAM_WEBHOOK_SECRET` together. Set an allowlist before accepting messages. |
| Both | Both sets of settings. Each platform keeps separate conversations. |
| HTTP only | Leave bot tokens empty. Set `API_ADMIN_TOKEN` for authenticated translation and chat. |

Enable AI and configure a text provider to translate in any mode. Set boolean switches to `true` or `false` or omit them. Blank optional credentials count as absent. Startup checks the bind address and port, required platform credentials and primary translation endpoint and key when AI is enabled. With AI enabled, each configured fallback model or voice URL also needs a valid endpoint and matching credentials at startup. Quip cannot verify account access, model support or remaining credit locally. Health alone does not check delivery.

`APP_HOST` defaults to `127.0.0.1`. Review any deployment that relies on a different bind address. `APP_PORT` takes precedence over `PORT` and defaults to 8080. Set `RUST_LOG` to control logging. The default log level is `info` and the default model is `openai/gpt-4o-mini`.

On upgrade, retain the existing database and check [retention and rollback](docs/privacy.md#rollback) before starting. Keep the old token names. Set explicit voice URLs to keep using voice. The old unused transcription fallback setting has no effect. Text providers share an HTTP pool with a 15-second deadline across distinct model attempts. Missing or malformed JSON can advance to the next configured fallback.

**Experimental administration** includes server structure, audits, agent, plans and administrative AI routes. They return 404 by default, even with a valid API token. Leave `DISCORD_ADMIN_ENABLED=false` until the separate administration review is complete. For isolated compatibility tests, build with `cargo build --locked --features discord-admin`. Enabling administration on a standard build fails at startup. The routes require `DISCORD_ADMIN_ENABLED=true`, `DISCORD_BOT_TOKEN`, `API_ADMIN_TOKEN` and [proof of the guild owner’s identity](docs/admin-auth.md). Use `DISCORD_GATEWAY_ENABLED=false` to avoid starting a listener on Discord. Revert the admin switch and restart to remove these routes. This keeps existing plans and audit data in PostgreSQL. The regular transcription routes never publish to Discord. To request Discord speech delivery, use the owner-only [transcribe-and-post route](docs/admin-auth.md#speech-delivery).

## Voice requirements

Enable text translation and make `ffmpeg` available on the process PATH, even for transcription alone. Quip accepts up to **10 MiB and 300 seconds** per input. It decodes Ogg/Opus, WebM, WAV, MP3, FLAC or MP4/M4A audio to mono 16 kHz WAV. Discord downloads require HTTPS attachment URLs under `/attachments/` on `cdn.discordapp.com` or `media.discordapp.net`.

- Transcription requires an endpoint supporting `/audio/transcriptions`. Configure `WHISPER_BASE_URL`, `WHISPER_API_KEY` and `WHISPER_MODEL` (default `whisper-1`).
- Synthesized replies require `/audio/speech` with PCM output and Ogg/Opus encoding. Configure `TTS_BASE_URL`, `TTS_API_KEY` and `TTS_MODEL` (default `tts-1`). Each service needs its own explicit base URL to opt in. It can reuse the translation key only on the same origin. Leave both URLs empty to disable voice.
- Choose a default provider voice with `TTS_VOICE`. Per-language overrides such as `TTS_VOICES=ja=nova,ru=onyx` take priority. Without either override Quip uses the built-in selection.
- Discord and Telegram send the transcript and translation as text before attempting speech. Failed synthesis leaves that text in place.

## Discord commands

Use `!quip help` for English or `!quip ayuda` for Spanish on either platform. Existing `!aiadmin` commands remain supported.

Set a valid `DISCORD_BOT_TOKEN`, enable **Message Content Intent** in the Discord Developer Portal and set `DISCORD_GATEWAY_ENABLED=true` (the default). Enable the text provider above for translation.

Grant View Channel, Read Message History, Send Messages and Embed Links where needed. Allow Send Messages in Threads for threads and Attach Files and Send Voice Messages for voice replies. Translation needs neither Manage Messages nor Administrator on the bot. Server owners and members with Administrator can change settings.

The Gateway ignores bots and direct messages. The [work queue](docs/work.md) limits outstanding jobs per conversation, sender and community. Review [delivery recovery](docs/delivery.md) and [local measurements](docs/performance.md). Long translations split into embed descriptions of up to 4,096 UTF-16 units. Mentions are opt-in and independent of translation. They require a saved language pair on Discord.

| Command | Effect | Who can use it |
| --- | --- | --- |
| `!quip translation activate es ja` | Enable Spanish and Japanese in this channel. Omitting both codes sets the configured defaults (`DISCORD_DEFAULT_LANG_A=es` and `DISCORD_DEFAULT_LANG_B=ja`), replacing any previous pair. | Server admins |
| `!quip translation status` | Show status. Saved languages are displayed while enabled. | Server members |
| `!quip translation deactivate` | Disable translation in this channel. | Server admins |

Run commands in the channel you want to inspect or change. A leading channel mention may confirm the current channel. Quip rejects mentions of other channels. To add Russian as an extra language, use `!quip translation activate es ja ru`.

Spanish aliases are `traduccion` or `traducción` with `activar`, `estado` or `desactivar`. The translation command uses the language of the command root for its replies.

## Conversation preferences

New conversations use neutral tone. See [profiles and glossary](docs/profiles.md) for regional settings and upgrade behavior, and the [language matrix](docs/language-matrix.md) for the ten languages and direction rules. The first two languages must be distinct. Extra languages translate into the first language.

The commands below target the current Discord channel, Telegram chat or [forum topic](docs/telegram-implementation.md#scope-and-limits). Each user controls their own language hint. Only administrators can change shared settings.

| Command | Effect |
| --- | --- |
| `!quip language` or `!quip idioma` | Inspect your saved language when history is enabled. |
| `!quip language fr` | Set or correct your language hint while history is enabled. It expires with the speaker record. |
| `!quip language forget` or `!quip idioma olvidar` | Delete your hint even when history is off. Future messages can re-establish it if history is enabled. |
| `!quip mentions on` and `!quip assistant on` | Enable both switches to answer mentions. Both default to off. |
| `!quip search on` | Allow the assistant to submit questions to Tavily when a search key is present. Off by default. |

Use `off` to disable a switch or `status` to inspect the switches. Spanish alternatives are `menciones`, `asistente`, `buscar` with `activar`, `desactivar` or `estado`. A search failure permits a reply without web context. The authenticated HTTP chat endpoint answers directly without search.

## Legba compatibility

Quip is the product name. See the [name review](docs/identity.md) before distribution. Keep these existing identifiers stable for their consumers.

| Identifier | Compatibility reason |
| --- | --- |
| `legba` in Cargo.toml and Cargo.lock | Cargo package, crate imports in the binary and tests, and executable name used by launch commands. |
| `service: "legba"` in [health](src/interfaces/http/health.rs) | HTTP response checked by [the API test](tests/phase1.rs) and available to monitoring clients. |
| `legba/0.1` in the [Discord client](src/core/discord.rs) | Existing HTTP User-Agent sent to Discord. |
| `legba` and `legba-postgres` in local setup | Database and container names referenced by Compose, its health check and local connection settings. |
| `legba` in log filters and startup output | Rust logging targets and the existing startup message used to identify the process. |

## Verification

Use stable Rust with rustfmt and Clippy, Python 3.10+, cargo-audit 0.23.0, FFmpeg with libopus and an empty **disposable** PostgreSQL database. Supply `TEST_DATABASE_URL` in the shell. Tests run migrations and write sample data. They never fall back to the application's `DATABASE_URL`.

Run [`./verify.sh`](./verify.sh) for formatting, compilation, strict Clippy, PR and documentation tests, default build smoke tests, the full Rust suite with `discord-admin` and [dependency review](docs/dependency-review.md). CI uses the same script with an ephemeral PostgreSQL 17 service. The three live provider tests remain opt-in and require dedicated credentials.

Link a [roadmap](https://github.com/damballa212/legba/issues/1) task or another [tracked issue](CONTRIBUTING.md) and include the completed [checklist](.github/PULL_REQUEST_TEMPLATE.md). List additional task IDs in the description. The checklist job checks structure and completion. Reviewers verify the evidence.

## License

[MIT](LICENSE)
