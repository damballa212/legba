#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

# Only exempt inactive lockfile entries. See docs/dependency-review.md.
targets=(x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-pc-windows-msvc aarch64-apple-darwin)
exceptions=()
if [[ $(date -u +%F) < 2027-01-26 ]]; then
    for target in "${targets[@]}"; do
        packages=$(cargo tree --locked --all-features --target "$target" --prefix none -e normal,build,dev --format '{p}')
        if grep -Eq '^(libsqlite3-sys|rsa) v' <<< "$packages"; then
            echo "Inactive package now active on $target. Review dependency exceptions." >&2
            exit 1
        fi
    done
    exceptions=(--ignore RUSTSEC-2026-0459 --ignore RUSTSEC-2023-0071)
fi
cargo audit "${exceptions[@]}"
