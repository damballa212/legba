//! Bounded, process-local work scheduling. See docs/work.md for the policy.
use std::{
    collections::{HashSet, VecDeque},
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::{runtime::Handle, time::timeout};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Translation,
    Voice,
    Mention,
}

struct Limit {
    outstanding: usize,
    running: usize,
}

const GLOBAL: Limit = Limit {
    outstanding: 128,
    running: 16,
};
const COMMUNITY: Limit = Limit {
    outstanding: 32,
    running: 6,
};
const USER: Limit = Limit {
    outstanding: 8,
    running: 2,
};
const CONVERSATION: Limit = Limit {
    outstanding: 16,
    running: 1,
};

impl Kind {
    fn limit(self) -> Limit {
        match self {
            Self::Translation => Limit {
                outstanding: 96,
                running: 12,
            },
            Self::Voice => Limit {
                outstanding: 16,
                running: 2,
            },
            Self::Mention => Limit {
                outstanding: 32,
                running: 4,
            },
        }
    }

    fn deadline(self) -> Duration {
        Duration::from_secs(match self {
            Self::Translation => 60,
            Self::Voice => 180,
            Self::Mention => 120,
        })
    }
}

struct Key {
    community: String,
    channel: String,
    user: String,
    kind: Kind,
}

impl Key {
    fn conversation(&self) -> (&str, &str) {
        (&self.community, &self.channel)
    }

    fn fits<'a>(&self, jobs: impl Iterator<Item = &'a Key>, cap: fn(Limit) -> usize) -> bool {
        let (mut community, mut channel, mut user, mut kind) = (0, 0, 0, 0);
        for job in jobs {
            community += usize::from(job.community == self.community);
            channel += usize::from(job.conversation() == self.conversation());
            user += usize::from(job.user == self.user);
            kind += usize::from(job.kind == self.kind);
        }
        community < cap(COMMUNITY)
            && channel < cap(CONVERSATION)
            && user < cap(USER)
            && kind < cap(self.kind.limit())
    }
}

struct Job {
    key: Arc<Key>,
    future: Pin<Box<dyn Future<Output = ()> + Send>>,
    deadline: Duration,
}

#[derive(Default)]
struct Queue {
    waiting: VecDeque<Job>,
    running: Vec<Arc<Key>>,
}

impl Queue {
    fn accepts(&self, key: &Key) -> bool {
        self.waiting.len() + self.running.len() < GLOBAL.outstanding
            && key.fits(
                self.running
                    .iter()
                    .map(Arc::as_ref)
                    .chain(self.waiting.iter().map(|job| job.key.as_ref())),
                |limit| limit.outstanding,
            )
    }

    fn take_ready(&mut self) -> Option<Job> {
        if self.running.len() >= GLOBAL.running {
            return None;
        }
        // A blocked head also blocks later jobs in the same conversation.
        let mut seen = HashSet::new();
        let index = self.waiting.iter().enumerate().find_map(|(index, job)| {
            (seen.insert(job.key.conversation())
                && job
                    .key
                    .fits(self.running.iter().map(Arc::as_ref), |limit| limit.running))
            .then_some(index)
        })?;
        let job = self.waiting.remove(index)?;
        self.running.push(job.key.clone());
        Some(job)
    }
}

#[derive(Clone, Default)]
pub struct Work {
    queue: Arc<Mutex<Queue>>,
}

impl Work {
    /// Returns false without polling the future if full or outside a Tokio runtime.
    pub fn submit(
        &self,
        community: String,
        channel: String,
        user: String,
        kind: Kind,
        future: impl Future<Output = ()> + Send + 'static,
    ) -> bool {
        self.enqueue(Job {
            key: Arc::new(Key {
                community,
                channel,
                user,
                kind,
            }),
            future: Box::pin(future),
            deadline: kind.deadline(),
        })
    }

    fn enqueue(&self, job: Job) -> bool {
        let Ok(runtime) = Handle::try_current() else {
            return false;
        };
        {
            let mut queue = self.queue.lock().expect("work queue poisoned");
            if !queue.accepts(&job.key) {
                return false;
            }
            queue.waiting.push_back(job);
        }
        self.dispatch(&runtime);
        true
    }

    fn dispatch(&self, runtime: &Handle) {
        loop {
            let next = self.queue.lock().expect("work queue poisoned").take_ready();
            let Some(Job {
                key,
                future,
                deadline,
            }) = next
            else {
                return;
            };
            let kind = key.kind;
            let slot = Slot {
                work: self.clone(),
                key,
                runtime: runtime.clone(),
            };
            runtime.spawn(async move {
                let _slot = slot;
                if timeout(deadline, future).await.is_err() {
                    tracing::warn!(?kind, "Work timed out");
                }
            });
        }
    }
}

