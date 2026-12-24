//! Version 1 rules next to version 2 ones. Their closures stay as they are; what they say
//! about a window becomes a fact of the window, so the engine and recordings need to know
//! nothing about them.

use std::collections::HashMap;
use std::sync::Arc;

use crate::core::facts::{
    EventKind, Fact, Facts, FieldId, Observation, Reason, Value, WindowEvent, WindowKey,
    merge_facts,
};
use crate::core::types::{Attributes, Geometry, MapState, Window};
use crate::dsl::filter::{self, Filter, FilterRule, Matcher, Op, Predicate};
use crate::dsl::v2::ast::{CmpOp, OnUnknown, Span};
use crate::dsl::v2::check::{
    Check, Compiled, CompiledAction, CompiledRule, Cond, Moment, Ref, Test, Uses,
};
use crate::dsl::v2::text::{Pattern, escape};
use serde::{Deserialize, Serialize};

const NAME: &str = "version 1 rules";

/// Which kinds of version 1 rules there are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyKinds {
    pub filters: bool,
    pub pins: bool,
}

impl LegacyKinds {
    pub fn of(filter: &Filter) -> Self {
        Self {
            filters: filter.filter_rule_count() > 0,
            pins: filter.pinned_rule_count() > 0,
        }
    }

    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

/// Let the program take the version 1 rules into account.
pub fn add_to(program: &mut Compiled, rules: &Filter) {
    let kinds = LegacyKinds::of(rules);
    let rule = |field, action, old| {
        let mut same = rules.rules.iter().filter(|rule| rule.action == old);
        let titles = same.any(|rule| rule.rule.reads_names());
        let fields = VISIBLE.iter();
        let fields = fields.filter(|&&field| titles || field != FieldId::WindowTitle);
        CompiledRule {
            name: NAME.to_string(),
            text: NAME.to_string(),
            condition: Cond::Test(Arc::new(Test {
                read: Ref::Field(field),
                check: Check::IsTrue,
                text: NAME.to_string(),
            })),
            on_unknown: OnUnknown::Show,
            action,
            uses: Uses {
                basis: fields.map(|it| (it.name(), it.sensitivity())).collect(),
                ..Default::default()
            },
            at: Span::default(),
        }
    };
    if kinds.pins {
        let action = CompiledAction::Pin(Moment::Window);
        let rule = rule(FieldId::LegacyPinned, action, filter::Action::Pin);
        program.rules.insert(0, rule);
    }
    if kinds.filters {
        let action = CompiledAction::Filter;
        let rule = rule(FieldId::LegacyShown, action, filter::Action::FilterOut);
        program.rules.insert(0, rule);
    }
}

/// Version 1 rules the way version 2 has them, to look for mistakes. Nobody goes by this when
/// it comes to windows: one without a title has an empty one in version 1.
pub fn as_program(rules: &Filter) -> Compiled {
    let rules = rules.rules.iter().map(|rule| CompiledRule {
        name: written(&rule.rule),
        text: written(&rule.rule),
        condition: condition(&rule.rule),
        // There is nothing unknown to these rules that they could mark.
        on_unknown: OnUnknown::Hide,
        action: match rule.action {
            filter::Action::FilterOut => CompiledAction::Filter,
            filter::Action::Pin => CompiledAction::Pin(Moment::Window),
        },
        uses: Uses::default(),
        at: Span::default(),
    });
    Compiled {
        rules: rules.collect(),
        ..Compiled::default()
    }
}

/// What `FilterRule::gen_closure` makes of a rule, as a condition.
fn condition(rule: &FilterRule) -> Cond {
    let each = |rules: &[Box<FilterRule>]| rules.iter().map(|rule| condition(rule)).collect();
    let (pred, op, matcher) = match rule {
        FilterRule::Adhoc => return Cond::All(Vec::new()),
        FilterRule::ClientsOnly => {
            let not = |name: &str, matcher| {
                let (pred, op) = (Predicate::Attr(name.to_string()), Op::Neq);
                condition(&FilterRule::Single { pred, op, matcher })
            };
            let unmapped = Matcher::MapStateValue(MapState::Unmapped);
            return Cond::All(vec![
                not("override_redirect", Matcher::BoolValue(true)),
                not("map_state", unmapped),
            ]);
        }
        FilterRule::All(rules) => return Cond::All(each(rules)),
        FilterRule::Any(rules) => return Cond::Any(each(rules)),
        FilterRule::Not(rule) => return Cond::Not(Box::new(condition(rule))),
        FilterRule::Single { pred, op, matcher } => (pred, sign(op), matcher),
    };
    let field = match pred {
        Predicate::Id => FieldId::WindowId,
        Predicate::Name => FieldId::WindowTitle,
        // Others are turned away when a sheet is read.
        Predicate::Attr(_) | Predicate::Geom(_) => FieldId::from_name(&subject(pred)).unwrap(),
    };
    let test = |check| {
        let (read, text) = (Ref::Field(field), written(rule));
        Cond::Test(Arc::new(Test { read, check, text }))
    };
    let negated = op == CmpOp::Ne;
    // Something that is so or not, whatever else there is to know about the window.
    let on_its_own = |text: &str| {
        let is_so = test(Check::Has(text.to_string()));
        match negated {
            true => Cond::Not(Box::new(is_so)),
            false => is_so,
        }
    };
    let title = |literal: &str| match Pattern::new(literal) {
        Ok(pattern) => test(Check::Text { negated, pattern }),
        Err(_) => on_its_own(literal),
    };
    let value = match (pred, matcher) {
        (Predicate::Name, Matcher::IntegralValue(number)) => return title(&number.to_string()),
        (Predicate::Name, Matcher::Wildcard(text)) => {
            return title(&match text.contains(['*', '?']) {
                true => text.replace('\\', r"\\"),
                false if text.is_empty() => String::new(),
                // Without wildcards it may be anywhere in the title.
                false => format!("*{}*", escape(text)),
            });
        }
        (Predicate::Id | Predicate::Geom(_), Matcher::Wildcard(text)) => {
            match filter::parse_id(text).filter(|_| *pred == Predicate::Id) {
                Some(id) => Value::Id(id),
                // This is about how the number is written.
                None => return on_its_own(text),
            }
        }
        (Predicate::Id | Predicate::Geom(_), Matcher::IntegralValue(number)) => {
            Value::Int((*number).into())
        }
        (Predicate::Attr(_), Matcher::BoolValue(value)) => Value::Bool(*value),
        (Predicate::Attr(_), Matcher::MapStateValue(state)) => Value::Sym(state.to_string()),
        _ => return Cond::Any(Vec::new()),
    };
    test(Check::Value { op, value })
}

fn sign(op: &Op) -> CmpOp {
    match op {
        Op::Eq => CmpOp::Eq,
        Op::Neq => CmpOp::Ne,
        Op::GT => CmpOp::Gt,
        Op::LT => CmpOp::Lt,
        Op::GE => CmpOp::Ge,
        Op::LE => CmpOp::Le,
    }
}

fn subject(pred: &Predicate) -> String {
    match pred {
        Predicate::Id => "id".to_string(),
        Predicate::Name => "name".to_string(),
        Predicate::Attr(name) => format!("attrs.{name}"),
        Predicate::Geom(name) => format!("geom.{name}"),
    }
}

/// The source of a rule, or something that means the same.
fn written(rule: &FilterRule) -> String {
    let list = |rules: &[Box<FilterRule>]| {
        let rules: Vec<String> = rules.iter().map(|rule| written(rule)).collect();
        rules.join(", ")
    };
    match rule {
        FilterRule::Adhoc => "all()".to_string(),
        FilterRule::ClientsOnly => "clients".to_string(),
        FilterRule::All(rules) => format!("all({})", list(rules)),
        FilterRule::Any(rules) => format!("any({})", list(rules)),
        FilterRule::Not(rule) => format!("not({})", written(rule)),
        FilterRule::Single { pred, op, matcher } => {
            let value = match matcher {
                Matcher::IntegralValue(value) => value.to_string(),
                Matcher::BoolValue(value) => value.to_string(),
                Matcher::MapStateValue(state) => state.to_string(),
                Matcher::Wildcard(text) => {
                    let is_plain = |c: char| c.is_alphanumeric() || "*?-_ ".contains(c);
                    match text.is_empty() || !text.chars().all(is_plain) {
                        true => format!("{text:?}"),
                        false => text.clone(),
                    }
                }
            };
            format!("{}{}{value}", subject(pred), sign(op).sign())
        }
    }
}

/// Fields version 1 rules can look at.
const VISIBLE: [FieldId; 7] = [
    FieldId::WindowTitle,
    FieldId::GeomX,
    FieldId::GeomY,
    FieldId::GeomWidth,
    FieldId::GeomHeight,
    FieldId::MapState,
    FieldId::OverrideRedirect,
];

pub struct LegacyRules {
    filter: Filter,
    kinds: LegacyKinds,
    windows: HashMap<WindowKey, Facts>,
}

impl LegacyRules {
    pub fn new(filter: Filter) -> Self {
        Self {
            kinds: LegacyKinds::of(&filter),
            filter,
            windows: HashMap::new(),
        }
    }

