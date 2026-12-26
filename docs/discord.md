# Quip on Discord

## Setup

1. Create an application and bot in the Discord Developer Portal. Enable **Message Content Intent**. Quip receives events through Gateway. Leave the Interactions Endpoint URL empty.
2. Follow the [operator guide](setup.md) using the bot token. After connecting, Quip registers the global `/setup` command. Allow time for registration to appear.
3. Choose **Vincular chat → Discord** or run `./quip invite discord --link` in a private terminal. Install through the generated link with the bot and application command scopes. If already installed, check those scopes. Limit visibility to the intended channels.
4. Grant the bot **View Channel**, **Read Message History**, **Send Messages** and **Embed Links**. Threads also need **Send Messages in Threads**. Leave server management permissions off.
5. As server owner or a member with **Administrator**, use `/setup code:…` in the intended channel. The menu is private to the admin. Choose two languages and confirm activation. Reopen `/setup` to change them. Each channel or thread needs a separate link. Direct messages and bot messages are ignored.

## Providers and spending

Set a spending limit with the provider and check usage after the first translation. Leave fallback models unset to avoid additional paid attempts. Voice, longer prompts and web search can add charges. Review [what each provider receives](privacy.md#provider-routing) with participants before enabling a channel.

## Commands and first test

Run `!quip translation status` and send a short sentence in a selected language. Expect an embed reply. Admins can use `!quip translation activate es ja` or append `ru` to translate Russian into Spanish. Both initial [codes](language-matrix.md) are required. `!quip translation deactivate` pauses translation and mention answers. See [conversation preferences](../README.md#conversation-preferences).

## Voice and memory

Ordinary text and the first matching audio attachment can generate two translation requests plus transcription. Enable voice under `/setup` after [configuring voice services](../README.md#voice-requirements). Spoken replies also need **Attach Files** and **Send Voice Messages**. History starts off. Enabling it shares recent messages across the channel and stores speaker hints. Review [retention](privacy.md#retention-and-purge).

## Migration and rollback

Existing channels need fresh invitations after [upgrading](deployment.md#upgrading-from-older-builds). Use `/setup` to pause or unlink. For a release rollback, pause writes and follow [database recovery](deployment.md#recovery). Review the registered slash command if reverting to a version without interactions.
