#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
: "${TEST_DATABASE_URL:?Set TEST_DATABASE_URL to a disposable PostgreSQL database}"
export SQLX_OFFLINE=true
unset DATABASE_URL
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
python3 -B -m unittest discover -s tests -p 'test_*.py'
cargo test --locked --test modes --test phase1
cargo clippy --locked --all-features --all-targets -- -D warnings
cargo test --locked --all-features
./scripts/audit.sh
