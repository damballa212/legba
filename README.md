# legba

Real-time bilingual translation for Discord and Telegram, plus an AI chat assistant, running as a single Rust binary with no external bot framework.

Named after **Papa Legba**, the Vodou loa who stands at the crossroads and interprets between worlds — the guardian who lets messages pass from one language, one platform, to another.

## What it does

- **Passive channel translation** — every message sent in a configured Discord channel or Telegram chat is translated into the other configured language(s) automatically. The original is replaced by the translation in Discord (preserving reply threads); Telegram gets a reply.
- **Voice note translation** — audio attachments are transcribed (Whisper) and translated the same way; a synthesized voice reply is posted back where supported.
- **`@mention` chat** — mention the bot in either Discord or Telegram with a question, and it answers in both configured languages, with optional live web search context (Tavily) and an accurate "current time" grounded in the real server clock instead of guessing.
- **Per-channel config, no redeploy needed** — `!aiadmin traduccion activar/desactivar/estado` (admin-only: guild owner or a role with `ADMINISTRATOR`) turns translation on/off and sets languages per Discord channel, persisted in Postgres.
- **10 languages out of the box**: Spanish, Japanese, Russian, Kyrgyz, English, Portuguese, French, German, Chinese, Korean.
- **Translation fallback chain**: primary model → up to two fallback models/providers, so a rate-limited or down provider doesn't take the bot offline.

## Architecture

One Rust binary, two long-running tasks racing under `tokio::select!`:

1. An [Axum](https://github.com/tokio-rs/axum) HTTP server — health check, Telegram webhook, and an admin-token-protected REST API for guild management, audit, and plan-based moderation actions.
2. A native Discord Gateway client built on [`twilight-gateway`](https://github.com/twilight-rs/twilight) — no `serenity`, no external bot process. Outbound Discord REST calls go through a small hand-rolled `reqwest` client (`core::discord`).

```
src/
├── core/            # Business logic: translation pipeline, chat, auth, config, DB, Telegram/Discord clients
├── app/              # AppState + Axum router wiring
├── interfaces/
│   ├── http/          # REST endpoints (guilds, plans, audit, chat, transcribe, agent...)
│   ├── telegram/       # Webhook handler
│   └── discord_gateway/  # Gateway event loop, !aiadmin commands, permission checks
└── main.rs
```

Translation, chat, and voice all funnel through the same core pipeline (`core::translation::service`, `core::chat`) regardless of which platform triggered them — Discord and Telegram are thin adapters over identical business logic, not two separate implementations.

**Stack**: Rust · Axum · `twilight-gateway` · `sqlx` (Postgres) · `reqwest` · any OpenAI-compatible chat completions API (OpenRouter, OpenAI, Gemini via OpenAI-compat) for translation/chat/transcription.

## Quickstart

Requires Rust (stable) and a Postgres database.

```bash
git clone https://github.com/damballa212/legba.git
cd legba
cp .env.example .env   # fill in DATABASE_URL, DISCORD_BOT_TOKEN, API_ADMIN_TOKEN at minimum
docker compose up -d postgres   # or point DATABASE_URL at any Postgres instance
cargo run
```

Migrations run automatically on startup (`sqlx::migrate!`). The Discord Gateway connects automatically unless `DISCORD_GATEWAY_ENABLED=false`.

You'll also need, in the [Discord Developer Portal](https://discord.com/developers/applications), the **Message Content Intent** enabled under your bot's settings — required for the bot to read message text at all.

## Configuration

Full reference in [`.env.example`](.env.example). The essentials:

| Variable | Required | Purpose |
|---|---|---|
| `DATABASE_URL` | yes | Postgres connection string |
| `DISCORD_BOT_TOKEN` | yes | Discord bot token |
| `API_ADMIN_TOKEN` | yes | Bearer token protecting the admin REST API |
| `AI_ENABLED` + `OPENAI_API_KEY` | for chat/AI features | Any OpenAI-compatible provider (OpenRouter recommended for multi-provider access with one key) |
| `TELEGRAM_BOT_TOKEN` + `TELEGRAM_WEBHOOK_SECRET` | optional | Enables the Telegram companion bot |
| `TRANSLATION_MODEL` / `TRANSLATION_FALLBACK_MODEL` / `TRANSLATION_FALLBACK2_MODEL` | optional | Translation-specific model chain; falls back to `AI_MODEL` if unset |
| `TAVILY_API_KEY` | optional | Live web search context for `@mention` chat answers |

## Activating translation in a Discord channel

As a server admin, in the channel you want translated:

```
!aiadmin translation activate es ja
```

Spanish also works (`traduccion activar`/`desactivar`/`estado` — the original commands, still what production runs on) — both map to the same underlying logic, not two separate implementations. Optional extra languages: `!aiadmin translation activate #channel es ja ru`. Check status with `!aiadmin translation status`, disable with `!aiadmin translation deactivate`. Reply text is always in Spanish regardless of which command language you used.

## Deployment

Ships clean with [Nixpacks](https://nixpacks.com) (no Dockerfile needed) — tested on [Coolify](https://coolify.io); should work on any Nixpacks-compatible platform. Exposes `/health` for liveness checks. `docker-compose.yml` is dev-only (spins up a local Postgres); production is expected to point at a managed Postgres (this project runs against [Neon](https://neon.tech)).

## Verification

```bash
./verify.sh   # fmt --check, test, clippy -D warnings, check
```

## License

[MIT](LICENSE)
