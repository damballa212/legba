# Troubleshooting Quip

Start with the failing step. A healthy panel, a running worker, a connected bot and an active conversation are four different checks. Keep all tokens, invitation links, IDs, private prompts and database URLs out of reports.

## Panel and worker

| Symptom | Check next |
| --- | --- |
| Panel will not open | Check the process, port and browser support for JavaScript and WebAssembly. Use the exact local [panel address](setup.md#open-and-configure) or a private tunnel. The worker's port 8080 serves a different API. |
| Code rejected | The operator code lasts ten minutes. Issue a replacement with `./quip access` in the same operator directory. In managed Docker use `docker exec -it quip-bot-1 legba access`. A chat invitation cannot enroll the operator. |
| Login required again | Session data is in memory. Refreshing, session expiry or a new login can require another sign-in. For a lost password use [host recovery](setup.md#credentials-and-lifecycle). |
| Panel healthy, worker stopped | Check the database host from the worker's network, migration rights, retention range and configured provider URLs and keys. Run `./quip doctor` in the correct installation. Avoid changing a volume's password to fix a connection error. |
| Settings look empty after moving | Confirm the operator directory, Compose project and database identity before initializing anything. Restore the [matching state](deployment.md#what-to-preserve). |

For managed Docker, check the service and worker separately. These commands send no chat messages.

```sh
docker compose ls --filter name=quip
docker exec quip-bot-1 curl -fsS http://127.0.0.1:8787/state
docker exec quip-bot-1 curl -fsS http://127.0.0.1:8080/health
docker exec -it quip-bot-1 legba doctor
```

## Connected but silent

1. Look in **Conexiones**. A token identifies the bot. Check platform activity after a polling cycle or Gateway connection. A webhook installation is reported separately.
2. Look in **Chats** and refresh after changes from another client. Zero linked chats can be correct, even when the bot belongs to groups. Check the destination ID privately. Use [a fresh invitation](setup.md#invitations-and-activation) only if that scope is unlinked. Old language settings alone cannot authorize a conversation.
3. Inspect **Diagnóstico** in `/setup` and `!quip translation status`. Select two different languages and confirm activation. Verify any pinned provider. The sample preview needs no provider.
4. On [Telegram](telegram-implementation.md), commands working while ordinary messages fail suggests group privacy. Check bot visibility, send permissions and whether the sender is anonymous. For conflicting polling consumers check for an existing webhook or another instance before changing anything.
5. On [Discord](discord.md), check Gateway, the command installation scope, Message Content Intent, channel overrides and thread permissions. Confirm the exact channel or thread is linked. Bots and direct messages are ignored.
6. Check activity for failures and [queue pressure](work.md). After a partial or uncertain send, inspect the destination before attempting another request. Duplicate suppression may intentionally skip the same message ID.

## Text and audio

| Symptom | Next check |
| --- | --- |
| Unexpected model | Read the saved primary heading, shared settings, translation overrides and chat selection. Check [fallback rules](providers.md#reasoning-and-retries). A model shortcut and a catalog match alone cannot prove which route generated a reply. |
| Provider rejects requests | For 401 check credential origin and account. For 404 check the base path and model ID. For 429 check quota, parallel requests and retry timing. Verify structured output support before changing models. Avoid repeated billable retries. |
| Caption translates but audio is missing | Check the explicit transcription URL, model, key, FFmpeg and input limits. Enable **Transcribir notas de voz** in the destination. Telegram can translate a caption independently. |
| Written translation, no speech | This is expected with spoken replies off. For audio output also configure synthesis, a voice, libopus and platform permissions. See [voice setup](providers.md#voice-notes). |
| Context appears missing | Check history in **Privacidad**, age limits and topic scope. Long pairs may exceed the [prompt budget](privacy.md#local-records). A language hint is separate from a glossary term. |
| Mentions ignored | Confirm active translation, both assistant switches and an explicit bot mention. Web search has its own switch and key. |

For a reproducible report include revision, launch mode, platform, failing step, approximate time, sanitized status and whether the [offline checks](demo.md) pass. For a possible credential exposure use the [private reporting process](../SECURITY.md).
