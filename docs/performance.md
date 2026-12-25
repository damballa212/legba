# Performance and delivery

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
