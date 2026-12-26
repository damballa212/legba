# Performance and delivery

These are historical measurements of a local translation workload. They exclude real provider latency, audio conversion, the panel and platform delivery. For current operational symptoms compare [queue behavior](work.md) with [provider timeouts](providers.md#reasoning-and-retries) before attributing delays to PostgreSQL.

## Budgets set before tuning

The local reference workload uses a warm Rust debug build, PostgreSQL 17 over a local socket, one active conversation and a loopback mock. Each group uses five prior messages, a neutral profile and 0, 100 or 1,000 unrelated speakers. After five warmups, 50 successful translations per group must satisfy these targets.

| Metric | Target per group |
| --- | --- |
| End-to-end text service latency | p50 ≤ 15 ms and p95 ≤ 40 ms |
| Connection acquisition probe immediately before each request | p95 ≤ 5 ms |
| Normal provider calls | One per delivered response, no fallback or errors |
| Context | ≤ 8 KiB per serialized request in this fixture, ≤ 800 synthetic tokens per result |
| Database statements | At most 6 application statements per successful translation, independent of speaker count |
| Quality | Identical accepted translation and direction, all language matrix checks green |

The fixture counts a token as a whitespace-delimited word in request message content or the mock response. It measures a reproducible input size proxy. It cannot estimate a provider invoice. A delivery here is the test consumer receiving the validated result. Separate reliability tests cover chat delivery, interruption and duplicate events.

## Reproduction

On a disposable PostgreSQL 17 database, preload `pg_stat_statements` and allow the test role to create that extension. Export `TEST_DATABASE_URL` for that database only. Run `QUIP_BENCHMARK=1 cargo run --locked --example performance` alone with no competing queries. The harness applies migrations and writes synthetic data. Discard the test database between runs.

The baseline is commit `03481bd`. The comparison is the F4 implementation in the same branch, using the same harness, Rust 1.101.0 debug build without debug symbols, PostgreSQL 17.12 with one CPU, a fresh memory-backed database per run, and no real credentials.

| Speakers | p50 before → after (µs) | p95 before → after (µs) | Pool p95 before → after (µs) | SQL per result |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 1703 → 1399 | 2250 → 1815 | 55 → 50 | 7 → 5 |
| 100 | 1649 → 1524 | 1870 → 1670 | 50 → 52 | 7 → 5 |
| 1000 | 1591 → 1404 | 1832 → 1553 | 47 → 47 | 7 → 5 |

Each group delivered 50 of 50 expected answers in both runs. Each used 50 provider calls, zero fallbacks and zero errors, with a maximum 3,459 request bytes and 402 synthetic tokens per result. The stable reduction is two SQL statements on this warm path. Timing varies with host load. These figures exclude platform configuration, queueing, the delivery journal and network costs outside loopback.

The active sender and at most five complete history pairs now share one query. Pairs also share a 4,096-byte limit. A recent speaker record needs no refresh for one minute. A new or stale speaker can cost one additional statement. Mention settings and the language pair use one read. Provider selection, attempts, validation and [delivery](delivery.md) are separate signals. A validated response is not confirmation of receipt.
