# Dependency review

On 2026-12-25, cargo-audit 0.23.0 with the RustSec database dated 2026-12-24 reported 25 advisories in the original lockfile and two after the refresh. The table counts matching package versions in the resolved runtime and build trees. It does not imply that an advisory is reachable. Only Linux x86-64 was compiled and tested here.

| Cargo target | Before | After |
| --- | ---: | ---: |
| x86_64-unknown-linux-gnu | 14 | 0 |
| aarch64-unknown-linux-gnu | 14 | 0 |
| x86_64-pc-windows-msvc | 14 | 0 |
| aarch64-apple-darwin | 14 | 0 |

Run `cargo audit` for the full lockfile and `cargo tree --locked --all-features --target TARGET -e normal,build,dev` for each target.

## Temporary exceptions

The lockfile retains [libsqlite3-sys](https://rustsec.org/advisories/RUSTSEC-2026-0459.html) and [rsa](https://rustsec.org/advisories/RUSTSEC-2023-0071.html). Neither appears in the active trees above with all project features, including `discord-admin`. These exceptions apply only while the packages are inactive.

Owner @damballa212. Recheck by 2027-01-25, and immediately on SQLx feature, supported target or dependency changes. Remove each exception once its package leaves the lockfile or the advisory is resolved.
