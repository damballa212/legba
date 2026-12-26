# Running Quip from source

Start with the [operator guide](setup.md). Use the same revision for the executable, migrations and settings. Compose starts PostgreSQL by default. The `bot` profile adds Quip, the private panel and FFmpeg. A new database needs a unique password. The named volume survives container restarts. Preserve the existing credentials and volume when upgrading.

## Prepare a single instance

1. For the worker alone use stable Rust with Cargo and run `cargo build --locked --release --bin legba`. For the panel follow the [native build steps](setup.md#native-panel). Keep `target/release/legba` and the revision ID together. Include FFmpeg with libopus on PATH for voice.
2. Use a dedicated service account with private configuration. Give Quip a separate PostgreSQL database with permission to run migrations. Keep test databases separate. Check for inherited settings and unintended `.env` files in the working directory and its parents.
3. Keep the HTTP service on `127.0.0.1:8080` by default. A proxy in another network namespace needs an explicitly reachable listener. Restrict access before changing `APP_HOST`. [Telegram polling](telegram-implementation.md#setup) requires only outgoing connections. Forward `POST /telegram/webhook` over HTTPS only for an explicitly configured legacy webhook. Keep operator routes and PostgreSQL private. [Discord](discord.md#setup) needs outbound connectivity only.
4. Start one consumer per platform to preserve [queue ordering](work.md). Use a supervisor that records exit status and limits restart attempts. Keep request bodies, tokens and provider URLs with credentials out of logs. Monitor failures, HTTP 429 responses and delayed deliveries.
5. Confirm `GET /health` returns `{"status":"ok","service":"legba"}`. Check enabled integrations separately in an approved test conversation. Verify a translation, pause and resume translation, then check any enabled voice or assistant features. Stop on missing replies or unexpected data sharing.

## What to preserve

| Installation | Configuration and data |
| --- | --- |
| Native panel | Entire [operator directory](setup.md#credentials-and-lifecycle) including owner, encrypted settings and matching key, plus the external database |
| Managed Compose | Host operator directory for the generated database password, `operator-data` for the container's settings and identity, and a consistent backup of the database on `postgres-data` |
| Standalone container | Mounted operator volume, such as `quip-operator`, and the external database |
| Direct worker | Protected process configuration and database. The worker can run without a panel. |

Store recovery material outside the source checkout. Check the selected Compose project and volume identities before replacing a container. A fresh volume can look like an unconfigured installation. Never reset a password or initialize a new database just because the chat list is empty.

## Access and health

For a remote panel that listens on the host's loopback interface, a private SSH tunnel can preserve the expected local Host and Origin. With an authorized account and forwarding enabled, run this on the client and keep the terminal open.

```sh
ssh -N -L 127.0.0.1:8787:127.0.0.1:8787 user@host
```

Open `http://127.0.0.1:8787` on the client. Keep the panel, private API and database off public listeners. A custom reverse proxy must enforce its own access and origin restrictions. Review the [listener contracts](http.md) before changing network boundaries.

The Compose health check probes panel enrollment state. Check worker liveness separately. After reconnecting, wait for current platform status and verify the target link, activation and selected route. See [troubleshooting](troubleshooting.md) for read-only checks.

## Upgrading from older builds

**Upgrades from before invitation-based linking require new authorization.** The panel retains existing Quip links. For previous launcher settings use the [import guide](setup.md#upgrading-the-previous-launcher). Existing language pairs and profiles stay in PostgreSQL. Previous chat lists, administrator IDs and default language variables have no effect. Back up first, including before running operator commands that apply migrations. Choose the existing PostgreSQL URL during setup to retain data. The `./quip docker` command uses a Compose project called `quip`. Never start two consumers with the same bot token.

1. Record linked scopes, language pairs, chat settings and retention. Keep this inventory private. Confirm that the backup restores before starting the new binary.
2. Stop the previous consumer. [Switch Telegram to polling](telegram-implementation.md#migration-and-rollback) if appropriate. Start one candidate against the intended database and wait for migrations and health checks.
3. Compare the inventory with **Chats** or `./quip links`. Issue an invitation per unlinked destination. Verify the ID rather than relying on the group title. Avoid manual edits to authorization rows.
4. Review activation, assistant, search, glossary, tone and provider selection. Confirm transcription, spoken responses and history individually before allowing real traffic. A pre-linking binary can use older authorization rules. Rehearse [recovery](#recovery) with its matching snapshot.

Quip no longer manages Discord servers. Remove the old `--features discord-admin` build argument and `DISCORD_ADMIN_ENABLED` setting. Remove any stored owner access tokens from the service configuration. Review permissions granted to the bot using [Discord setup](discord.md#setup). The `!aiadmin` alias still accepts conversation commands. The private `API_ADMIN_TOKEN` still controls the [translation API](http.md#translation-and-questions).

Use the application startup migrator for upgrades. It verifies the checksums of retired migrations already recorded by SQLx. Running the SQLx CLI directly against the active directory can report missing versions on an older database. Never delete SQLx history or run the files in `migrations/legacy` manually.

Fresh installations skip the five old tables. Upgrades leave existing `guilds`, `audit_logs`, `plans`, `planned_actions` and `plan_execution_steps` untouched. Their data may include user IDs or proposed changes and is outside translation retention. Review access and backup retention separately. Compare migration counts against a copy of the same installation, since a fresh database can have fewer entries.

Before reverting to an older build, check which tables that build creates and which routes its configuration enables. Rehearse with the matching pre-upgrade snapshot in isolation.

## Rehearse backup and restore

Before any upgrade, pause writes and preserve the previous executable and private configuration. Set `RETENTION_DAYS` deliberately. Startup applies migrations and can immediately [purge expired records](privacy.md#retention-and-purge), including old history when recording is disabled. The default window is seven days.

Use PostgreSQL client tools compatible with the server. In a new protected directory outside the checkout, select the source using `PGHOST`, `PGPORT`, `PGUSER` and `PGDATABASE` with a private password file when needed. Verify the selected database first.

```sh
umask 077
psql -X -v ON_ERROR_STOP=1 -c 'SELECT current_database(), current_user'
pg_dump -Fc -f quip-before.dump
```

Switch to an isolated restore server, verify the target and use a fresh database name. Stop on any error. Never restore over a live database.

```sh
createdb quip_restore
pg_restore --exit-on-error --no-owner -d quip_restore quip-before.dump
psql -X -v ON_ERROR_STOP=1 -d quip_restore -c 'SELECT count(*) FROM _sqlx_migrations WHERE success'
```

Compare migration counts and representative application row counts with the source. Run the candidate against the restored copy with bot and provider credentials unset before changing the original. Give the backup the same access controls as the database and define when it will expire.

## Recovery

Pause ingress and stop the candidate before switching binaries. Queued jobs can be lost. Check [uncertain deliveries](delivery.md) before replaying anything. Verify the previous binary and settings against a compatible isolated copy. If needed, restore the pre-upgrade snapshot into a fresh database. Reconcile subsequent writes, deletions and retention changes before routing traffic. Check health and the approved integration tests again. Raising retention cannot recover deleted rows.
