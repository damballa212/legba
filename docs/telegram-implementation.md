# Quip on Telegram

## Setup

1. Create a bot with `/newbot` in @BotFather. Keep its token private. Follow the [operator guide](setup.md).
2. Run `./quip telegram`. For automatic group translation, inform members and allow the bot to read ordinary messages. With permission, run `./quip telegram --disable-privacy` or change group privacy via @BotFather `/setprivacy`. Re-add the bot if required. This changes visibility across groups for this bot. Grant permission to send messages and optionally voice notes.
3. Choose **Vincular chat → Telegram** or run `./quip invite telegram --link` and open the link as a group owner or administrator. Choose the intended group. The link carries a one-time `startgroup` payload. If the bot is already there, use `/setup CODE` with the payload. Group commands may be visible. Avoid exposing unused codes. For a direct chat, send `/start CODE` privately to the bot.
4. Choose two languages and confirm activation. Reopen `/setup` to edit settings. Use `/setup@BotUsername` where multiple bots are present. Quip verifies group admins through Telegram on each protected change. It ignores anonymous senders and channel posts. A direct chat is controlled by its participant.

### How polling works

**Long polling** means Quip asks Telegram for new messages over an outgoing HTTPS connection. Telegram can hold the request open until a message arrives. Quip immediately asks again. There is no public listener to configure. A full queue leaves unaccepted updates pending. Admission does not guarantee delivery after a process crash.

**Conectado** confirms recent polling activity. A bot can belong to a group without an active Quip link. Match the intended destination by ID in **Chats** or `./quip links`, especially when groups have similar titles. Confirm `/setup` in that group before sending any test content.

## Providers and spending

Start with text only. Review [provider sharing](privacy.md#provider-routing) and set spending limits before allowing new groups. Private enrollment is the default.

## Commands and first test

After linking, run `!quip translation status` and send a short sentence in one selected language. Expect a reply in the other language. Admins can use `!quip translation activate es ja` with exactly two distinct [codes](language-matrix.md) or `!quip translation deactivate`. Mention answers require active translation, the bot username and both assistant switches. See [conversation preferences](../README.md#conversation-preferences).

## Scope and limits

The link, activation, language pair, provider, voice, history switch and retention apply across topics. When Telegram marks a message as a topic message and supplies a positive thread ID, Quip replies in that topic. Each such topic has separate history, language hints, assistant and search switches, profile, glossary, delivery tracking and queue ordering. Other messages use chat scope. Older chat records remain there.

Quip handles text and voice notes. A voice caption is translated together with the transcript, or on its own when audio is unavailable. Captions cannot run commands. Written replies split at up to 4,096 UTF-16 units, with translations or answers first. Delivery stops on the first failed part. Review [partial sends](delivery.md) before retrying.

## Voice and memory

For written output only, [configure a transcription service](providers.md#voice-notes), then enable **Voz → Transcribir audio** in `/setup`. Leave **Responder con voz** off. **Privacidad → Guardar historial** controls shared context separately. These features start off. [Event and delivery metadata](privacy.md#local-records) can still be recorded.

## Migration and rollback

Back up first and stop the old consumer. An existing webhook blocks polling. Inspect with `./quip telegram`. Only when ready to switch, run `./quip telegram --delete-webhook`. This requests preservation of pending updates. A polling conflict can also indicate another process using the same token. Check the consumer before retrying.

After upgrading, verify existing links, language pairs, activation, transcription and history. Only unlinked destinations need fresh authorization, including installations that predate private linking. See [upgrade steps](deployment.md#upgrading-from-older-builds).

Advanced direct deployments can keep `TELEGRAM_WEBHOOK_SECRET` with a bot token to select the [legacy webhook](http.md#health-and-webhook). Configure Telegram to deliver messages and callback queries. Use HTTPS and the matching secret header. For rollback, stop polling before restoring a previous registration. Follow the [database recovery guide](deployment.md#recovery).
