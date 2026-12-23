//! Questions and answers: what has been asked, what came back, and what may be asked.
//!
//! An answer belongs to the exact question: same words, same options, same inputs, same
//! model, same permissions. That is the key it is stored under, for this session only. Who
//! is waiting for it is a separate matter, kept with the request.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use super::profile::Record;
use super::*;
use crate::core::facts::SECOND;
use crate::dsl::v2::check::CompiledQuery;

/// Everything an answer depends on, as text.
pub type Key = Arc<str>;

/// Answers remembered at most.
const MAX_ANSWERS: usize = 4096;

/// How often the same question is put after temporary failures.
const MAX_ATTEMPTS: u32 = 4;

/// Who asked.
#[derive(Debug, Clone, PartialEq)]
pub struct Subscriber {
    pub window: Option<WindowKey>,
    pub asker: Asker,
    /// Which version of the inputs the question was about.
    pub revision: u64,
    pub event: EventId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker {
    /// A decision about a live window.
    Live(usize),
    /// A decision or a question of an event block, by run.
    Run(u64),
}

#[derive(Debug)]
pub struct Asked {
    pub key: Key,
    pub name: String,
    pub query: Arc<CompiledQuery>,
    pub submitted: Micros,
    pub subscribers: Vec<Subscriber>,
    /// Given up on, though an answer may still come.
    pub expired: bool,
    pub cancelled: bool,
}

#[derive(Debug, Clone)]
pub enum Entry {
    InFlight {
        request: RequestId,
        attempts: u32,
    },
    Settled(Settled),
    Failed {
        request: RequestId,
        error: ProviderError,
        attempts: u32,
        /// `None` when asking again is pointless.
        retry_at: Option<Micros>,
    },
}

#[derive(Debug, Clone)]
pub struct Settled {
    pub request: RequestId,
    pub state: State,
    pub confidence: Option<f64>,
    pub model: Option<String>,
    /// The number of the model that decided about it and what its record makes of that, if
    /// it is something else.
    pub meaning: Option<(f64, f64)>,
    /// Whether the record of the model lets this answer hide windows.
    pub proven: bool,
    pub took: Micros,
}

/// What an answer comes to, the answer, and what the number that decided about it means.
type Judged = (State, Answer, Option<(f64, f64)>);

pub struct Ledger {
    model: Option<ModelPolicy>,
    budget: u32,
    /// Requests that count against the budget: the ones a provider accepted.
    spent: u32,
    timeout: Micros,
    closed: bool,
    entries: HashMap<Key, Entry>,
    settled: VecDeque<Key>,
    requests: BTreeMap<RequestId, Asked>,
    last_request: RequestId,
    /// How long each answer took. The budget limits how many there can be.
    waits: Vec<Micros>,
    pub stats: Stats,
}

impl Ledger {
    pub fn new(config: &Config) -> Self {
        Self {
            model: config.model.clone(),
            budget: config.budget,
            spent: 0,
            timeout: config.request_timeout,
            closed: false,
            entries: HashMap::new(),
            settled: VecDeque::new(),
            requests: BTreeMap::new(),
            last_request: 0,
            waits: Vec::new(),
            stats: Stats::default(),
        }
    }

    pub fn model(&self) -> Option<&ModelPolicy> {
        self.model.as_ref()
    }

    pub fn entry(&self, key: &Key) -> Option<&Entry> {
        self.entries.get(key)
    }

    /// Whether an answer may hide windows. True as long as there is none.
    pub fn is_proven(&self, key: &Key) -> bool {
        match self.entries.get(key) {
            Some(Entry::Settled(settled)) => settled.proven,
            _ => true,
        }
    }

    /// Requests that may still be answered in time.
    pub fn open(&self) -> impl Iterator<Item = (RequestId, &Asked)> {
        self.requests
            .iter()
            .filter(|(_, asked)| !asked.expired && !self.closed)
            .map(|(&id, asked)| (id, asked))
    }

