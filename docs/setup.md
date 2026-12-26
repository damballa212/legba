# Quip operator guide

One operator controls this installation. Platform administrators can manage their own linked conversations through `/setup`. The panel runs separately from the bot HTTP API. **Never expose port 8787 publicly.** Use a trusted local account and a private terminal. Review [upgrade and backup steps](deployment.md#upgrading-from-older-builds) before connecting an existing database. Startup applies migrations and purges expired data even when history is disabled.

## First run

Choose one path. From source the `quip` launcher uses Bash and Cargo. Use current stable Rust. There is no frontend package manager. The browser must support JavaScript and WebAssembly.

### Local Docker with a new database

With Docker Compose supporting `--wait` and BuildKit, confirm that your Docker context is local and that ports 5432 and 8787 are available on loopback. Run

```sh
./quip docker
```

The `quip` Compose project includes PostgreSQL 17 and the non-root bot image with FFmpeg. It generates a random database password on the host. Keep the host operator directory and both named volumes. Bot and provider settings belong to the container's `operator-data` volume. Docker administrators can read container environments. The Compose health check tests the panel only. Check the worker separately with `docker exec quip-bot-1 curl -fsS http://127.0.0.1:8080/health`.

Use `docker exec -it quip-bot-1 legba access` to renew the initial code. For other operator commands below replace `./quip` with `docker exec -it quip-bot-1 legba`. Keep `./quip docker` and `./quip stop` on the host. Stopping preserves the data.

### Native panel

For your own PostgreSQL database, install the matching WebAssembly target and CLI once. The helper verifies a pinned Linux x86-64 archive. On other systems replace the second command with `cargo install wasm-bindgen-cli --version =0.2.131 --locked`. Native voice also needs FFmpeg with libopus.

```sh
rustup target add wasm32-unknown-unknown
./scripts/install-bindgen.sh "$HOME/.cargo/bin"
./quip setup
```

`./quip`, `./quip panel` and `./quip configure` also open the panel. To build a standalone binary run `./scripts/build-web.sh` and `cargo build --locked --release --features panel`. Start it with `target/release/legba panel`. Both the assets and operator CLI are embedded. A default Cargo build without this feature supports the worker and CLI only.

### Standalone container

For an external database with a Docker-only host, run the following from the checkout. Use a private interactive terminal for the initial code. The named volume survives container removal.

```sh
docker build -t quip-local .
docker run --rm -it --name quip-local \
  -p 127.0.0.1:8787:8787 \
  -v quip-operator:/var/lib/quip \
  quip-local panel --container
```

Use a PostgreSQL address reachable from inside the container. Loopback inside the container points to the container itself. Reserve `--container` for an isolated network with the port published to host loopback. To restart, repeat the run command with the same volume. While running, use `docker exec -it quip-local legba doctor` for diagnostics.

### Open and configure

1. Open **http://127.0.0.1:8787**. For a remote private instance use a trusted SSH tunnel with the same local port. Use `panel --port PORT` to change the native listener. Only loopback Host values and matching HTTP origins are accepted.
2. Enter the one-use code from the private terminal within ten minutes. If needed, issue a replacement with `./quip access`. Create a unique operator password of at least 12 characters. A new login replaces the previous session. Session tokens stay in memory and expire after eight hours. Refreshing the page requires signing in again.
3. With no database configured, enter a PostgreSQL URL for a dedicated database with migration rights. Approve initialization only after reviewing retention. An existing configured database cannot be redirected through the browser. A supplied database starts the worker automatically.
4. Under **Conexiones**, enter a [Telegram](telegram-implementation.md#setup) or [Discord](discord.md#setup) bot token. Saving a new token checks its identity online. Run one consumer per token. Check Telegram group privacy and Discord Message Content Intent separately.
5. Under **Proveedores → Principal**, choose a provider and model, supply its key and enable AI. Choose **Personalizado** for another trusted HTTPS endpoint or **Otro modelo** to enter an exact ID. Configure optional retries, voice and search only after reviewing [data sharing](privacy.md).
6. Use **Chats → Vincular chat** for one-time links and a QR code. Tell participants which services will receive their messages. The preview uses static examples. **Actividad** shows the last 24 hours of counts and latency. Refresh using the toolbar to see external changes.

**Connection status.** The panel refreshes status every 20 seconds. A running worker reports successful Telegram polling or Discord gateway activity over a private pipe. Reports expire after 95 seconds. Legacy Telegram webhooks are shown separately. A connected bot may have zero linked chats. The panel shows platform IDs because the link records do not store group titles.

**Models and credentials.** The heading shows the effective primary model. Check **Respaldos** and any per-chat selection too. Follow the [model selection guide](providers.md#choosing-a-model) for catalog checks, reasoning, separate audio services and credential inheritance. A model appearing in a catalog does not guarantee generation access.

The Discord and Telegram marks are from [Simple Icons](https://simpleicons.org/). The panel embeds them locally.

## Diagnostics

For native diagnostics and terminal invitations, use the appropriate commands below. `doctor` validates settings locally. `--online` checks configured bot identities. `--provider` checks the model catalog. A bare `invite` without `--link` produces only the private code.

```sh
./quip doctor
./quip doctor --online
./quip doctor --provider
./quip invite telegram --link
./quip invite discord --link
```

## Invitations and activation

Each invitation is valid for **15 minutes**, once, on the selected platform. A verified admin who receives it can choose the destination. Keep it private until used. Each command queries the platform for the bot identity. Telegram opens a group picker. Discord provides an installation link and a separate `/setup` code for the chosen channel. A second channel needs its own invitation.

Select **Elegir idiomas**, pick two different [languages](language-matrix.md), review the data-sharing notice and confirm **Activar traducción**. A previously saved pair starts paused. Check **Diagnóstico** for local feature availability. Send one approved test message and verify the reply. If a button expires, reopen `/setup`.

Verify the destination and each feature separately. In **Chats → General**, enable transcription for written translations of voice notes. Spoken responses require a second switch and speech service. In **Privacidad**, history controls future use of conversation context. Set the window deliberately. A link alone enables neither feature. See [provider setup](providers.md#voice-notes) and [commands by role](commands.md).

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

For Telegram forums the assistant, search, tone and glossary are per topic. See [topic scope](telegram-implementation.md#scope-and-limits). Use **Actividad** for recent aggregate results, **Resumen** for an overview and **Ajustes** for installation settings. If the bot is online but a chat is absent, follow [the connection checks](troubleshooting.md#connected-but-silent).

```sh
./quip mode
./quip links
```

Use `./quip unlink SCOPE` with the exact identifier from `links` to revoke access locally. **Public enrollment is optional and can generate charges.** With `./quip mode public`, platform admins can confirm **Vincular aquí** in `/setup` without an invitation. Telegram private chat users can enroll themselves. This can expose the provider budget to strangers. Set external limits first. `./quip mode private` immediately revokes public links and keeps private links. While enrollment remains public an admin can rejoin after unlinking.

## Credentials and lifecycle

The panel skips dotenv. It reads supported process settings, then applies saved overrides. Clearing a credential suppresses its inherited value. Empty secret inputs preserve existing keys. Re-enter a key when changing its destination. Changing service settings reconnects the worker and can interrupt in-flight work. Chat changes take effect without reconnecting. Check the process and tokens separately. Stop the native panel with Ctrl+C.

Keep the entire operator directory private. The default is `$XDG_CONFIG_HOME/quip` or `~/.config/quip`. An absolute `QUIP_STATE_DIR` overrides it. On Unix use mode 0700. The operator password is hashed with Argon2id. The AES-GCM settings file `operator.bin` and its key `instance.key` live in the same directory. Anyone with both can recover credentials. Protect backups like secrets. Never commit them. The worker receives credentials in its process environment. Only the theme preference is stored in browser local storage.

For a forgotten password, stop the panel, back up the whole directory privately, move `owner` and any `pair` file outside it, then start again and enroll locally. This requires host access. Preserve the key and encrypted settings together. To recover a broken database configuration, restore the matching backup or start a separate empty operator directory and reconfigure with the correct database. Avoid running two consumers.

### Upgrading the previous launcher

Back up the old `settings` file, its recovery material, volumes and PostgreSQL first. Stop the previous bot. If Quip detects a legacy file it blocks fresh initialization to preserve access to the existing database. Before making new settings, run `./quip import` in the same native operator directory. This requires GnuPG for the old passphrase or an unlocked Secret Service and `secret-tool` for the keyring. It preserves the source and refuses to replace an existing encrypted store. Verify with `./quip doctor`. Review settings before starting. Old `configure SECTION`, `--store` and `--stdin-json` flows are retired.

For a previous managed Compose installation, the import restores the host database password. Starting `./quip docker` uses the existing project and database volume. The new container has its own operator directory. Re-enter platform and provider credentials in the panel after checking the linked conversations. Never create a new database password for an existing volume.

## Direct deployments

`./quip run` and `./quip up` start the worker with saved settings and an already running database. A supervisor can instead use `legba serve` with [direct environment settings](../README.md#configuration). The legacy no-argument service path with `DATABASE_URL` still supports dotenv unless `QUIP_MANAGED=1` is set. See [deployment and recovery](deployment.md).
