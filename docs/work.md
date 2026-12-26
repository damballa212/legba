# Conversation work

Each new `AppState` owns one in-memory scheduler shared by its clones. Use
`state.work.submit(community, channel, user, kind, future)` on a Tokio runtime
with time enabled. Pass stable IDs prefixed by platform. A conversation is the
exact pair of community and channel strings. A user's limit spans communities.
Use `Mention` for the entire mention response, including any search.

| Scope | Waiting plus running | Running | Execution timeout |
| --- | ---: | ---: | ---: |
| All work | 128 | 16 | |
| Per community | 32 | 6 | |
| Per user | 8 | 2 | |
| Per conversation | 16 | 1 | |
| Translation across all conversations | 96 | 12 | 60 s |
| Voice across all conversations | 16 | 2 | 180 s |
| Mention across all conversations | 32 | 4 | 120 s |

All applicable limits must hold. Admission is synchronous and ordered by
acquisition of the queue lock. A full admission quota or missing runtime
returns `false` and drops the new future without polling it. Accepted work
returns `true` even if it must wait. A running slot is reserved before spawning.
There is no task per waiting job, retry, persistence or delivery guarantee.

On admission and slot release, the scheduler starts the oldest eligible
conversation head until no more can run. A blocked head keeps its position.
Other conversations may pass it. All users and kinds in one conversation
share a single FIFO. The deadline starts when the task begins execution.
Queue time has no separate deadline.

Each future runs in its own Tokio task. Completion, panic unwinding and
timeout release its slot and trigger another scan. Timeout drops the future.
Keep all work inside the submitted future and yield during long operations.
Blocking code can defeat the deadline, detached tasks can outlive it, and
external side effects cannot be rolled back.

The scheduler derives quotas from live jobs and caches no idle keys or
results. It tracks at most 128 job keys and uses a temporary set of at most
128 conversation keys per scan. Limits count jobs, not payload bytes.

## Adapter behavior

A provider deadline covers one [text request chain](providers.md#reasoning-and-retries) within a job. A queue slot can also cover validation, audio conversion and platform calls. Reconnecting a worker can lose waiting jobs. A [delivery claim](delivery.md) helps suppress duplicate replies and cannot reconstruct the queue.

Telegram topics with an explicit thread ID and topic marker use separate conversation queues within the same chat quota. [Operator input limits](http.md#translation-and-questions) apply independently of job counts.

A full Discord queue drops the event and logs a warning. The original stays visible. Telegram polling leaves the first rejected update and subsequent updates pending for retry. The optional Telegram webhook responds with 429 if it cannot enqueue a message. A successful HTTP acknowledgement confirms admission only. The queue is per process. Ordering across multiple independent bot processes is outside this guarantee. Run a single consumer per platform when ordering matters.

The operator translation API permits eight simultaneous requests per process and rejects excess requests with 429. HTTP transcription returns data to the caller. Only the chat adapters deliver voice replies. The operator API is private and has no end-user identity. Do not expose it as a public client API.
