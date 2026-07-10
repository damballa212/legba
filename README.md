<div align="center">

# legba

**Real-time bilingual translation for Discord and Telegram, plus an AI chat assistant — one Rust binary, no bot framework.**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable-orange.svg)](https://www.rust-lang.org)
[![Axum](https://img.shields.io/badge/axum-0.8-black.svg)](https://github.com/tokio-rs/axum)
[![twilight-gateway](https://img.shields.io/badge/twilight--gateway-0.17-9146FF.svg)](https://github.com/twilight-rs/twilight)

</div>

Named after **Papa Legba**, the Vodou loa who stands at the crossroads and interprets between worlds — the one who lets a message pass from one language, one platform, to another.

## Table of contents

- [What it does](#what-it-does)
- [Architecture](#architecture)
- [Quickstart](#quickstart)
- [Configuration](#configuration)
- [Using it in Discord](#activating-translation-in-a-discord-channel)
- [Deployment](#deployment)
- [Verification](#verification)
- [License](#license)

## What it does

| | |
|---|---|
| 🌐 **Passive channel translation** | Every message in a configured Discord channel or Telegram chat is translated into the other language(s) automatically. Discord replaces the original in place (reply threads preserved); Telegram replies. |
| 🎙️ **Voice note translation** | Audio attachments are transcribed (Whisper) and translated the same way, with a synthesized voice reply posted back where supported. |
| 💬 **`@mention` chat** | Mention the bot with a question in either platform — it answers in both configured languages, with optional live web search context (Tavily) and a real server-clock "now," not a guess. |
| ⚙️ **Per-channel config, zero redeploys** | `!aiadmin translation activate/deactivate/status` (admin-only) turns translation on/off and sets languages per Discord channel, persisted in Postgres. |
| 🗣️ **10 languages** | Spanish, Japanese, Russian, Kyrgyz, English, Portuguese, French, German, Chinese, Korean. |
| 🔁 **Fallback chain** | Primary model → up to two fallback models/providers, so one rate-limited provider doesn't take the bot offline. |

## Architecture

One binary, two long-running tasks racing under `tokio::select!` — if either dies, the process exits and lets the platform's restart policy bring it back clean:

```mermaid
flowchart LR
    subgraph legba["legba (single process)"]
        direction TB
        HTTP["Axum HTTP server<br/>health · Telegram webhook · admin REST API"]
        GW["Discord Gateway client<br/>twilight-gateway, no serenity"]
        CORE["core::translation / core::chat<br/>shared pipeline, platform-agnostic"]
        HTTP --> CORE
        GW --> CORE
    end

    Discord(("Discord")) <-->|WebSocket| GW
    Telegram(("Telegram")) <-->|webhook POST| HTTP
    CORE --> LLM[["OpenAI-compatible API<br/>OpenRouter / OpenAI / Gemini"]]
    CORE --> DB[("Postgres")]
```

Translation, chat, and voice all funnel through the same `core` pipeline regardless of which platform triggered them — Discord and Telegram are thin adapters over identical business logic, not two separate implementations.

```
src/
├── core/                  # Translation pipeline, chat, auth, config, DB, Telegram/Discord clients
├── app/                   # AppState + Axum router wiring
├── interfaces/
│   ├── http/               # REST endpoints (guilds, plans, audit, chat, transcribe, agent...)
│   ├── telegram/            # Webhook handler
│   └── discord_gateway/       # Gateway event loop, !aiadmin commands, permission checks
└── main.rs
```

## Quickstart

Requires Rust (stable) and a Postgres database.

```bash
git clone https://github.com/damballa212/legba.git
cd legba
cp .env.example .env   # fill in DATABASE_URL, DISCORD_BOT_TOKEN, API_ADMIN_TOKEN at minimum
docker compose up -d postgres   # or point DATABASE_URL at any Postgres instance
cargo run
```

Migrations run automatically on startup. The Discord Gateway connects automatically unless `DISCORD_GATEWAY_ENABLED=false`.

> [!IMPORTANT]
> Enable **Message Content Intent** for your bot in the [Discord Developer Portal](https://discord.com/developers/applications) (Bot settings → Privileged Gateway Intents). Without it, every message arrives with empty content and nothing gets translated.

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

Spanish also works (`traduccion activar`/`desactivar`/`estado` — the original commands, still what production runs on) — both forms map to the same underlying logic, not two separate implementations. Optional extra languages: `!aiadmin translation activate #channel es ja ru`. Check status with `!aiadmin translation status`, disable with `!aiadmin translation deactivate`. Reply text is always in Spanish regardless of which command language you used.

## Deployment

Ships clean with [Nixpacks](https://nixpacks.com) — no Dockerfile needed. Tested on [Coolify](https://coolify.io); should work on any Nixpacks-compatible platform. Exposes `/health` for liveness checks. `docker-compose.yml` is dev-only (local Postgres); production is expected to point at a managed Postgres (this project runs against [Neon](https://neon.tech)).

## Verification

```bash
./verify.sh   # fmt --check, test, clippy -D warnings, check
```

## License

[MIT](LICENSE)