    /// Replace the verdicts in a recorded event.
    pub fn annotate_again(&mut self, event: &mut WindowEvent) {
        event.facts.retain(|field, _| !field.is_internal());
        self.annotate(event);
    }

    /// Add the verdict to an event that may have changed it.
    pub fn annotate(&mut self, event: &mut WindowEvent) {
        let Some(key) = event.window else { return };
        if event.kind == EventKind::Destroy {
            self.windows.remove(&key);
            return;
        }
        let relevant: Facts = event
            .facts
            .iter()
            .filter(|(field, _)| VISIBLE.contains(field))
            .map(|(&field, observation)| (field, observation.clone()))
            .collect();
        let new = !self.windows.contains_key(&key);
        let facts = self.windows.entry(key).or_default();
        if merge_facts(facts, &relevant).is_empty() && !new {
            return;
        }
        let window = as_window(key, facts);
        // Version 1 knows no unknown, so without the title there is no verdict at all.
        let redacted = matches!(
            facts.get(&FieldId::WindowTitle).map(|title| &title.fact),
            Some(Fact::Known(Value::Redacted(_)))
        );
        let verdicts = [
            (
                self.kinds.filters,
                FieldId::LegacyShown,
                self.filter.apply_to(&window),
            ),
            (
                self.kinds.pins,
                FieldId::LegacyPinned,
                self.filter.pins(&window),
            ),
        ];
        let verdicts: Facts = verdicts
            .into_iter()
            .filter(|(wanted, ..)| *wanted)
            .map(|(_, field, holds)| {
                let verdict = if redacted {
                    Observation::missing(Reason::Redacted, NAME, event.at)
                } else {
                    Observation::known(Value::Bool(holds), NAME, event.at)
                };
                (field, verdict)
            })
            .collect();
        merge_facts(facts, &verdicts);
        event.facts.extend(verdicts);
    }
}

/// The window as version 1 knows it.
fn as_window(key: WindowKey, facts: &Facts) -> Window {
    let value = |field| facts.get(&field).and_then(Observation::value);
    let int = |field| match value(field) {
        Some(Value::Int(value)) => *value,
        _ => 0,
    };
    Window {
        id: key.xid,
        name: value(FieldId::WindowTitle)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        attrs: Attributes {
            override_redirect: value(FieldId::OverrideRedirect) == Some(&Value::Bool(true)),
            map_state: match value(FieldId::MapState).and_then(Value::as_str) {
                Some("Viewable") => MapState::Viewable,
                Some("Unviewable") => MapState::Unviewable,
                _ => MapState::Unmapped,
            },
        },
        geom: Geometry {
            x: int(FieldId::GeomX) as i16,
            y: int(FieldId::GeomY) as i16,
            width: int(FieldId::GeomWidth) as u16,
            height: int(FieldId::GeomHeight) as u16,
        },
        valid: true,
    }
}

#[cfg(test)]
mod tests {
    use super::super::checkup::Checkup;
    use super::super::scene::holds;
    use super::*;
    use crate::dsl::RuleSet;
    use pretty_assertions::assert_eq;