    pub fn is_spent(&self) -> bool {
        self.spent >= self.budget
    }

    /// The time within which this share of the answers came.
    pub fn answered_within(&self, share: f64) -> Option<Micros> {
        let mut waits = self.waits.clone();
        waits.sort_unstable();
        let rank = (waits.len() as f64 * share).ceil() as usize;
        waits.get(rank.saturating_sub(1)).copied()
    }

    /// No more questions, and no more waiting for answers.
    pub fn close(&mut self) {
        self.closed = true;
    }

    /// Where a question stands, and when that changes without an answer. `Idle` means
    /// that it can be asked.
    pub fn state(&self, key: &Key, now: Micros) -> (State, Option<Micros>) {
        let unasked = || {
            if self.closed {
                State::Failed(ProviderError::DeadlineExceeded)
            } else if self.is_spent() {
                State::Unknown(Reason::BudgetExhausted)
            } else {
                State::Idle
            }
        };
        match self.entries.get(key) {
            Some(Entry::Settled(settled)) => (settled.state.clone(), None),
            Some(Entry::InFlight { .. }) if self.closed => (unasked(), None),
            Some(Entry::InFlight { request, .. }) => (State::Pending(*request), None),
            Some(Entry::Failed {
                error, retry_at, ..
            }) => match retry_at {
                Some(at) if *at <= now && !self.closed => (unasked(), None),
                retry_at => (
                    State::Failed(error.clone()),
                    retry_at.filter(|_| !self.closed),
                ),
            },
            None => (unasked(), None),
        }
    }

    /// How the state of a question came about, for someone who waited for `awaited`.
    pub fn via(&self, key: &Key, awaited: Option<RequestId>) -> Via {
        match self.entries.get(key) {
            Some(Entry::Settled(Settled { request, .. }) | Entry::Failed { request, .. })
                if awaited != Some(*request) =>
            {
                Via::Cache(*request)
            }
            Some(
                Entry::Settled(Settled { request, .. })
                | Entry::Failed { request, .. }
                | Entry::InFlight { request, .. },
            ) => Via::Request(*request),
            None => Via::Rule,
        }
    }

    /// Wait for a request, with a claim to its answer.
    pub fn join(&mut self, request: RequestId, subscriber: Subscriber) {
        if let Some(asked) = self.requests.get_mut(&request) {
            asked.subscribers.push(subscriber);
        }
    }

    /// Ask, unless the same question is already under way.
    pub fn ask(&mut self, now: Micros, name: &str, question: &Question) -> Option<Request> {
        let attempts = match self.entries.get(&question.key) {
            Some(Entry::InFlight { .. }) => return None,
            Some(Entry::Failed { attempts, .. }) => *attempts,
            _ => 0,
        };
        self.last_request += 1;
        let id = self.last_request;
        self.stats.requests += 1;
        self.spent += 1;
        self.requests.insert(
            id,
            Asked {
                key: question.key.clone(),
                name: name.to_string(),
                query: question.query.clone(),
                submitted: now,
                subscribers: Vec::new(),
                expired: false,
                cancelled: false,
            },
        );
        self.stats.most_open = self.stats.most_open.max(self.requests.len() as u64);
        let attempts = attempts + 1;
        self.entries.insert(
            question.key.clone(),
            Entry::InFlight {
                request: id,
                attempts,
            },
        );
        Some(Request {
            id,
            name: name.to_string(),
            ask: question.query.ask,
            prompt: question.query.prompt.clone(),
            options: question.query.options.clone(),
            inputs: question.inputs.clone(),
        })
    }

