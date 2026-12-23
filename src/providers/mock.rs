//! Answers from a script instead of a model: chosen values, delays, order, abstentions and
//! failures. For tests, demonstrations and trying out rules offline.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::{DecisionProvider, Deliver, QueueError};
use crate::runtime::{Answer, Completion, Outcome, ProviderError, Request, RequestId, Verdict};

/// The first reply whose conditions fit a request is used; without one the answer is an
/// abstention.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    /// Requests that may be under way at a time.
    pub capacity: Option<usize>,
    #[serde(default)]
    pub replies: Vec<Reply>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    /// Name of the decision that asks.
    pub name: Option<String>,
    /// Text that occurs somewhere in the inputs.
    pub contains: Option<String>,

    pub answer: Option<ScriptedAnswer>,
    pub confidence: Option<f64>,
    pub error: Option<ScriptedError>,
    /// Never reply.
    #[serde(default)]
    pub silent: bool,
    #[serde(default)]
    pub delay_ms: u64,
}

/// `true`, `0.4` or `"save_changes"`.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ScriptedAnswer {
    Bool(bool),
    Score(f64),
    Choice(String),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptedError {
    Timeout,
    Disconnected,
    Protocol,
    Refused,
}

impl Script {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))
    }

    fn reply(&self, request: &Request) -> Reply {
        let inputs = serde_json::to_string(&request.inputs).unwrap_or_default();
        let fits = |reply: &&Reply| {
            reply.name.as_ref().is_none_or(|name| *name == request.name)
                && reply.contains.as_ref().is_none_or(|text| {
                    // Compare with the text as it is written in JSON.
                    let text = serde_json::to_string(text).unwrap_or_default();
                    inputs.contains(text.trim_matches('"'))
                })
        };
        self.replies.iter().find(fits).cloned().unwrap_or_default()
    }
}

impl Reply {
    fn outcome(&self) -> Outcome {
        if let Some(error) = self.error {
            let detail = "scripted".to_string();
            return Outcome::Failed(match error {
                ScriptedError::Timeout => ProviderError::Timeout,
                ScriptedError::Disconnected => ProviderError::Disconnected(detail),
                ScriptedError::Protocol => ProviderError::Protocol(detail),
                ScriptedError::Refused => ProviderError::Refused(detail),
            });
        }
        Outcome::Answer(Answer {
            verdict: match &self.answer {
                None => Verdict::Abstain,
                Some(ScriptedAnswer::Bool(value)) => Verdict::Bool(*value),
                Some(ScriptedAnswer::Score(value)) => Verdict::Score(*value),
                Some(ScriptedAnswer::Choice(value)) => Verdict::Choice(value.clone()),
            },
            confidence: self.confidence,
            model: None,
        })
    }
}

#[derive(Default)]
struct Pending {
    /// By the time they are due, then in the order of submission.
    due: BTreeMap<(Instant, RequestId), Outcome>,
    silent: usize,
    closed: bool,
}

struct Shared {
    pending: Mutex<Pending>,
    changed: Condvar,
    deliver: Deliver,
}

pub struct MockProvider {
    script: Script,
    shared: Arc<Shared>,
}

impl MockProvider {
    pub fn start(script: Script, deliver: Deliver) -> Self {
        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending::default()),
            changed: Condvar::new(),
            deliver,
        });
        let worker = shared.clone();
        thread::spawn(move || worker.run());
        Self { script, shared }
    }
}

impl Shared {
    fn run(&self) {
        let mut pending = self.pending.lock().unwrap();
        while !pending.closed {
            let Some((&(at, request), _)) = pending.due.first_key_value() else {
                pending = self.changed.wait(pending).unwrap();
                continue;
            };
            let wait = at.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                pending = self.changed.wait_timeout(pending, wait).unwrap().0;
                continue;
            }
            let outcome = pending.due.remove(&(at, request)).unwrap();
            drop(pending);
            (self.deliver)(Completion { request, outcome });
            pending = self.pending.lock().unwrap();
        }
    }
}

impl DecisionProvider for MockProvider {
    fn submit(&self, batch: Vec<Request>) -> Result<(), QueueError> {
        let mut pending = self.shared.pending.lock().unwrap();
        let mut rejected = Vec::new();
        for request in batch {
            let capacity = self.script.capacity.unwrap_or(usize::MAX);
            if pending.due.len() + pending.silent >= capacity {
                rejected.push(request.id);
                continue;
            }
            let reply = self.script.reply(&request);
            if reply.silent {
                pending.silent += 1;
                continue;
            }
            let at = Instant::now() + Duration::from_millis(reply.delay_ms);
            pending.due.insert((at, request.id), reply.outcome());
        }
        self.shared.changed.notify_all();
        if rejected.is_empty() {
            Ok(())
        } else {
            Err(QueueError { rejected })
        }
    }

    /// Like a call that is already on its way: too late to take back.
    fn cancel(&self, _requests: &[RequestId]) {}
}

impl Drop for MockProvider {
    fn drop(&mut self) {
        self.shared.pending.lock().unwrap().closed = true;
        self.shared.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::request;
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn replies_follow_the_script() {
        let script: Script = serde_json::from_str(
            r#"{ "capacity": 5, "replies": [
                { "contains": "Save \"x\"", "answer": "a", "confidence": 0.9, "delay_ms": 60 },
                { "contains": "gone", "error": "disconnected", "delay_ms": 20 },
                { "contains": "hello?", "silent": true },
                { "name": "another", "answer": true }
            ] }"#,
        )
        .unwrap();
        let (sender, completions) = channel();
        let deliver = move |completion| {
            let _ = sender.send(completion);
        };
        let provider = MockProvider::start(script, Box::new(deliver));
        let inputs = ["Save \"x\" now", "gone", "hello?", "whatever", "5", "6"];
        let batch = inputs
            .iter()
            .enumerate()
            .map(|(i, input)| request(i as u64 + 1, input))
            .collect();
        assert_eq!(provider.submit(batch).unwrap_err().rejected, [6]);
        let mut seen = Vec::new();
        while let Ok(completion) = completions.recv_timeout(Duration::from_millis(500)) {
            seen.push((completion.request, completion.outcome));
        }
        let order: Vec<RequestId> = seen.iter().map(|(id, _)| *id).collect();
        assert_eq!(order, [4, 5, 2, 1]);
        let abstained = |outcome: &Outcome| matches!(outcome, Outcome::Answer(answer) if answer.verdict == Verdict::Abstain);
        assert!(abstained(&seen[0].1));
        let Outcome::Answer(answer) = &seen[3].1 else {
            panic!()
        };
        assert_eq!(answer.verdict, Verdict::Choice("a".into()));
    }
}
