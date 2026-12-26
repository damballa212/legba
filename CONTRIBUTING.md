# Contributing to Quip

Start with [issue #1](https://github.com/damballa212/legba/issues/1). Pick one primary task, identify its acceptance criteria and check for overlapping work. Keep changes focused. Use English for code and documentation and synthetic examples for tests. Preserve the [Legba compatibility identifiers](README.md#legba-compatibility).

## Branch and documentation

Create a feature branch from current `origin/main` and target `main` in the PR. Existing clones tracking the previous default branch can run `git fetch origin main` and `git remote set-head origin main`. Check `git status -sb` and `git branch -vv` first. If your local default still has the former name, rename that branch with `git branch -m master main` and set its upstream with `git branch --set-upstream-to=origin/main main`. Preserve local commits and resolve any existing local `main` before renaming.

Keep the [documentation index](docs/README.md) and [settings reference](docs/providers.md#direct-worker-settings) synchronized with new pages and configuration. For a focused check run `python3 -B -m unittest discover -s tests -p 'test_docs.py'` from the repository root. Verify rendered navigation, screenshots and examples with synthetic data.

## Local checks

For a first pass without services, follow the [offline demo](docs/demo.md). For full verification, use an isolated checkout without a personal `.env` or inherited integration credentials.

1. Prepare stable Rust with rustfmt, Clippy and the [Wasm toolchain](docs/setup.md#native-panel), Python 3.10+, cargo-audit 0.23.0 and FFmpeg with libopus.
2. Create an empty, disposable local PostgreSQL 17 database dedicated to this run. Set `TEST_DATABASE_URL` privately in the test shell. Verify the database name and host before running tests. Never use a shared database. Tests apply migrations, write fixtures and can purge rows across entire tables.
3. Run `./verify.sh` from the repository root. It checks formatting, builds targets, runs strict Clippy, Python checklist tests and Rust tests, then checks dependencies. Cargo and the audit step may need network access. Leave live provider tests disabled.
4. Record failures and skipped checks. Discard only the dedicated test database after the run. Review the [dependency exceptions](docs/dependency-review.md) when changing dependencies, targets or features.

## Pull request checklist

Use the [PR template](.github/PULL_REQUEST_TEMPLATE.md). For roadmap work keep `Refs #1` and one primary task on separate lines above the headings. For example, this documentation task uses

```text
Refs #1
Task: F6.3
```

For a contribution outside the roadmap, search for a matching issue first. Replace both header lines with the same issue number, for example `Refs #42` and `Task: #42`. The evidence and checklist requirements are the same.

Mention additional task IDs in the description. Keep the original headings and checkbox wording. Check each item only after completing it.

- Match each acceptance criterion to a specific change or observation.
- Under **Tests**, list commands, results and any gaps.
- Under **Evidence**, include a sanitized observation or run link. Inspect both the diff and evidence for secrets and personal data.
- Under **Rollback**, explain how to undo the change and verify recovery. Include data recovery steps for migrations or retention changes.

The [validator](scripts/check_pr.py) checks the description's structure and completed boxes. Reviewers assess the evidence. [Verify Quip](.github/workflows/verify.yml) runs on pull requests and pushes to `main` with a disposable PostgreSQL service. A successful workflow does not deploy or publish a release.

## Security

Keep credentials, private messages, raw logs, recordings and database dumps out of commits and PRs. Review [data sharing and retention](docs/privacy.md) before changing provider routes or storage. Report vulnerabilities privately through [SECURITY.md](SECURITY.md).