// Tokio isolates task panics. Unwinding releases the slot just like normal completion.
struct Slot {
    work: Work,
    key: Arc<Key>,
    runtime: Handle,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.work
            .queue
            .lock()
            .expect("work queue poisoned")
            .running
            .retain(|key| !Arc::ptr_eq(key, &self.key));
        self.work.dispatch(&self.runtime);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Kind::*;
    use tokio::sync::oneshot;

    fn job(community: usize, channel: usize, user: usize, kind: Kind) -> Job {
        Job {
            key: Arc::new(Key {
                community: community.to_string(),
                channel: channel.to_string(),
                user: user.to_string(),
                kind,
            }),
            future: Box::pin(std::future::pending::<()>()),
            deadline: kind.deadline(),
        }
    }

    fn check_limit(limit: Limit, make: impl Fn(usize) -> Job) {
        let mut queue = Queue::default();
        for i in 0..limit.outstanding {
            let next = make(i);
            assert!(queue.accepts(&next.key));
            queue.waiting.push_back(next);
            if i < limit.running {
                assert!(queue.take_ready().is_some());
            } else {
                assert!(queue.take_ready().is_none());
            }
        }
        assert!(!queue.accepts(&make(limit.outstanding).key));
    }

    #[test]
    fn admission_and_execution_limits() {
        check_limit(USER, |i| job(i, i, 0, Translation));
        check_limit(COMMUNITY, |i| job(0, i, i, Translation));
        check_limit(CONVERSATION, |i| job(0, 0, i, Translation));
        for kind in [Translation, Voice, Mention] {
            check_limit(kind.limit(), |i| job(i, i, i, kind));
        }
        check_limit(GLOBAL, |i| {
            let kind = if i % 4 == 0 { Mention } else { Translation };
            job(i, i, i, kind)
        });
    }

    #[test]
    fn blocked_voice_keeps_its_place_ahead_of_translation() {
        let mut queue = Queue::default();
        for i in 0..Voice.limit().running {
            queue.waiting.push_back(job(i, i, i, Voice));
            queue.take_ready().unwrap();
        }
        queue.waiting.extend([
            job(3, 9, 3, Voice),
            job(3, 9, 4, Translation),
            job(4, 9, 5, Translation),
        ]);
        assert_eq!(queue.take_ready().unwrap().key.community, "4");
        assert!(queue.take_ready().is_none());
        queue.running.pop();
        queue.running.pop();
        assert_eq!(queue.take_ready().unwrap().key.kind, Voice);
    }

    #[tokio::test]
    async fn slow_job_only_blocks_its_conversation() {
        let work = Work::default();
        let (release, wait) = oneshot::channel();
        let (done, mut finished) = oneshot::channel();
        let (other, progress) = oneshot::channel();
        assert!(
            work.submit("a".into(), "1".into(), "x".into(), Voice, async move {
                wait.await.unwrap();
            })
        );
        assert!(
            work.clone()
                .submit("a".into(), "1".into(), "y".into(), Mention, async move {
                    done.send(()).unwrap();
                })
        );
        assert!(work.submit(
            "a".into(),
            "2".into(),
            "z".into(),
            Translation,
            async move {
                other.send(()).unwrap();
            }
        ));
        timeout(Duration::from_secs(2), progress)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            finished.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        );
        release.send(()).unwrap();
        timeout(Duration::from_secs(2), finished)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn panic_then_timeout_release_slots_and_keys() {
        let work = Work::default();
        let mut first = job(0, 0, 0, Mention);
        first.future = Box::pin(async { panic!("test job failed") });
        assert!(work.enqueue(first));
        let mut slow = job(0, 0, 0, Voice);
        slow.deadline = Duration::from_millis(10);
        assert!(work.enqueue(slow));
        let (done, finished) = oneshot::channel();
        assert!(work.submit(
            "0".into(),
            "0".into(),
            "0".into(),
            Translation,
            async move {
                done.send(()).unwrap();
            }
        ));
        timeout(Duration::from_secs(2), finished)
            .await
            .unwrap()
            .unwrap();
        let queue = work.queue.lock().unwrap();
        assert!(queue.running.is_empty());
        assert!(queue.waiting.is_empty());
    }

    #[tokio::test]
    async fn rejects_excess_without_polling_or_retaining_it() {
        let work = Work::default();
        for i in 0..USER.outstanding {
            assert!(work.enqueue(job(i, i, 0, Translation)));
        }
        let (sent, received) = oneshot::channel();
        assert!(
            !work.submit("a".into(), "b".into(), "0".into(), Voice, async move {
                sent.send(()).unwrap();
            })
        );
        assert!(received.await.is_err());
    }
}
