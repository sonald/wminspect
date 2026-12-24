//! Why a window is listed the way it is: the facts and their sources, the branch or the
//! request behind every decision, and the rules that applied.

use std::fmt::{self, Display};

use serde::Serialize;

use super::engine::{Engine, Window, weigh};
use super::ledger::{Entry, Question};
use super::logic::{Cause, Truth};
use super::scene::{Reads, Scene, Standing};
use super::*;
use crate::core::facts::{FieldId, SECOND, format_duration};
use crate::dsl::v2::ast::OnUnknown;
use crate::dsl::v2::check::{CompiledAction, Cond, Ref};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Explanation {
    pub window: WindowKey,
    pub facts: Vec<FactLine>,
    pub decisions: Vec<DecisionLine>,
    pub rules: Vec<RuleLine>,
    pub shown: bool,
    /// Left out by the command line rather than by a rule.
    pub left_out: bool,
    /// The rule or option that decided that, or `default`.
    pub because: String,
    /// Requests made on behalf of this window.
    pub model_calls: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FactLine {
    pub field: FieldId,
    pub fact: Fact,
    pub source: String,
    /// When it was read.
    pub at: Micros,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DecisionLine {
    pub name: String,
    pub state: State,
    /// The branch that held, or the request that was answered.
    pub how: String,
    /// Branches before that which could not be judged, with the reason, and why there is
    /// nothing after them.
    pub unclear: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RuleLine {
    pub name: String,
    pub action: String,
    /// `None` while undecided.
    pub holds: Option<bool>,
    /// The comparisons that settle it, with the values they saw.
    pub because: Vec<String>,
    /// Undecided because a recording leaves out what it would take.
    pub lost: bool,
}

impl Engine {
    pub(super) fn causes(&self, causes: &[Cause]) -> Vec<String> {
        let mut lines = Vec::new();
        for cause in causes {
            let line = format!("{} {}", self.name_of(&cause.what), cause.why);
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        lines
    }

    fn name_of(&self, what: &Ref) -> String {
        match what {
            Ref::Field(field) => field.name().to_string(),
            Ref::At(_, field) => format!("previous.{field}"),
            Ref::Node(id) => self.program.nodes[*id].name.clone(),
            Ref::Lifetime => "lifetime".to_string(),
            Ref::Let(_) => "answer".to_string(),
            Ref::Measure(..) => "events".to_string(),
        }
    }

    /// Every window that exists, for output that has to account for the hidden ones too.
    pub fn keys(&self) -> Vec<WindowKey> {
        self.windows.keys().copied().collect()
    }

    pub fn facts(&self, key: WindowKey) -> Option<&Facts> {
        self.windows.get(&key).map(|window| &window.facts)
    }

    pub fn explain(&self, key: WindowKey) -> Option<Explanation> {
        let window = self.windows.get(&key)?;
        let left_out = self.left_out(window);
        let scene = self.scene(window, &window.nodes);
        let ruling = self.judge(&scene, left_out.is_none());
        let rule = |number: usize| self.program.rules[number].name.clone();
        let filters: Vec<&str> = self
            .program
            .rules
            .iter()
            .filter(|rule| rule.action == CompiledAction::Filter)
            .map(|rule| rule.name.as_str())
            .collect();
        let (shown, because) = match (left_out, ruling.hidden_by) {
            (Some(option), _) => (false, option.to_string()),
            (None, Some(number)) => (false, format!("rule {}", rule(number))),
            (None, None) if filters.is_empty() => (true, "no filter".to_string()),
            (None, None) => (true, format!("rule {}", filters.join(", "))),
        };
        Some(Explanation {
            window: key,
            facts: window
                .facts
                .iter()
                .filter(|(field, _)| !field.is_internal())
                .map(|(&field, observation)| FactLine {
                    field,
                    fact: observation.fact.clone(),
                    source: observation.source.to_string(),
                    at: observation.at,
                })
                .collect(),
            decisions: self.decision_lines(window),
            rules: self
                .program
                .rules
                .iter()
                .map(|rule| {
                    let truth = weigh(&scene, rule, &mut Reads::default());
                    RuleLine {
                        name: rule.name.clone(),
                        action: describe_action(&rule.action, rule.on_unknown),
                        lost: matches!(&truth, Truth::Unknown(unknown) if unknown.lost().is_some()),
                        because: match &truth {
                            Truth::Unknown(unknown) => self.causes(&unknown.causes),
                            _ => {
                                let mut lines = Vec::new();
                                deciding(&scene, &rule.condition, &mut lines);
                                lines
                            }
                        },
                        holds: match truth {
                            Truth::True => Some(true),
                            Truth::False => Some(false),
                            Truth::Unknown(_) => None,
                        },
                    }
                })
                .collect(),
            shown,
            left_out: left_out.is_some(),
            because,
            model_calls: window.requests,
        })
    }

    fn decision_lines(&self, window: &Window) -> Vec<DecisionLine> {
        let nodes = self.program.nodes.iter().zip(&window.nodes);
        nodes
            .map(|(node, standing)| DecisionLine {
                name: node.name.clone(),
                state: standing.state(),
                how: match &standing.via {
                    Via::Branch(number) => {
                        format!("branch {number}: {}", node.branches[number - 1].text)
                    }
                    Via::Rule => String::new(),
                    Via::Request(_) | Via::Cache(_) => self.describe_request(standing),
                },
                unclear: self.unclear_branches(standing),
            })
            .collect()
    }

    fn unclear_branches(&self, standing: &Standing) -> Vec<String> {
        let open = standing.possible.branches.iter().map(|branch| {
            let causes = self.causes(&branch.when.causes).join(", ");
            let line = format!("branch {} may give {}", branch.number, branch.value);
            (branch.number, format!("{line}: {causes}"))
        });
        let skipped = standing.skipped.iter().map(|(number, causes)| {
            let causes = self.causes(causes).join(", ");
            (*number, format!("branch {number} skipped: {causes}"))
        });
        let mut lines: Vec<_> = open.chain(skipped).collect();
        lines.sort();
        let otherwise = match &standing.possible.end {
            Err(why) if !standing.possible.branches.is_empty() => Some(format!("otherwise {why}")),
            _ => None,
        };
        let lines = lines.into_iter().map(|(_, line)| line);
        lines.chain(otherwise).collect()
    }

    fn describe_request(&self, standing: &Standing) -> String {
        let (Via::Request(request) | Via::Cache(request)) = &standing.via else {
            return String::new();
        };
        let mut text = match standing.via {
            Via::Cache(_) => format!("reused the answer to request {request}"),
            _ => format!("request {request}"),
        };
        if let Some(policy) = self.ledger.model() {
            text += &format!(", {}/{}", policy.provider, policy.model);
        }
        if let Some(Entry::Settled(settled)) = standing.key().and_then(|key| self.ledger.entry(key))
        {
            if let (Some(model), Some(policy)) = (&settled.model, self.ledger.model())
                && *model != policy.model
            {
                text += &format!(" (answered by {model})");
            }
            let scored = |question: &Question| question.query.ask == Ask::Score;
            if let Some((score, _)) = settled.meaning
                && standing.question.as_ref().is_some_and(scored)
            {
                text += &format!(", score {score:.2}");
            } else if let Some(confidence) = settled.confidence {
                text += &format!(", confidence {confidence:.2}");
            }
            if let Some((number, meaning)) = settled.meaning {
                let [number, meaning] = [number, meaning].map(|it| format!("{it:.2}"));
                if number != meaning {
                    text += &format!(" taken for {meaning}");
                }
            }
            if !settled.proven {
                text += ", unproven";
            }
            text += &format!(", took {}", format_duration(settled.took));
        }
        if let Some(retry) = standing.retry {
            let wait = retry.saturating_sub(self.now).div_ceil(SECOND);
            text += &format!(", asking again in {wait}s");
        }
        text
    }
}

/// The comparisons that make a settled condition true or false.
fn deciding(scene: &Scene, cond: &Cond, lines: &mut Vec<String>) {
    let truth = |cond: &Cond| scene.eval(cond, &mut Reads::default());
    match cond {
        Cond::All(items) | Cond::Any(items) => {
            let decisive = match cond {
                Cond::All(_) => Truth::False,
                _ => Truth::True,
            };
            match items.iter().find(|item| truth(item) == decisive) {
                Some(item) => deciding(scene, item, lines),
                None => items.iter().for_each(|item| deciding(scene, item, lines)),
            }
        }
        Cond::Not(item) => deciding(scene, item, lines),
        Cond::Test(test) => {
            let line = match truth(cond) {
                Truth::True => test.text.clone(),
                Truth::False => format!("{} is false: {}", test.text, scene.show(&test.read)),
                // It is settled only together with others.
                Truth::Unknown(_) => format!("{}: {}", test.text, scene.show(&test.read)),
            };
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
    }
}

fn describe_action(action: &CompiledAction, on_unknown: OnUnknown) -> String {
    match action {
        CompiledAction::Filter if on_unknown == OnUnknown::Hide => "filter, hide if unknown",
        CompiledAction::Filter => "filter",
        CompiledAction::Pin(_) => "pin",
        CompiledAction::Highlight(_) => "highlight",
        CompiledAction::Capture { .. } => "capture",
        CompiledAction::SaveTrace => "save_trace",
    }
    .to_string()
}

impl Display for Explanation {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let fact = |field| {
            let line = self.facts.iter().find(|line| line.field == field);
            line.map(|line| (show_fact(&line.fact), line.source.as_str()))
        };
        let title = fact(FieldId::WindowTitle).map_or("-".to_string(), |(title, _)| title);
        writeln!(f, "window {}  title={title}", self.window)?;
        for line in &self.facts {
            let told = match &line.fact {
                Fact::Missing(Reason::NotSet) => true,
                // The status says it once for all of them.
                Fact::Missing(Reason::App(_)) => true,
                // Without a project there is nothing to say about any window.
                Fact::Missing(Reason::MissingContext(_)) => true,
                _ => line.field == FieldId::WindowId,
            };
            if told {
                continue;
            }
            writeln!(
                f,
                "  {:<22} {}  [{}]",
                line.field.name(),
                show_fact(&line.fact),
                line.source
            )?;
        }
        for line in &self.decisions {
            write!(f, "  {:<22} {}", line.name, line.state)?;
            if !line.how.is_empty() {
                write!(f, "  {}", line.how)?;
            }
            writeln!(f)?;
            for branch in &line.unclear {
                writeln!(f, "  {:<22}   {branch}", "")?;
            }
        }
        for line in &self.rules {
            let holds = match line.holds {
                Some(true) => "yes",
                Some(false) => "no",
                None => "undecided",
            };
            writeln!(f, "  rule {}: {}: {holds}", line.name, line.action)?;
            for because in &line.because {
                writeln!(f, "      {because}")?;
            }
        }
        write!(
            f,
            "  {:<22} {}  {}  model_calls={}",
            "action",
            if self.shown { "show" } else { "hide" },
            self.because,
            self.model_calls
        )
    }
}

pub fn show_fact(fact: &Fact) -> String {
    match fact {
        Fact::Known(value) => value.to_string(),
        Fact::Missing(reason) => format!("missing: {reason}"),
    }
}
