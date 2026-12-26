# Quip documentation

Quip translates messages between two languages in a Telegram chat or Discord channel. Start with the [project overview](../README.md) or choose the task below. The guides use the Spanish labels from the operator panel.

## Try it or connect a bot

| Goal | Guide |
| --- | --- |
| Try synthetic translations without credentials | [Offline demo](demo.md) |
| Install Docker or run natively, sign in and issue an invitation | [Operator guide](setup.md) |
| Connect a group, private chat or forum topic | [Telegram](telegram-implementation.md) |
| Connect a server channel or thread | [Discord](discord.md) |
| Change a model, choose a backup, transcribe audio or enable spoken replies | [Provider settings](providers.md) |
| Resolve a silent bot or missing conversation | [Troubleshooting](troubleshooting.md) |

## Manage a conversation

- [Commands and permissions](commands.md) covers enrollment, activation, personal preferences and administrator actions.
- [Language matrix](language-matrix.md) explains direction, validation and the limits of language detection.
- [Profiles and glossary](profiles.md) describes regional tone and shared terminology.
- [Privacy and retention](privacy.md) identifies what leaves the installation, what is stored and how to handle deletion.

## Operate and develop

The Rust worker receives Telegram polling updates or Discord Gateway events. A linked conversation supplies authorization and settings. Work is ordered per conversation. Voice input is transcribed before translation. Quip validates the text result before delivery. A separate HTTP API returns results to trusted callers. The optional Leptos panel manages the worker and exposes its own private listener.

| Area | Reference |
| --- | --- |
| Service operation | [Deployment, backup and recovery](deployment.md) · [HTTP contracts](http.md) |
| Reliability | [Queue and overload](work.md) · [Written delivery and duplicates](delivery.md) · [Local benchmarks](performance.md) |
| Contributions | [Local checks and PRs](../CONTRIBUTING.md) · [Dependency review](dependency-review.md) · [Private reporting](../SECURITY.md) |
| Release review | [Beta notes and limits](beta.md) · [Project identity](identity.md) · [Roadmap](https://github.com/damballa212/legba/issues/1) |