    /// Take a reply. Returns the request it belongs to, or `None` for one nobody made.
    pub fn receive(&mut self, now: Micros, completion: Completion) -> Option<Asked> {
        let id = completion.request;
        let asked = self.requests.remove(&id)?;
        let outcome = match completion.outcome {
            Outcome::Answer(answer) => self.judge(&asked, answer),
            Outcome::Failed(error) => Err(error),
            Outcome::Cancelled => {
                self.stats.cancelled += 1;
                self.spent -= 1;
                // Asking again starts from nothing.
                if self.is_in_flight(&asked.key, id) {
                    self.entries.remove(&asked.key);
                }
                return Some(asked);
            }
            Outcome::NotRecorded => {
                let answer = Answer {
                    verdict: Verdict::Abstain,
                    confidence: None,
                    model: None,
                };
                Ok((State::Unknown(Reason::NotRecorded), answer, None))
            }
        };
        match outcome {
            Ok((state, answer, meaning)) => {
                let took = now.saturating_sub(asked.submitted);
                self.waits.push(took);
                let proven = self.is_backed(&asked.query, &answer);
                let entry = Entry::Settled(Settled {
                    request: id,
                    state,
                    confidence: answer.confidence,
                    model: answer.model,
                    meaning,
                    proven,
                    took,
                });
                self.entries.insert(asked.key.clone(), entry);
                self.settled.push_back(asked.key.clone());
                if self.settled.len() > MAX_ANSWERS {
                    let oldest = self.settled.pop_front().unwrap();
                    if matches!(self.entries.get(&oldest), Some(Entry::Settled(_))) {
                        self.entries.remove(&oldest);
                    }
                }
            }
            Err(error) => {
                if error == ProviderError::Overloaded {
                    self.stats.overloaded += 1;
                    self.spent -= 1;
                }
                // A late failure says nothing about the request that replaced this one.
                if self.is_in_flight(&asked.key, id) {
                    self.fail(now, &asked.key, id, error);
                }
            }
        }
        Some(asked)
    }

    fn is_in_flight(&self, key: &Key, id: RequestId) -> bool {
        matches!(self.entries.get(key), Some(Entry::InFlight { request, .. }) if *request == id)
    }

    fn fail(&mut self, now: Micros, key: &Key, request: RequestId, error: ProviderError) {
        let attempts = match self.entries.get(key) {
            Some(Entry::InFlight { attempts, .. }) => *attempts,
            _ => 1,
        };
        self.stats.failures += 1;
        let again = error.is_temporary() && attempts < MAX_ATTEMPTS;
        let retry_at = again.then(|| now + (SECOND << attempts));
        self.entries.insert(
            key.clone(),
            Entry::Failed {
                request,
                error,
                attempts,
                retry_at,
            },
        );
    }

    /// The profile, if answers are not taken as they are, and in it the record of whoever
    /// gave this one.
    fn known(&self, query: &CompiledQuery, answer: &Answer) -> Option<Option<&Record>> {
        let policy = self.model.as_ref()?;
        let model = answer.model.as_ref().unwrap_or(&policy.model);
        Some(policy.profile.as_ref()?.of(model, query))
    }

    /// Whether what is known about the model backs an answer of this confidence.
    fn is_backed(&self, query: &CompiledQuery, answer: &Answer) -> bool {
        let Some(record) = self.known(query, answer) else {
            return true;
        };
        let limit = record.and_then(|record| record.hides_from);
        matches!((answer.confidence, limit), (Some(sure), Some(limit)) if sure >= limit)
    }

