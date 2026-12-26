# Reporting a security concern

Keep the details private. In the repository's **Security** tab, use **Report a vulnerability** if available. If that option is unavailable, use a verified private channel to a maintainer. If you cannot find one, ask publicly only how to reach a maintainer privately.

Include the affected version or commit, expected and observed behavior, potential impact, and minimal steps to reproduce with synthetic data. Remove credentials, personal information, and private messages from any examples or logs.

## If a credential was exposed

Revoke or rotate it at the issuing service. Review account usage and access, update the affected [provider or bot configuration](docs/setup.md#credentials-and-lifecycle) and verify the new connection privately. Check dependent routes that may inherit the same key. Removing text from a file or message alone cannot invalidate a credential.

Keep operator directory backups, database dumps, invitation links, QR codes, signed attachment URLs and browser request captures out of reports. The [privacy guide](docs/privacy.md) lists records and external services to consider when assessing impact.

Please coordinate disclosure with the maintainers before sharing details publicly.
