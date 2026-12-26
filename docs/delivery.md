# Written reply delivery

Use one PostgreSQL database across workers. Pass the incoming message ID and
the full conversation key from `conversation::discord(guild, channel)` or
`InboundTelegramMessage::context_id()` to `delivery::claim`. Raw channel IDs can
collide across platforms. The key assumes one bot identity per platform.

## Caller contract

1. Claim before processing. Stop on an error or `None`. PostgreSQL serializes
   competing claims on the same key. The winner receives a fresh UUID.
2. If processing ends without an attempt, call `finish(false)` to release
   the claim. After a crash, another copy of the event can take over a
   `processing` row after five minutes. A slow worker remains eligible until
   replaced. Its old UUID stops working as soon as another worker takes over.
3. Call `begin_send()` immediately before the first outbound request. Send
   only on `Ok(true)`. This commits `uncertain` before network I/O. Never
   retry an ambiguous request automatically, including in the HTTP client.
4. Call `finish(true)` after the platform acknowledges the complete reply.
   This records `delivered`. On a timeout, error or partial reply, call
   `finish(false)`. The row stays `uncertain` even if the worker crashes
   or cannot record the result.

Both `uncertain` and `delivered` suppress duplicates across restarts.
Exactly-once delivery is impossible here. A crash between authorization
and sending can lose a reply. A multi-part reply can remain incomplete.
Recovery requires another incoming event because there is no stored payload
or replay queue. The record covers one written reply per inbound message.
Edits with the same ID are also suppressed. Voice and other side effects
are outside this mechanism. Telegram records written delivery before optional speech. Discord uses the persistent claim for duplicate suppression so a released pre-send failure can be retried on a repeat event.

## Storage and expiry

`message_delivery` stores only the scoped conversation key (up to 256 bytes),
inbound ID (up to 128 bytes), claim UUID, status and last transition time.
Identifiers can be sensitive. Keep message bodies and error details out of
the keys. Duplicate events do not extend retention.

The [worker](../src/main.rs) calls `delivery::purge(pool, retention_days)` during startup and periodic
retention sweeps even when history is disabled. It removes all states aged
at least the configured number of 24-hour periods (1–365), with a shorter
[chat-specific limit](privacy.md#retention-and-purge) where configured. Watch for
`delivery retention sweep failed` separately from history cleanup. Storage grows
with traffic during the window. Missed sweeps delay deletion. After deletion
a late event can produce another reply. Keep the window longer than the
expected retry period and maximum send duration.

Run `cargo test --test delivery` with `TEST_DATABASE_URL` pointing to a
disposable PostgreSQL database. The retention test purges expired rows
across the entire delivery table.
