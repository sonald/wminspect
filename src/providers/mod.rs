//! Whoever answers questions. A provider takes requests without blocking and delivers
//! exactly one completion for each it has accepted, from whatever thread it likes.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use crate::runtime::{Completion, Outcome, Request, RequestId};

pub mod mock;
#[cfg(feature = "models")]
pub mod systemone;

pub trait DecisionProvider: Send + Sync {
    /// Queue the requests. The ones that do not fit are named in the error; all others are
    /// accepted.
    fn submit(&self, batch: Vec<Request>) -> Result<(), QueueError>;

    /// These are not needed any more. A request that has not been sent yet completes as
    /// cancelled; one that has may still be answered.
    fn cancel(&self, requests: &[RequestId]);
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the queue is full; {} requests were turned away", rejected.len())]
pub struct QueueError {
    pub rejected: Vec<RequestId>,
}

/// Receives completions.
pub type Deliver = Box<dyn Fn(Completion) + Send + Sync>;

/// Does the actual work for one batch and may block.
pub trait Backend: Send + Sync {
    /// Requests that can share one call: same inputs, different questions.
    fn answer(&self, batch: &[Request]) -> Vec<Outcome>;
}

struct Queue {
    waiting: VecDeque<Request>,
    closed: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
    capacity: usize,
    deliver: Deliver,
}

/// A bounded queue in front of worker threads.
pub struct Pool {
    shared: Arc<Shared>,
}

/// Questions about the same inputs that go out together at most.
const MAX_BATCH: usize = 8;

impl Pool {
    pub fn start(
        backend: Arc<dyn Backend>,
        workers: usize,
        capacity: usize,
        deliver: Deliver,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                waiting: VecDeque::new(),
                closed: false,
            }),
            ready: Condvar::new(),
            capacity,
            deliver,
        });
        for _ in 0..workers {
            let (shared, backend) = (shared.clone(), backend.clone());
            thread::spawn(move || {
                while let Some(batch) = shared.next_batch() {
                    let outcomes = backend.answer(&batch);
                    for (request, outcome) in batch.iter().zip(outcomes) {
                        (shared.deliver)(Completion {
                            request: request.id,
                            outcome,
                        });
                    }
                }
            });
        }
        Pool { shared }
    }
}

impl Shared {
    fn next_batch(&self) -> Option<Vec<Request>> {
        let mut queue = self.queue.lock().unwrap();
        loop {
            if queue.closed {
                return None;
            }
            if let Some(first) = queue.waiting.pop_front() {
                let mut batch = vec![first];
                let mut rest = VecDeque::new();
                for request in std::mem::take(&mut queue.waiting) {
                    if batch.len() < MAX_BATCH && request.inputs == batch[0].inputs {
                        batch.push(request);
                    } else {
                        rest.push_back(request);
                    }
                }
                queue.waiting = rest;
                return Some(batch);
            }
            queue = self.ready.wait(queue).unwrap();
        }
    }
}

impl DecisionProvider for Pool {
    fn submit(&self, batch: Vec<Request>) -> Result<(), QueueError> {
        let mut queue = self.shared.queue.lock().unwrap();
        let mut rejected = Vec::new();
        for request in batch {
            if queue.waiting.len() < self.shared.capacity {
                queue.waiting.push_back(request);
            } else {
                rejected.push(request.id);
            }
        }
        self.shared.ready.notify_all();
        if rejected.is_empty() {
            Ok(())
        } else {
            Err(QueueError { rejected })
        }
    }

    fn cancel(&self, requests: &[RequestId]) {
        let unwanted: HashSet<RequestId> = requests.iter().copied().collect();
        let mut dropped = Vec::new();
        self.shared.queue.lock().unwrap().waiting.retain(|request| {
            let keep = !unwanted.contains(&request.id);
            if !keep {
                dropped.push(request.id);
            }
            keep
        });
        for request in dropped {
            (self.shared.deliver)(Completion {
                request,
                outcome: Outcome::Cancelled,
            });
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // Workers finish the call they are in; nobody waits for them.
        self.shared.queue.lock().unwrap().closed = true;
        self.shared.ready.notify_all();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::core::facts::{Fact, Value};
    use crate::dsl::v2::ast::Ask;
    use crate::runtime::{Answer, Content, Projected, Verdict};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Duration;

    pub(crate) fn request(id: RequestId, input: &str) -> Request {
        Request {
            id,
            name: "intent".into(),
            ask: Ask::Choose,
            prompt: "?".into(),
            options: vec!["a".into(), "b".into()],
            inputs: vec![Projected {
                name: "window.title".into(),
                content: Content::Fact(Fact::Known(Value::str(input))),
            }],
        }
    }

    /// Reports each batch and holds it until told to go on.
    struct Gate {
        batches: Mutex<Sender<Vec<RequestId>>>,
        go: Mutex<Receiver<()>>,
    }

    impl Backend for Gate {
        fn answer(&self, batch: &[Request]) -> Vec<Outcome> {
            let ids = batch.iter().map(|request| request.id).collect();
            self.batches.lock().unwrap().send(ids).unwrap();
            self.go.lock().unwrap().recv().unwrap();
            let answer = Answer {
                verdict: Verdict::Choice("a".into()),
                confidence: None,
                model: None,
            };
            vec![Outcome::Answer(answer); batch.len()]
        }
    }

    #[test]
    fn the_queue_is_bounded_and_batches_share_inputs() {
        let (batch_sender, batches) = channel();
        let (go, gate) = channel();
        let (done, completions) = channel();
        let backend = Gate {
            batches: Mutex::new(batch_sender),
            go: Mutex::new(gate),
        };
        let deliver = move |completion| {
            let _ = done.send(completion);
        };
        let pool = Pool::start(Arc::new(backend), 1, 4, Box::new(deliver));
        let patience = Duration::from_secs(5);

        pool.submit(vec![request(1, "x")]).unwrap();
        assert_eq!(batches.recv_timeout(patience).unwrap(), [1]);
        // The worker is busy; four more fit, the rest does not.
        let more = [(2, "y"), (3, "z"), (4, "y"), (5, "y"), (6, "y"), (7, "z")];
        let more = more.map(|(id, input)| request(id, input)).to_vec();
        assert_eq!(pool.submit(more).unwrap_err().rejected, [6, 7]);
        pool.cancel(&[5, 1]);
        let cancelled = completions.recv_timeout(patience).unwrap();
        assert_eq!(
            (cancelled.request, cancelled.outcome),
            (5, Outcome::Cancelled)
        );

        for batch in [vec![2, 4], vec![3]] {
            go.send(()).unwrap();
            assert_eq!(batches.recv_timeout(patience).unwrap(), batch);
        }
        go.send(()).unwrap();
        let mut answered: Vec<_> = (0..4)
            .map(|_| completions.recv_timeout(patience).unwrap().request)
            .collect();
        answered.sort();
        // Request 1 was already on its way when it was cancelled.
        assert_eq!(answered, [1, 2, 3, 4]);
    }
}
