//! The questions of a recorded session as cases for a dataset: what the model was shown,
//! word for word, what it said, and what is right where the user has said so. This is what
//! a model can be measured with, or trained on.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value as Json;

use crate::core::facts::{EventId, Fact, Value, WindowKey};
use crate::dsl::v2::ast::Ask;
use crate::providers::systemone::{question, spoken, state};
use crate::runtime::replay::Recording;
use crate::runtime::{Answer, Content, Effect, Input, Outcome, Request, RequestId, Verdict, Via};
use crate::teach::Correction;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Case {
    /// The recording it is from.
    pub session: String,
    /// The first event that needed the answer.
    pub event: Option<EventId>,
    pub decision: String,
    /// The windows it was asked about. Windows that look the same share a question.
    pub windows: BTreeSet<String>,
    pub state: Json,
    pub question: Json,
    pub model: Option<String>,
    pub said: Json,
    pub confidence: Option<f64>,
    pub expected: Option<Json>,
}

#[derive(Debug, Default)]
pub struct Cases {
    pub cases: Vec<Case>,
    /// Questions that nobody answered.
    pub unanswered: usize,
    /// Questions the recording keeps only tokens of.
    pub redacted: usize,
    /// Corrections that no answer to their question would fit.
    pub unfit: Vec<String>,
}

/// Who needed an answer, and where it came from.
struct Use {
    window: WindowKey,
    decision: String,
    event: EventId,
    request: Option<RequestId>,
}

pub fn collect(recording: &Recording, corrections: &[Correction]) -> Result<Cases, String> {
    let mut asked: BTreeMap<RequestId, (Request, Option<Answer>)> = BTreeMap::new();
    let mut uses: Vec<Use> = Vec::new();
    let mut replay = recording.replay()?;
    while let Some((step, effects)) = replay.step() {
        for input in &step.inputs {
            if let Input::Receipt(completion) = input
                && let Outcome::Answer(answer) = &completion.outcome
                && let Some((_, given)) = asked.get_mut(&completion.request)
            {
                *given = Some(answer.clone());
            }
        }
        for effect in effects {
            match effect {
                Effect::Ask(request) => {
                    asked.insert(request.id, (request, None));
                }
                Effect::Label(label) => uses.extend(label.window.map(|window| Use {
                    window,
                    decision: label.name,
                    event: label.event,
                    request: match label.via {
                        Via::Request(id) | Via::Cache(id) => Some(id),
                        _ => None,
                    },
                })),
                _ => {}
            }
        }
    }

    let session = recording.header.session.to_string();
    let mut found = Cases::default();
    let mut right: BTreeMap<RequestId, Json> = BTreeMap::new();
    for correction in corrections {
        if correction.session != session {
            continue;
        }
        // What was in force at the moment the correction is about.
        let last = uses.iter().rev().find(|used| {
            used.window == correction.window
                && used.decision == correction.statement.name
                && correction.event.is_none_or(|event| used.event <= event)
        });
        let Some(id) = last.and_then(|used| used.request) else {
            continue;
        };
        let request = asked.get(&id).map(|(request, _)| request);
        match request.and_then(|request| expected(request, &correction.statement.value)) {
            Some(value) => {
                right.insert(id, value);
            }
            None => found.unfit.push(correction.statement.to_string()),
        }
    }

    for (id, (request, answer)) in asked {
        let Some(answer) = answer else {
            found.unanswered += 1;
            continue;
        };
        if request
            .inputs
            .iter()
            .any(|input| is_redacted(&input.content))
        {
            found.redacted += 1;
            continue;
        }
        let used = || uses.iter().filter(|used| used.request == Some(id));
        found.cases.push(Case {
            session: session.clone(),
            event: used().map(|used| used.event).min(),
            windows: used()
                .map(|used| format!("0x{:x}", used.window.xid))
                .collect(),
            state: state(&request),
            question: question(&request),
            decision: request.name,
            model: answer.model,
            said: spoken(&answer.verdict),
            confidence: answer.confidence,
            expected: right.remove(&id),
        });
    }
    Ok(found)
}

/// What the user calls right, as the service would say it. `unknown` stands for a question
/// that what the model is shown does not answer.
fn expected(request: &Request, right: &str) -> Option<Json> {
    let verdict = match (request.ask, right) {
        (Ask::Choose, _) if request.options.iter().any(|option| option == right) => {
            Verdict::Choice(right.to_string())
        }
        (Ask::Decide, "true") => Verdict::Bool(true),
        (Ask::Decide, "false") => Verdict::Bool(false),
        (Ask::Choose | Ask::Decide, "unknown") => Verdict::Abstain,
        (Ask::Score, _) => {
            let score = right.parse().ok();
            Verdict::Score(score.filter(|score| (0.0..=1.0).contains(score))?)
        }
        _ => return None,
    };
    Some(spoken(&verdict))
}

fn is_redacted(content: &Content) -> bool {
    match content {
        Content::Fact(fact) => matches!(fact, Fact::Known(Value::Redacted(_))),
        Content::Events(lines) => lines
            .iter()
            .any(|line| matches!(line.title, Some(Value::Redacted(_)))),
    }
}
