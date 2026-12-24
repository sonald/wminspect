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
use crate::dsl::filter::{self, Filter};
use crate::dsl::v2::ast::OnUnknown;
use crate::dsl::v2::check::{
    Check, Compiled, CompiledAction, CompiledRule, Cond, Moment, Ref, Test, Uses,
};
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
