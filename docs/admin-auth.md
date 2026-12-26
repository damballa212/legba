# Discord HTTP administration

Compile with `cargo build --locked --features discord-admin` for isolated tests. The standard binary excludes this module. Enabling it requires `DISCORD_ADMIN_ENABLED=true`, `DISCORD_BOT_TOKEN` and `API_ADMIN_TOKEN`. Translation, chat and transcription keep their existing API authentication.

Use HTTPS. Send the API token in `Authorization` with the Bearer scheme or in `X-API-Key`. Send the guild owner's separate OAuth2 access token with the `identify` scope in one `X-Discord-Access-Token` header, without a prefix. Redact all three headers in proxy and application logs.

Quip checks the API token first. It removes the Discord header and uses the shared client without redirects to identify the user at Discord's `/users/@me`. The bot independently retrieves the guild and verifies both memberships. Only the current human owner can proceed. Missing or ambiguous credentials, failed lookups and identity mismatches deny access.

The optional [audit smoke test](../test_ai.sh) expects the owner token in the local environment as `DISCORD_ACCESS_TOKEN`, together with `GUILD_ID` and `API_ADMIN_TOKEN`. It contacts Discord and the configured AI provider, so run it only with explicit permission in a test guild.

Audit findings for `@everyone` and managed roles require manual review. Automatic proposals skip those changes. Quip rejects empty or unauthorized action sets before saving or previewing a proposal. Inspect every proposed change and review the rollback limits below before confirming.

## Speech delivery

POST to `/guilds/{guild_id}/transcribe` returns a transcript and translation only. Callers migrating from automatic Discord speech delivery must explicitly request `/guilds/{guild_id}/transcribe-and-post` with the same body, a destination `channel_id` and both credentials above. Speech is optional and requires configured TTS. The response confirms transcription only. The bounded background task checks channel membership in the guild before attempting delivery.

## Plan checks

Bind the plan to the route guild before calling `authorize_plan`. Repeat the check before dry-run, confirmation and application. Discord state can change between requests. The agent checks generated plans before preparing a preview.

- Channels and categories must belong to the guild. Channel changes require View Channel and Manage Channels. Applicable denials block the action even when another overwrite grants access. Administrator bypasses channel denials.
- Role changes require Manage Roles. New roles start with zero permissions. Existing roles can only lose permissions relative to the verified current value. Targets must be unmanaged, below the bot and outside its own roles. The everyone role is protected.
- Channel overwrites also require Manage Roles. Only new deny-only rules for eligible roles are supported. Member targets and replacements are blocked because rollback deletes the rule.
- The agent accepts only the tool assigned to its intent. Clarification cannot select a tool.

## Preview, confirmation and recovery

Keep this module disabled outside isolated tests. Each HTTP operation rechecks the caller. Review the preview, including sensitive actions, before confirming a plan. A draft moves through dry run and confirmation once. The server claims the confirmed plan in PostgreSQL before any change. An existing plan cannot be replaced by saving a new set of actions. Competing attempts lose the state transition. The owner can request rollback of a completed plan once. Reversal uses the saved steps in reverse order.

A normal run records the intention before each Discord write and persists the reverse action as soon as Discord confirms the effect. A failure stops subsequent steps. An interruption can leave an applying or rolling-back plan with an attempting or uncertain step. Discord changes and database writes cannot form one transaction. A missing acknowledgement is insufficient evidence that a mutation failed.

For reconciliation, disable administration and retain the original plan, action IDs, execution steps and audit rows. Compare each step with current guild state and the Discord audit log, starting at the first unconfirmed effect. Record the decision privately. Do not reset the plan to confirmed. Have the guild owner review a separate corrective plan for any outstanding effects. Quip blocks automatic replay of these states. An old plan missing complete reverse actions also requires manual review.

Audit writes use plain action and status values. Older JSON-quoted rows remain readable. Plan audit metadata includes IDs and counts. Administrative records, including planned and prior resource values, need an independent retention policy. Do not paste those rows or tokens in public reports.
