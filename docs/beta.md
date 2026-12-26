# Quip beta candidate

**Unreleased.** These notes describe the source checkout for evaluation. The [offline demo](demo.md) needs no running services.

A merge to `main` updates the source candidate. Release review is tracked in [issue #1](https://github.com/damballa212/legba/issues/1). Synthetic CI checks do not establish live delivery, perceived quality or cost. Keep real beta feedback private and summarize only approved, anonymized findings.

## Candidate changelog

- A [Rust and Leptos panel](setup.md) manages connections, per-chat settings, model selection, aggregate activity and private enrollment. A platform connection can have zero linked conversations.
- [Text routing](providers.md) supports catalog checks, medium reasoning on compatible primary routes and separate backup providers. The OpenAI audio preset uses GPT-Transcribe. Verify existing credentials and model overrides on upgrade.

- Discord and Telegram share translation rules and keep the original message. Conversations support a language pair, extra source languages on Discord, [profiles and glossary terms](profiles.md). New conversations default to neutral tone. Previously saved channels and chats can retain a legacy profile.
- The new `!quip` prefix supports `help` and `ayuda`. The legacy prefix remains available. Both platforms use [private invitations](setup.md) and `/setup`. Mention answers require active translation.
- The HTTP transcription endpoints return data to the caller. Optional voice replies remain available inside Discord and Telegram.
- Mention replies, search, transcription and speech are optional. Voice providers now require explicit endpoint URLs. Cross-origin provider routes require separate keys.
- Translation history defaults to off. A retention sweep covers conversation records and written reply tracking. A bounded queue limits concurrent work.
- Quip keeps the [Legba executable and health identifiers](../README.md#legba-compatibility).

## Upgrade changes

- Review [operations and restore steps](deployment.md). HTTP and the development database now bind to loopback by default. Compose requires `POSTGRES_PASSWORD`. With AI enabled, invalid configured fallback and voice routes stop startup.
- Discord server management has been removed, including the agent, audits, plans, role and channel changes, and `transcribe-and-post`. Former routes return 404. Remove obsolete build flags and follow the [upgrade notes](deployment.md#upgrading-from-older-builds) for legacy records.
- Administrators choose both languages explicitly. Discord processes ordinary text alongside the first audio attachment. Telegram translates voice captions and separates explicit [forum topics](telegram-implementation.md#scope-and-limits). Older chat history stays at chat level. Both platforms split long bilingual replies.
- HTTP translation and chat now limit trimmed input to 16 KiB. Check [route contracts](http.md). Rust consumers should review removed helpers, including `ActorContext`, `authorize_operation` and `create_ai_client`, server management modules and changes to Telegram message types before upgrading.

## Risks and limits

- AI can send content to primary and fallback providers even with history disabled. Local metadata can identify conversations. Older records may contain text. Review [privacy and retention](privacy.md) before changing settings.
- The [queue](work.md) lives in one process. Restarting loses queued work. Overload can drop Discord events or delay Telegram polling. Legacy webhooks can return HTTP 429. A webhook acknowledgement confirms admission only.
- An [uncertain send](delivery.md) suppresses retries even if the reply never arrived. Multipart replies can be incomplete. Voice falls outside written reply tracking.
- [Language fixtures](language-matrix.md) check routing and validation. They cannot establish translation accuracy. [Local timings](performance.md) exclude live platform and provider delays. Check the [dependency review](dependency-review.md) for outstanding exceptions and target coverage.

## Install locally from source

For a panel trial follow the [quickstart](../README.md#quickstart) and stop before entering any live tokens. For a worker-only health check, use the steps below.

Use stable Rust, Cargo, cached locked dependencies and an isolated local PostgreSQL database. For an upgrade rehearsal, save the previous binary and configuration and verify a protected pre-upgrade snapshot first. Startup applies migrations and can immediately purge expired rows, even with history off.

1. In a clean checkout, set `DATABASE_URL` privately for the disposable application database. Keep it separate from the test database. Leave bot tokens, API tokens, webhook secrets and provider keys unset. Check for inherited settings and local `.env` files.
2. From the repository root, build and start the local HTTP process.

```sh
cargo build --frozen --bin legba
APP_HOST=127.0.0.1 APP_PORT=8080 AI_ENABLED=false HISTORY_ENABLED=false cargo run --frozen --bin legba -- serve
```

3. From another terminal, run `curl --noproxy '*' -fsS http://127.0.0.1:8080/health`. Expect `{"status":"ok","service":"legba"}`. This checks HTTP liveness only. Stop the foreground process with Ctrl+C.

## Rollback

For a fresh trial, stop the candidate and discard its isolated database and working copy. For an upgrade rehearsal, pause writes and restore the previous binary and settings against a compatible isolated database copy. If the schema is incompatible, restore the verified pre-upgrade snapshot. Increasing retention cannot recover purged rows.

Check startup, health and expected record counts against the baseline. Review later writes, erasure requests and the older build's storage behavior before resuming writes. See [database rollback](privacy.md#rollback).