    /// Only an answer to the question that was asked counts.
    fn judge(&self, asked: &Asked, answer: Answer) -> Result<Judged, ProviderError> {
        let protocol = |message: String| Err(ProviderError::Protocol(message));
        let in_range = |value: f64| (0.0..=1.0).contains(&value);
        if let Some(confidence) = answer.confidence.filter(|value| !in_range(*value)) {
            return protocol(format!("confidence {confidence} is not between 0 and 1"));
        }
        let value = match (&answer.verdict, asked.query.ask) {
            (Verdict::Abstain, _) => {
                return Ok((State::Unknown(Reason::Abstained), answer, None));
            }
            (Verdict::Choice(name), Ask::Choose) => {
                if !asked.query.options.contains(name) {
                    return protocol(format!("undeclared option {name:?}"));
                }
                Value::sym(name.as_str())
            }
            (Verdict::Bool(value), Ask::Decide) => Value::Bool(*value),
            (Verdict::Score(score), Ask::Score) => {
                if !in_range(*score) {
                    return protocol(format!("score {score} is not between 0 and 1"));
                }
                Value::Num(*score)
            }
            (_, ask) => return protocol(format!("not an answer to {}()", ask.name())),
        };
        // Rules compare with numbers that have to mean the same whoever answers.
        let known = self.known(&asked.query, &answer);
        let record = known.flatten();
        if let Value::Num(score) = value {
            // The confidence of a score tells how narrow it is, which is another scale than
            // how sure a choice is. A vague score lies near the middle by itself.
            let meaning = record.and_then(|record| Some((score, record.meaning(score)?)));
            let state = match (meaning, known) {
                (Some((_, score)), _) => State::Ready(Value::Num(score)),
                (None, Some(_)) => State::Unknown(Reason::Unproven(format!("{score:.2}"))),
                (None, None) => State::Ready(value),
            };
            return Ok((state, answer, meaning));
        }
        let required = self
            .model
            .as_ref()
            .map_or(0.0, |model| model.min_confidence);
        let share = answer
            .confidence
            .map(|sure| record.map_or(sure, |record| record.share(sure)));
        let meaning = answer.confidence.zip(share).filter(|(sure, it)| sure != it);
        let state = match share {
            Some(confidence) if confidence < required => {
                State::Unknown(Reason::LowConfidence((confidence * 100.0) as u8))
            }
            _ => State::Ready(value),
        };
        Ok((state, answer, meaning))
    }

    /// Give up on requests that took too long. Returns their questions.
    pub fn expire(&mut self, now: Micros) -> Vec<Key> {
        let timeout = self.timeout;
        let late: Vec<(RequestId, Key)> = self
            .open()
            .filter(|(_, asked)| asked.submitted + timeout <= now)
            .map(|(id, asked)| (id, asked.key.clone()))
            .collect();
        for (id, key) in &late {
            self.requests.get_mut(id).unwrap().expired = true;
            if self.is_in_flight(key, *id) {
                self.fail(now, key, *id, ProviderError::Timeout);
            }
        }
        late.into_iter().map(|(_, key)| key).collect()
    }

    /// When the next request runs out of time.
    pub fn next_timeout(&self) -> Option<Micros> {
        self.open()
            .map(|(_, asked)| asked.submitted + self.timeout)
            .min()
    }

