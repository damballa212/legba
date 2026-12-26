# Dependency review

On 2026-12-25, cargo-audit 0.23.0 with the RustSec database dated 2026-12-24 reported 25 advisories in the original lockfile and two after the refresh. The table counts matching package versions in the resolved runtime and build trees. It does not imply that an advisory is reachable. Only Linux x86-64 was compiled and tested here.

| Cargo target | Before | After |
| --- | ---: | ---: |
| x86_64-unknown-linux-gnu | 14 | 0 |
| aarch64-unknown-linux-gnu | 14 | 0 |
| x86_64-pc-windows-msvc | 14 | 0 |
| aarch64-apple-darwin | 14 | 0 |

Run `cargo audit` for the full lockfile and `cargo tree --locked --target TARGET -e normal,build,dev` for each target. The [verification script](../verify.sh) invokes [the audit policy](../scripts/audit.sh). The four target checks inspect dependency resolution. They do not build or run all four targets.

## Temporary exceptions

The lockfile retains [libsqlite3-sys](https://rustsec.org/advisories/RUSTSEC-2026-0459.html) and [rsa](https://rustsec.org/advisories/RUSTSEC-2023-0071.html). Neither appears in the active trees above. These exceptions apply only while the packages are inactive.

Owner @damballa212. Recheck by 2027-01-25, and immediately on SQLx feature, supported target or dependency changes. Remove each exception once its package leaves the lockfile or the advisory is resolved. Starting on 2027-01-26 UTC the script passes neither exception to cargo-audit. Before then it fails if either package appears in any checked tree.

## Panel

The Leptos crate has a separate `web/Cargo.lock`. CI audits it without exceptions. RustSec reports [RUSTSEC-2024-0436](https://rustsec.org/advisories/RUSTSEC-2024-0436) for the unmaintained `paste` 1.0.15 procedural macro in the Leptos dependency tree. This runs during compilation. Keep the warning visible until upstream removes it. Inspect the chain with `cargo tree --locked --manifest-path web/Cargo.toml --target wasm32-unknown-unknown -i paste`.
