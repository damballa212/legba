# Quip

**Self-hosted translation for Telegram groups and Discord channels.** Quip replies in the other language and leaves the original message in place. Each conversation has its own language pair, voice settings and memory. A Spanish-language web panel manages both platforms.

[Get started](#quickstart) · [Telegram](docs/telegram-implementation.md) · [Discord](docs/discord.md) · [Provider guide](docs/providers.md) · [Troubleshooting](docs/troubleshooting.md) · [All documentation](docs/README.md)

**Beta candidate** · [CI on main](https://github.com/damballa212/legba/actions/workflows/verify.yml?query=branch%3Amain) · [Known limits and upgrade notes](docs/beta.md) · [MIT](LICENSE)

> **Upgrading?** [Back up the database and operator directory first](docs/deployment.md#rehearse-backup-and-restore). The first startup can purge records older than the retention limit, which defaults to seven days. Installations from before private linking need fresh authorization.

![Quip dashboard in Spanish showing the language pair, voice settings and local preview for a synthetic conversation](docs/panel.png)

*A local build with synthetic conversations. The preview uses built-in examples and consumes no provider credits.*

## What happens in a chat

| Someone sends | Quip replies | Required |
| --- | --- | --- |
| “¿Jugamos mañana?” in a Spanish–English chat | “Shall we play tomorrow?” under the original | Active pair and text provider |
| A voice note | A written translation and the transcript | Transcription service and chat opt-in |
| A voice note with spoken replies enabled | The written reply first, then an optional audio translation | Transcription, synthesis and platform permissions |
| A question mentioning the bot | The question and answer in both languages | Active pair, assistant and mention replies |

The bot uses outbound Telegram polling and Discord Gateway connections. A standard installation needs no public domain, incoming webhook or list of administrator IDs. You can run either platform alone or both together.

Quip stores settings in PostgreSQL. **History starts off**, but translation still sends content to providers and records local metadata. Tell participants what leaves the chat before enabling a feature. See [privacy and retention](docs/privacy.md).

## Quickstart

For a fresh local installation, use Git, Bash, stable Rust with Cargo, and a local Docker Engine with Compose and BuildKit. The launcher builds a Rust CLI on the host. Docker builds the Leptos panel and includes PostgreSQL 17 and FFmpeg. Allow several minutes for the first build.

```sh
git clone https://github.com/damballa212/legba.git
cd legba
./quip docker
```

1. Open **[127.0.0.1:8787](http://127.0.0.1:8787)**. Use the one-time terminal code within ten minutes and create an operator password. Keep this listener private.
2. Under **Conexiones**, enter a [Telegram bot token](docs/telegram-implementation.md#setup) or [Discord bot token](docs/discord.md#setup). Save and reconnect. **Conectado** means the bot is online. A new installation still has zero authorized chats.
3. In **Proveedores → Principal**, choose the service, model and key. Enable translations and save. Set a spending limit with the provider. [Check the saved route](docs/providers.md#choosing-a-model) before using real messages.
4. In **Chats → Vincular chat**, create a single-use invitation. It expires after 15 minutes. Give it privately to an administrator of the destination.
5. **Telegram** administrators open the link and choose the group, or use `/setup CODE` if the bot is already there. **Discord** administrators install the bot and use `/setup code:CODE` inside the target channel.
6. Choose two different [languages](docs/language-matrix.md), confirm activation and click **Actualizar**. In an approved test chat, check `!quip translation status` and send one short sentence. An actual translation may incur charges.

Stop the managed stack with `./quip stop`. Run `./quip docker` again to reuse its data. See [operator storage](docs/setup.md#credentials-and-lifecycle) before moving machines.

**Other starting points**

- Already have PostgreSQL? Prepare the [native Wasm toolchain](docs/setup.md#native-panel), run `./quip setup` and enter the database URL in the panel.
- Only have Docker? Use the [standalone image with external PostgreSQL](docs/setup.md#standalone-container).
- Want a trial without credentials or a running service? Run the [offline demo](docs/demo.md).

## Configuration

The operator chooses the services and credentials. A platform administrator controls each authorized conversation through `/setup`. The panel also offers per-chat controls. Chat changes take effect on subsequent work. Saving service settings reconnects the worker and can interrupt queued jobs.

| Task | Where to go |
| --- | --- |
| Connect bots, invite groups, recover panel access | [Operator guide](docs/setup.md) |
| Choose a model, change reasoning or check inheritance | [Provider routing and settings](docs/providers.md) |
| Preserve context, shorten retention or erase records | [Privacy guide](docs/privacy.md) |
| Configure a direct worker or keep only the HTTP API | [Service configuration](docs/providers.md#direct-worker-settings) and [HTTP contracts](docs/http.md) |
| Upgrade, monitor or roll back | [Deployment](docs/deployment.md) and [delivery recovery](docs/delivery.md) |

### Advanced service settings

The panel reads its saved overrides and supported process settings. It skips dotenv. For an environment-managed worker, see [`.env.example`](.env.example). The template contains placeholders and enables no bots or AI. Never commit filled-in values.

`TRANSLATION_MODEL` overrides `AI_MODEL` for both translations and bilingual answers. The heading in **Proveedores** shows the resolved primary model. Per-chat routing and fallbacks can still select another one. `TRANSLATION_REASONING_EFFORT` accepts `low`, `medium` or `none` where supported. [Reasoning and fallback rules](docs/providers.md#reasoning-and-retries) explain what is sent.

### Platform modes and upgrades

Run one consumer per bot token. Linked Discord channels and Telegram chats are independent. A saved language pair alone grants no access. After migrating an older bot, check **each** link, pair, voice switch and history setting using the [upgrade checklist](docs/deployment.md#upgrading-from-older-builds).

## Voice requirements

For written translations of voice notes, configure **Proveedores → Voz y búsqueda → Transcripción**, then enable **Chats → General → Transcribir notas de voz**. Leave **Respuestas de voz** off for text-only output. **Guardar historial** is independent and lives in **Privacidad**.

Native installations need FFmpeg. Inputs are limited to 10 MiB and 300 seconds. See [voice setup and formats](docs/providers.md#voice-notes) for GPT-Transcribe, compatible endpoints, speech synthesis and key rotation.

## Discord commands

Use `/setup` for the settings menu. In a linked channel, `!quip translation status` shows the state. Server administrators can use `!quip translation activate es ja ru` for Spanish ↔ Japanese with Russian as an extra source into Spanish. Telegram accepts exactly two languages. See the [command reference](docs/commands.md).

## Conversation preferences

`!quip help` and `!quip ayuda` list common actions. Personal language hints, [tone and glossary](docs/profiles.md), mentions and web search have separate controls. Telegram forum topics can have their own context. [Check which settings are shared](docs/telegram-implementation.md#scope-and-limits).

## Legba compatibility

Quip is the product name. See the [name review](docs/identity.md) before distribution. Keep these existing identifiers stable for their consumers.

| Identifier | Compatibility reason |
| --- | --- |
| `legba` in Cargo.toml and Cargo.lock | Cargo package, crate imports in the binary and tests, and executable name used by launch commands. |
| `service: "legba"` in [health](src/interfaces/http/health.rs) | HTTP response checked by [the API test](tests/phase1.rs) and available to monitoring clients. |
| `legba/0.1` in the [Discord client](src/core/discord.rs) | Existing HTTP User-Agent sent to Discord. |
| `legba` in local setup | Database name used by Compose and the local connection settings. |
| `legba` in log filters and startup output | Rust logging targets and the existing startup message used to identify the process. |

## Verification

[Contributing](CONTRIBUTING.md) covers the locked builds, Wasm tools, tests and PR checklist. Run `./verify.sh` with `TEST_DATABASE_URL` set to a disposable PostgreSQL database. Tests write and purge data. CI runs the same checks on pull requests and pushes to `main`. Live provider tests are opt-in.

[Report a security concern privately](SECURITY.md) · [Roadmap and release criteria](https://github.com/damballa212/legba/issues/1)

## License

[MIT](LICENSE)