    /// Requests that nobody waits for any more, reported once.
    pub fn abandon(&mut self, needed: impl Fn(&Asked) -> bool) -> Vec<RequestId> {
        let mut abandoned = Vec::new();
        for (&id, asked) in &mut self.requests {
            if !asked.expired && !asked.cancelled && !needed(asked) {
                asked.cancelled = true;
                abandoned.push(id);
            }
        }
        abandoned
    }
}

/// A question with the inputs of one situation filled in.
#[derive(Debug, Clone)]
pub struct Question {
    pub key: Key,
    pub query: Arc<CompiledQuery>,
    pub inputs: Vec<Projected>,
}

impl Question {
    pub fn new(query: &Arc<CompiledQuery>, inputs: Vec<Projected>, model: &ModelPolicy) -> Self {
        let inputs_text = serde_json::to_string(&inputs).unwrap_or_default();
        let key = format!(
            "{} {}/{} {:?} {inputs_text}",
            query.fingerprint, model.provider, model.model, model.allowed
        );
        Self {
            key: key.into(),
            query: query.clone(),
            inputs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::facts::MILLISECOND;
    use crate::dsl::v2::check::CompiledQuery;

    fn ledger(budget: u32) -> Ledger {
        Ledger::new(&Config {
            model: Some(policy()),
            budget,
            request_timeout: 10 * SECOND,
            ..Default::default()
        })
    }

    fn policy() -> ModelPolicy {
        ModelPolicy {
            provider: "mock".into(),
            model: "m".into(),
            allowed: [Sensitivity::Basic].into(),
            min_confidence: 0.5,
            profile: None,
        }
    }

    fn question(ask: Ask, input: &str) -> Question {
        let query = Arc::new(CompiledQuery {
            ask,
            prompt: "?".into(),
            inputs: Vec::new(),
            options: vec!["a".into(), "b".into()],
            fingerprint: ask.name().into(),
        });
        let inputs = vec![Projected {
            name: "window.title".into(),
            content: Content::Fact(Fact::Known(Value::str(input))),
        }];
        Question::new(&query, inputs, &policy())
    }

    fn ask(ledger: &mut Ledger, now: Micros, question: &Question) -> Option<RequestId> {
        ledger.ask(now, "q", question).map(|request| request.id)
    }

    fn reply(request: RequestId, verdict: Verdict, confidence: Option<f64>) -> Completion {
        Completion {
            request,
            outcome: Outcome::Answer(Answer {
                verdict,
                confidence,
                model: None,
            }),
        }
    }

    #[test]
    fn the_same_question_is_asked_once() {
        let mut ledger = ledger(10);
        let (one, other) = (question(Ask::Choose, "x"), question(Ask::Choose, "y"));
        assert_eq!(ask(&mut ledger, 0, &one), Some(1));
        assert_eq!(ask(&mut ledger, 0, &one), None);
        assert_eq!(ask(&mut ledger, 0, &other), Some(2));
        let asked = ledger.receive(5, reply(1, Verdict::Choice("a".into()), None));
        assert_eq!(asked.unwrap().key, one.key);
        assert_eq!(ledger.state(&one.key, 5).0, State::Ready(Value::sym("a")));
        assert_eq!(ledger.state(&other.key, 5).0, State::Pending(2));
        assert!(
            ledger
                .receive(5, reply(1, Verdict::Abstain, None))
                .is_none()
        );
    }

    #[test]
    fn answers_outside_the_declared_range_are_protocol_errors() {
        for (ask_for, verdict, confidence) in [
            (Ask::Choose, Verdict::Choice("c".into()), None),
            (Ask::Choose, Verdict::Bool(true), None),
            (Ask::Decide, Verdict::Choice("a".into()), None),
            (Ask::Score, Verdict::Score(1.2), None),
            (Ask::Score, Verdict::Score(f64::NAN), None),
            (Ask::Score, Verdict::Score(-0.1), None),
            (Ask::Decide, Verdict::Bool(true), Some(f64::INFINITY)),
        ] {
            let mut ledger = ledger(10);
            let question = question(ask_for, "x");
            let id = ask(&mut ledger, 0, &question).unwrap();
            ledger.receive(1, reply(id, verdict.clone(), confidence));
            let (state, retry) = ledger.state(&question.key, 1);
            assert!(
                matches!(state, State::Failed(ProviderError::Protocol(_))),
                "{verdict:?}: {state:?}"
            );
            assert_eq!(retry, None);
        }
    }

    #[test]
    fn doubt_is_not_an_answer() {
        let mut ledger = ledger(10);
        for (input, verdict, confidence, reason) in [
            ("x", Verdict::Abstain, None, Reason::Abstained),
            (
                "y",
                Verdict::Bool(true),
                Some(0.42),
                Reason::LowConfidence(42),
            ),
        ] {
            let question = question(Ask::Decide, input);
            let id = ask(&mut ledger, 0, &question).unwrap();
            ledger.receive(1, reply(id, verdict, confidence));
            assert_eq!(ledger.state(&question.key, 1).0, State::Unknown(reason));
        }
        // A vague score is still a score: it says "somewhere in the middle".
        let question = question(Ask::Score, "x");
        let id = ask(&mut ledger, 0, &question).unwrap();
        ledger.receive(1, reply(id, Verdict::Score(0.55), Some(0.0)));
        let state = ledger.state(&question.key, 1).0;
        assert_eq!(state, State::Ready(Value::Num(0.55)));
    }

    #[test]
    fn temporary_failures_back_off_and_end() {
        let mut ledger = ledger(100);
        let question = question(Ask::Decide, "x");
        let mut now = 0;
        let mut waits = Vec::new();
        while let Some(id) = ask(&mut ledger, now, &question) {
            let outcome = Outcome::Failed(ProviderError::Disconnected("reset".into()));
            ledger.receive(
                now,
                Completion {
                    request: id,
                    outcome,
                },
            );
            let (state, retry) = ledger.state(&question.key, now);
            assert!(matches!(state, State::Failed(_)));
            let Some(retry) = retry else { break };
            waits.push((retry - now) / SECOND);
            now = retry;
            assert_eq!(ledger.state(&question.key, now).0, State::Idle);
        }
        assert_eq!(waits, [2, 4, 8]);
    }

    #[test]
    fn a_late_answer_still_counts_for_its_question() {
        let mut ledger = ledger(10);
        let question = question(Ask::Decide, "x");
        let id = ask(&mut ledger, 0, &question).unwrap();
        assert_eq!(ledger.next_timeout(), Some(10 * SECOND));
        assert_eq!(
            ledger.expire(10 * SECOND),
            std::slice::from_ref(&question.key)
        );
        let state = ledger.state(&question.key, 10 * SECOND).0;
        assert_eq!(state, State::Failed(ProviderError::Timeout));
        assert_eq!(ledger.next_timeout(), None);
        ledger.receive(11 * SECOND, reply(id, Verdict::Bool(true), None));
        let state = ledger.state(&question.key, 11 * SECOND).0;
        assert_eq!(state, State::Ready(Value::Bool(true)));
    }

    #[test]
    fn the_budget_counts_what_was_accepted() {
        let mut ledger = ledger(1);
        let (one, other) = (question(Ask::Decide, "x"), question(Ask::Decide, "y"));
        let id = ask(&mut ledger, 0, &one).unwrap();
        let exhausted = State::Unknown(Reason::BudgetExhausted);
        assert_eq!(ledger.state(&other.key, 0).0, exhausted);
        let outcome = Outcome::Failed(ProviderError::Overloaded);
        ledger.receive(
            0,
            Completion {
                request: id,
                outcome,
            },
        );
        assert_eq!(ledger.stats.overloaded, 1);
        assert_eq!(ledger.state(&other.key, 0).0, State::Idle);
        ask(&mut ledger, 0, &other).unwrap();
        // The first question may be put again later, but not any more.
        assert_eq!(ledger.state(&one.key, 60 * SECOND).0, exhausted);
    }

    #[test]
    fn waiting_is_measured() {
        let mut ledger = ledger(100);
        assert_eq!(ledger.answered_within(0.5), None);
        let questions: Vec<_> = (1..=20)
            .map(|i| question(Ask::Decide, &i.to_string()))
            .collect();
        let ids: Vec<_> = questions
            .iter()
            .map(|question| ask(&mut ledger, 0, question).unwrap())
            .collect();
        for (i, request) in ids.into_iter().enumerate() {
            let outcome = Outcome::Answer(Answer {
                verdict: Verdict::Bool(true),
                confidence: None,
                model: None,
            });
            let at = (i as u64 + 1) * MILLISECOND;
            ledger.receive(at, Completion { request, outcome });
        }
        assert_eq!(ledger.answered_within(0.5), Some(10 * MILLISECOND));
        assert_eq!(ledger.answered_within(0.95), Some(19 * MILLISECOND));
        assert_eq!(ledger.stats.most_open, 20);
    }

    #[test]
    fn closing_ends_all_waiting() {
        let mut ledger = ledger(10);
        let (one, other) = (question(Ask::Decide, "x"), question(Ask::Decide, "y"));
        ask(&mut ledger, 0, &one);
        ledger.close();
        let ended = State::Failed(ProviderError::DeadlineExceeded);
        assert_eq!(ledger.state(&one.key, 1), (ended.clone(), None));
        assert_eq!(ledger.state(&other.key, 1), (ended, None));
    }
}