    fn rules(text: &str) -> Filter {
        let mut rules = RuleSet::default();
        rules.add_text(text).unwrap();
        rules.legacy
    }

    fn comes(cond: &Cond, window: &Window) -> bool {
        match cond {
            Cond::All(items) => items.iter().all(|item| comes(item, window)),
            Cond::Any(items) => items.iter().any(|item| comes(item, window)),
            Cond::Not(item) => !comes(item, window),
            Cond::Test(test) => {
                let value = match test.read.field().unwrap() {
                    FieldId::WindowId => Value::Id(window.id),
                    FieldId::WindowTitle => Value::str(window.name.as_str()),
                    FieldId::MapState => Value::Sym(window.attrs.map_state.to_string()),
                    FieldId::OverrideRedirect => Value::Bool(window.attrs.override_redirect),
                    FieldId::GeomX => Value::Int(window.geom.x.into()),
                    FieldId::GeomWidth => Value::Int(window.geom.width.into()),
                    field => panic!("{field:?}"),
                };
                holds(&test.check, &value).unwrap()
            }
        }
    }

    #[test]
    fn conditions_come_to_the_same_as_the_rules_they_are_made_from() {
        let titles = ["", "a", "ab", "b\\a", "a*", "5", "15"];
        let states = [MapState::Unmapped, MapState::Viewable, MapState::Unviewable];
        let mut windows = Vec::new();
        for name in titles {
            for map_state in states {
                for (number, override_redirect) in [(5, true), (9, false), (300, true)] {
                    windows.push(Window {
                        id: number,
                        name: name.to_string(),
                        attrs: Attributes {
                            override_redirect,
                            map_state,
                        },
                        geom: Geometry {
                            x: 7 - number as i16,
                            y: 0,
                            width: number as u16,
                            height: 0,
                        },
                        valid: true,
                    });
                }
            }
        }
        let texts = [
            "name=a",
            "name<>a",
            "name=\"\"",
            "name<>\"\"",
            "name=a*",
            "name<>?",
            r"name=*\*",
            r"name=\",
            "name=5",
            "id=5",
            "id=0x12c",
            "id<>0x5",
            "id>=9",
            "id<9",
            "geom.x<=-2",
            "geom.x>-2",
            "geom.width<>300",
            "attrs.map_state=viewable",
            "attrs.map_state<>unmapped",
            "attrs.override_redirect=true",
            "attrs.override_redirect<>1",
            "clients",
            "not(clients)",
            "any(name=ab, all(id=5, not(name=a*)), geom.width=9)",
        ];
        let rule = |text: &str| rules(text).rules.remove(0).rule;
        let mut all: Vec<FilterRule> = texts.map(rule).into();
        for one in &all {
            assert_eq!(rule(&written(one)), *one);
        }
        // Only compiled sheets have these.
        for (pred, op) in [
            (Predicate::Name, Op::Neq),
            (Predicate::Id, Op::GT),
            (Predicate::Geom("width".into()), Op::LE),
        ] {
            let matcher = Matcher::IntegralValue(5);
            all.push(FilterRule::Single { pred, op, matcher });
        }
        for rule in &all {
            let (func, condition) = (rule.gen_closure(), condition(rule));
            let mut seen = [false; 2];
            for window in &windows {
                let expected = func(window);
                assert_eq!(comes(&condition, window), expected, "{rule:?} {window:?}");
                seen[usize::from(expected)] = true;
            }
            assert_eq!(seen, [true; 2], "{rule:?}");
        }
    }

