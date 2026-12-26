# Quip operator guide

Use one local operator account per installation. This guide assumes a POSIX terminal, Python 3.10+ and GnuPG 2.2+ or Linux Secret Service. The easiest path also needs a local Docker daemon with Compose v2 supporting `--wait` and BuildKit. Use a trusted host. A Docker administrator can read container environment variables. Check your Docker context before starting.

## First run

1. Create a bot on [Telegram](telegram-implementation.md#setup), [Discord](discord.md#setup) or both. Get an API key from your chosen text provider. Set a spending limit there. Tell participants which services will receive their messages.
2. Run `./quip setup`. Use a strong passphrase, enter the bot tokens privately and skip any unused platform. Choose OpenRouter, OpenAI, Gemini or a trusted OpenAI-compatible HTTPS endpoint. Check the suggested model ID. Skip voice to start with text only.
3. For **a new local database**, leave the URL blank. The launcher generates a password. Choose the retention ceiling, seven days by default. An existing deployment needs a [verified backup](deployment.md#rehearse-backup-and-restore) before even running database commands.
4. Check settings and start the stack.

```sh
./quip doctor
./quip doctor --online
./quip docker
```

`doctor` checks the store and reports local tools. Docker builds Rust and includes FFmpeg inside the image. `--online` contacts configured bot platforms and checks Telegram privacy and webhook status. Optional `./quip doctor --provider` checks the primary model ID via the provider's `GET /models`. Some providers lack this endpoint. These checks cannot verify generation, billing, intents or actual message delivery.

The `quip` Compose project starts PostgreSQL 17 on `127.0.0.1:5432` and runs the bot as a non-root user with container-local HTTP. Keep that port free. Startup waits for health. With an existing database or an occupied port, supply an existing PostgreSQL URL at initial setup and use `./quip run` instead. Never share an installation database between independent bots of the same platform.

## Link and activate

In a private terminal, run the command for the chosen service.

```sh
./quip invite telegram
./quip invite discord
```

Each invitation is valid for **15 minutes**, once, on the selected platform. A verified admin who receives it can choose the destination. Keep it private until used. Each command queries the platform for the bot identity. Telegram opens a group picker. Discord provides an installation link and a separate `/setup` code for the chosen channel. A second channel needs its own invitation.

Select **Elegir idiomas**, pick two different [languages](language-matrix.md), review the data-sharing notice and confirm **Activar traducción**. A previously saved pair starts paused. Check **Diagnóstico** for local feature availability. Send one approved test message and verify the reply. If a button expires, reopen `/setup`.

## Changes during operation

The Spanish setup menu saves changes in PostgreSQL. Every new job checks the current link. A running request can finish. Only platform admins can change shared settings. No admin ID file or server restart is involved.

| Control | Scope and effect |
| --- | --- |
| Idiomas, Pausar, Activar | One Discord channel or an entire Telegram chat. A new pair replaces any Discord extra sources. Pause also stops mention answers. |
| Voz | Enable transcription, then optionally speech and a voice. Both start off. |
| Asistente | Turn assistant and mention replies on together. Optional web search shares questions with Tavily. |
| Glosario y tono | Select tone or follow the [glossary commands](profiles.md) for individual terms. |
| Privacidad | Opt in to history or shorten the retention window. See [deletion behavior](privacy.md#retention-and-purge). |
| Proveedor | Automatic retries, primary only or a configured backup only. Admins cannot enter endpoints or credentials. |
| Desvincular | Confirm to revoke access. Existing profiles, language pairs and unexpired data can remain. |

For Telegram forums the assistant, search, tone and glossary are per topic. See [topic scope](telegram-implementation.md#scope-and-limits).

```sh
./quip mode
./quip links
```

Use `./quip unlink SCOPE` with the exact identifier from `links` to revoke access locally. **Public enrollment is optional and can generate charges.** With `./quip mode public`, platform admins can confirm **Vincular aquí** in `/setup` without an invitation. Telegram private chat users can enroll themselves. This can expose the provider budget to strangers. Set external limits first. `./quip mode private` immediately revokes public links and keeps private links. While enrollment remains public an admin can rejoin after unlinking.

## Credentials and lifecycle

The wizard ignores `.env`. It uses `$XDG_CONFIG_HOME/quip/settings` or `~/.config/quip/settings` with private permissions. GnuPG protects the settings at rest. Alternatively use `./quip setup --store keyring` with an unlocked Secret Service and `secret-tool`. The file then stores a reference. Protect the settings and recovery material separately. Lost credentials can prevent access to the local database. A second setup refuses to overwrite settings.

Use `./quip configure` followed by one section name. Service changes require relaunching Quip. Running `./quip docker` again recreates changed services. `./quip stop` stops the managed Docker services and preserves the volume.

| Section | Changes |
| --- | --- |
| `telegram`, `discord` | Replace or disable a token. Keep at least one platform. Review existing links before switching bot identity. |
| `ai`, `fallback`, `fallback2` | Configure primary and optional retry routes with separate credentials. |
| `voice`, `search` | Optional OpenAI speech services or Tavily search. |
| `database` | Change the retention ceiling or update an external URL. Managed credentials are preserved. |

For automation, `setup` and `configure SECTION` accept `--stdin-json` from a private pipe. Use single-line string values only. Setup accepts `telegram`, `discord`, `provider`, `model`, `base_url` (custom only), `key`, `voice_key`, `database_url`, `retention_days` and a GnuPG `passphrase`. Configure expects only fields for the chosen section plus the passphrase. Never put secrets in arguments, shell history, example files or logs. Credentials are passed to the running service through its environment.

## Native Rust and direct deployments

With stable Rust and Cargo, `./quip up` starts managed PostgreSQL if needed and runs the bot in the foreground. `./quip run` expects an available database. Install FFmpeg with libopus for native voice. Stop the foreground process with Ctrl+C before stopping its database. Run one consumer per token.

For a supervisor supplying its own environment, use the [direct configuration](../README.md#configuration). Set `QUIP_MANAGED=1` to skip dotenv. Supply the database URL privately. The underlying binary also accepts `mode`, `links`, `unlink SCOPE` and `invite telegram` or `invite discord`. The latter returns only the one-time code. Run it in private. See [deployment and recovery](deployment.md).
