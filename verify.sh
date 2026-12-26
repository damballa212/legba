#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
: "${TEST_DATABASE_URL:?Set TEST_DATABASE_URL to a disposable PostgreSQL database}"
export SQLX_OFFLINE=true
unset DATABASE_URL
cargo fmt --all -- --check
cargo fmt --manifest-path web/Cargo.toml -- --check
./scripts/build-web.sh
cargo clippy --locked --manifest-path web/Cargo.toml --target wasm32-unknown-unknown --release -- -D warnings
cargo check --locked --features panel --all-targets
cargo clippy --locked --features panel --all-targets -- -D warnings
python3 -B -m unittest discover -s tests -p 'test_*.py'
cargo test --locked --features panel
./scripts/audit.sh