    #[test]
    fn mistakes_in_version_1_rules_are_found() {
        let check = |text: &str| {
            let program = as_program(&rules(text));
            let checkup = Checkup::of(&program);
            assert_eq!(checkup.open, [], "{text}");
            let lines = checkup.report(&program);
            lines.iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        for never in [
            "all(name=*mail*, name<>*a*)",
            "all(name=\"\", name=a)",
            "all(name=mail, name<>ai)",
            "all(clients, attrs.map_state=Unmapped)",
            "all(id>5, id<=0x5)",
            "all(id=0x5*, id<>0x5*)",
        ] {
            assert_eq!(check(never), [format!("`{never}` never holds")]);
        }
        for may in [
            "all(name=mail, name=chat)",
            "all(name=mail*, name<>chat)",
            "all(id>5, id<7)",
            // Nobody has looked at these numbers one by one.
            "all(id=0x5*, id=9)",
            "all(id=0x5*, id<>0x55*)",
        ] {
            assert_eq!(check(may), [""; 0], "{may}");
        }
        let clash = "name=*a*; geom.width<100: pin; name<>\"a, b*\"; clients; \
                     geom.width>200: pin; not(clients); geom.x=1";
        assert_eq!(
            check(clash),
            ["`clients` and `not(clients)` never hold together, so every window is dropped"]
        );
    }
}
