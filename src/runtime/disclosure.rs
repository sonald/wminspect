//! What a model learns from being asked at all.
//!
//! A question only contains what the model may see. But the rules say whether it is put, and
//! they can look at anything: with `all(window.title="*salary*", wanted): pin;` a question
//! about `wanted` tells that the title matched. So this works out which fields each question
//! depends on that way. It goes by the rules and the view options, not by any window, and
//! takes every condition for one that may hold or not. So it can name too much but not too
//! little.

use std::collections::{BTreeMap, BTreeSet};

use super::{ViewOptions, in_words};
use crate::core::facts::{FieldId, Sensitivity};
use crate::dsl::v2::check::{
    Basis, Compiled, CompiledAction, CompiledQuery, CompiledStmt, LetDef, NodeId, Ref, Test,
};

/// What to tell the user before the first question, one line for all that give away the same.
pub fn warnings(
    program: &Compiled,
    view: &ViewOptions,
    allowed: &BTreeSet<Sensitivity>,
) -> Vec<String> {
    let mut same: BTreeMap<Vec<&str>, Vec<String>> = BTreeMap::new();
    for (name, fields) in occasions(program, view, allowed) {
        if !fields.is_empty() {
            same.entry(fields).or_default().push(name);
        }
    }
    let lines = same.iter().map(|(fields, names)| {
        format!(
            "whether the model is asked about {} can depend on {}, which it may not see",
            in_words(names, "and"),
            in_words(fields, "and")
        )
    });
    lines.collect()
}

/// For each question, by the name of what it is to decide, the fields that make the
/// difference between putting it and not putting it and that the model may not see.
pub fn occasions(
    program: &Compiled,
    view: &ViewOptions,
    allowed: &BTreeSet<Sensitivity>,
) -> BTreeMap<String, Vec<&'static str>> {
    let mut survey = Survey {
        program,
        allowed,
        places: Vec::new(),
        lets: Vec::new(),
    };
    survey.rules(view);
    // An event sets a block off, unless it is about a frame that nobody wants to see.
    let mut event = Basis::from([("events", Sensitivity::Basic)]);
    event.extend(listing(&ViewOptions {
        include_frames: view.include_frames,
        ..ViewOptions::default()
    }));
    let outside = Place {
        basis: event,
        ..Place::default()
    };
    for block in &program.blocks {
        let first = program.nodes.len() + survey.lets.len();
        survey.lets.extend(&block.lets);
        survey.body(first, &block.body, &outside);
    }
    survey.finish()
}

/// What `Engine::left_out` looks at to find the windows to list.
fn listing(view: &ViewOptions) -> Basis {
    let looks_at = [
        (FieldId::WindowKind, !view.include_frames),
        (FieldId::MapState, view.mapped_only || view.omit_hidden),
        (FieldId::WmManaged, view.clients_only),
        (
            FieldId::OverrideRedirect,
            view.clients_only || view.no_override_redirect,
        ),
    ];
    let looks_at = looks_at.into_iter().filter(|(_, looks)| *looks);
    looks_at
        .map(|(field, _)| (field.name(), field.sensitivity()))
        .collect()
}

/// Somewhere in the rules where questions can be needed.
#[derive(Default)]
struct Place {
    /// Fields that decide whether they are.
    basis: Basis,
    /// Decisions that are looked at there, and all they build on.
    wants: BTreeSet<usize>,
    /// Decisions and answers it also depends on, and that are settled before.
    after: BTreeSet<usize>,
}

struct Survey<'a> {
    program: &'a Compiled,
    allowed: &'a BTreeSet<Sensitivity>,
    places: Vec<Place>,
    /// Questions of event blocks. They are numbered after the decisions.
    lets: Vec<&'a LetDef>,
}

impl<'a> Survey<'a> {
    /// Which windows are listed comes first. Then filters work together, and of the rules that
    /// pin a window, or highlight it, one is enough. Evidence is gathered whatever else the
    /// rules say.
    fn rules(&mut self, view: &ViewOptions) {
        let place = |wanted: &dyn Fn(&CompiledAction) -> bool| {
            let rules = self.program.rules.iter();
            let rules = rules.filter(|rule| wanted(&rule.action));
            let mut place = Place::default();
            for rule in rules {
                place.basis.extend(&rule.uses.basis);
                place.wants.extend(self.behind(&rule.uses.nodes));
            }
            place
        };
        let mut filters = place(&|action| *action == CompiledAction::Filter);
        filters.basis.extend(listing(view));
        let mut pins = place(&|action| matches!(action, CompiledAction::Pin(_)));
        let mut highlights = place(&|action| matches!(action, CompiledAction::Highlight(_)));
        for place in [&mut pins, &mut highlights] {
            place.basis.extend(&filters.basis);
            place.after.extend(&filters.wants);
        }
        let gathers = |action: &CompiledAction| {
            matches!(
                action,
                CompiledAction::Capture { .. } | CompiledAction::SaveTrace
            )
        };
        let evidence = self.program.rules.iter();
        let evidence = evidence.filter(|rule| gathers(&rule.action));
        let evidence = evidence.map(|rule| Place {
            basis: rule.uses.basis.clone(),
            wants: self.behind(&rule.uses.nodes),
            after: BTreeSet::new(),
        });
        let evidence: Vec<Place> = evidence.collect();
        self.places.extend([filters, pins, highlights]);
        self.places.extend(evidence);
    }

    /// The questions of the block are numbered from `first`.
    fn body(&mut self, first: usize, body: &[CompiledStmt], outer: &Place) {
        for stmt in body {
            let mut place = Place {
                basis: outer.basis.clone(),
                wants: BTreeSet::new(),
                after: outer.after.union(&outer.wants).copied().collect(),
            };
            match stmt {
                CompiledStmt::Let(number) => {
                    let id = first + number;
                    let def = self.lets[id - self.program.nodes.len()];
                    place.wants = self.behind(&self.shown(&def.query));
                    place.wants.insert(id);
                }
                CompiledStmt::When {
                    condition,
                    body,
                    uses,
                    ..
                } => {
                    place.basis.extend(&uses.basis);
                    place.wants = self.behind(&uses.nodes);
                    let sides = condition.tests().into_iter().flat_map(Test::sides);
                    place.after.extend(sides.filter_map(|side| match side {
                        Ref::Let(number) => Some(first + number),
                        _ => None,
                    }));
                    self.body(first, body, &place);
                }
                CompiledStmt::Act(_) => {}
            }
            self.places.push(place);
        }
    }

    fn may_see(&self, groups: &BTreeSet<Sensitivity>) -> bool {
        groups.is_subset(self.allowed)
    }

    /// Decisions a question passes on. What is kept back is not asked for either.
    fn shown(&self, query: &CompiledQuery) -> BTreeSet<NodeId> {
        let shown = query.decisions().filter(|(_, groups)| self.may_see(groups));
        shown.map(|(id, _)| id).collect()
    }

    /// These decisions and all they build on.
    fn behind(&self, nodes: &BTreeSet<NodeId>) -> BTreeSet<usize> {
        let mut found = BTreeSet::new();
        let mut open: Vec<NodeId> = nodes.iter().copied().collect();
        while let Some(id) = open.pop() {
            if found.insert(id) {
                let node = &self.program.nodes[id];
                open.extend(&node.nodes);
                open.extend(node.otherwise.iter().flat_map(|query| self.shown(query)));
            }
        }
        found
    }

    /// Whether a question is needed also depends on what has been answered before, and so on
    /// whether that was needed somewhere else: of `any(a, b)` nothing is asked about `a` once
    /// `b` is known to hold.
    fn finish(self) -> BTreeMap<String, Vec<&'static str>> {
        let nodes = self.program.nodes.iter();
        let nodes = nodes.map(|node| (&node.name, node.otherwise.as_ref()));
        let lets = self.lets.iter().map(|def| (&def.name, Some(&def.query)));
        let questions: Vec<_> = nodes.chain(lets).collect();
        let mut occasions = vec![Basis::new(); questions.len()];
        loop {
            let before = occasions.clone();
            for place in &self.places {
                let mut occasion = place.basis.clone();
                for &id in place.wants.iter().chain(&place.after) {
                    occasion.extend(&occasions[id]);
                }
                for &id in &place.wants {
                    occasions[id].extend(&occasion);
                }
            }
            // Those that ask the same share the answer.
            for (a, (_, query)) in questions.iter().enumerate() {
                for (b, (_, other)) in questions[..a].iter().enumerate() {
                    if let (Some(query), Some(other)) = (query, other)
                        && query.fingerprint == other.fingerprint
                    {
                        let both = [&occasions[a], &occasions[b]].into_iter().flatten();
                        let both: Basis = both.map(|(field, it)| (*field, *it)).collect();
                        (occasions[a], occasions[b]) = (both.clone(), both);
                    }
                }
            }
            if occasions == before {
                break;
            }
        }
        let needed: BTreeSet<usize> = self
            .places
            .iter()
            .flat_map(|it| &it.wants)
            .copied()
            .collect();
        let mut hidden: BTreeMap<String, Basis> = BTreeMap::new();
        for id in needed {
            let (name, query) = questions[id];
            // With nothing to go by, no question is put.
            let is_put =
                query.is_some_and(|it| it.inputs.iter().any(|it| self.may_see(&it.groups)));
            if is_put {
                let fields = occasions[id].iter().map(|(field, it)| (*field, *it));
                let fields = fields.filter(|(_, it)| !self.allowed.contains(it));
                hidden.entry(name.clone()).or_default().extend(fields);
            }
        }
        let hidden = hidden.into_iter();
        hidden
            .map(|(name, fields)| (name, fields.into_keys().collect()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use Sensitivity::*;

    use super::super::session;
    use super::*;
    use crate::dsl::RuleSet;
    use pretty_assertions::assert_eq;

    fn told_of(sheets: &[&str], allowed: &[Sensitivity]) -> Vec<String> {
        let mut rules = RuleSet::default();
        for sheet in sheets {
            rules.add_text(sheet).unwrap();
        }
        let program = session::compile(&rules).unwrap();
        let view = ViewOptions::default();
        warnings(&program, &view, &allowed.iter().copied().collect())
    }

    const WANTED: &str =
        "version 2; decision wanted: Bool = decide(\"Wanted?\", inputs=[wm.class]);";

    fn told(rules: &str, allowed: &[Sensitivity]) -> Vec<String> {
        told_of(&[&format!("{WANTED} {rules}")], allowed)
    }

    #[test]
    fn questions_that_can_depend_on_a_title_are_named() {
        let line = |names: &str| {
            format!(
                "whether the model is asked about {names} can depend on window.title, which it may not see"
            )
        };
        for (rules, names) in [
            ("all(window.title=\"a\", wanted): pin;", "wanted"),
            // Nothing is asked for a window that a filter drops, or for one more reason to pin.
            ("wanted: pin; window.title=\"a\": filter;", "wanted"),
            ("wanted: highlight; window.title=\"a\": filter;", "wanted"),
            ("wanted: filter; window.title=\"a\": filter;", "wanted"),
            ("wanted: pin; window.title=\"a\": pin;", "wanted"),
            // A branch can make a question needless, and so can an earlier decision.
            (
                "decision kept: Bool { when window.title=\"a\" => true; when wanted => false;
                     otherwise decide(\"Kept?\", inputs=[wm.type]); }
                 kept: pin;",
                "kept and wanted",
            ),
            (
                "decision kept: Bool = decide(\"Kept?\", inputs=[wanted, window.title]);
                 on map { when window.title=\"a\" { when kept { pin; } } }",
                "kept and wanted",
            ),
            (
                "on map { when wanted { pin; }
                     when window.title=\"a\" { let why = decide(\"Why?\", inputs=[window.id]);
                         when why { pin; } } }",
                "why",
            ),
            // Once `kept` holds, there is no need to ask, and the title decides who asks for it.
            (
                "decision kept: Bool = decide(\"Kept?\", inputs=[wm.type]);
                 any(wanted, kept): pin; any(window.title=\"a\", kept): save_trace;",
                "kept and wanted",
            ),
            (
                "decision kept: Bool = decide(\"Kept?\", inputs=[wm.type]);
                 on map { let same = decide(\"Kept?\", inputs=[wm.type]);
                     when any(wanted, same) { pin; } }
                 any(window.title=\"a\", kept): save_trace;",
                "kept, same and wanted",
            ),
            // Then a filter lets the window through at once, and a block goes on at once.
            (
                "decision kept: Bool = decide(\"Kept?\", inputs=[wm.type]);
                 decision last: Bool = decide(\"Last?\", inputs=[window.id]);
                 any(wanted, kept): filter; last: pin; all(window.title=\"a\", kept): save_trace;",
                "kept, last and wanted",
            ),
            (
                "decision last: Bool = decide(\"Last?\", inputs=[window.id]);
                 on map { when wanted { when last { pin; } } }
                 all(window.title=\"a\", wanted): save_trace;",
                "last and wanted",
            ),
            // What is kept back is not asked for, so nobody hears of `wanted` here.
            (
                "decision kept: Bool { when window.title=\"a\" => true; when wanted => false; }
                 decision last: Bool = decide(\"Last?\", inputs=[kept, wm.class]);
                 all(window.title=\"a\", last): pin;",
                "last",
            ),
        ] {
            assert_eq!(told(rules, &[Basic]), [line(names)], "{rules}");
            assert_eq!(told(rules, &[Basic, Title]), [""; 0], "{rules}");
        }
        // These are asked about whatever the title is.
        for rules in [
            "wanted: pin; window.title=\"a\": highlight;",
            "wanted: save_trace; window.title=\"a\": filter;",
            "on title_changed { when wanted { when window.title=\"a\" { pin; } } }",
        ] {
            assert_eq!(told(rules, &[Basic]), [""; 0], "{rules}");
        }
    }

    #[test]
    fn which_windows_there_are_is_known_to_nobody_else() {
        let rules = "version 2; decision work: Bool = decide(\"Work?\", inputs=[window.title]);
             all(work, wanted): pin;
             decision wanted: Bool = decide(\"Wanted?\", inputs=[wm.class]);
             on map { let why = decide(\"Why?\", inputs=[window.title]); }";
        let mut sheet = RuleSet::default();
        sheet.add_text(rules).unwrap();
        let program = session::compile(&sheet).unwrap();
        let fields = |view: ViewOptions| {
            let occasions = occasions(&program, &view, &[Title].into());
            let fields = occasions.into_iter();
            let fields = fields.map(|(name, fields)| format!("{name}: {}", fields.join(" ")));
            fields.collect::<Vec<_>>()
        };
        // Nobody is asked about `wanted`, for lack of anything to show.
        assert_eq!(
            fields(ViewOptions::default()),
            ["why: events window.kind", "work: window.kind"]
        );
        let view = ViewOptions {
            mapped_only: true,
            clients_only: true,
            include_frames: true,
            ..ViewOptions::default()
        };
        let work = "work: attrs.map_state attrs.override_redirect wm.managed";
        assert_eq!(fields(view), ["why: events", work]);
    }

    #[test]
    fn rules_of_version_1_count_as_well() {
        let new = format!("{WANTED} wanted: highlight;");
        for (old, lines) in [
            ("name=a: filter;", 1),
            ("geom.width>1: filter;", 0),
            ("name=a: pin;", 0),
            ("name=a: pin; geom.width>1: filter;", 0),
        ] {
            assert_eq!(told_of(&[old, &new], &[Basic]).len(), lines, "{old}");
        }
    }

    #[test]
    fn everything_that_is_kept_back_is_listed() {
        let rules = "decision about_it: Bool requires context.project {
                 when window.mentions_project => true;
                 otherwise decide(\"About it?\", inputs=[wm.class]);
             }
             all(about_it, wanted, wm.pid=1): save_trace;
             all(wanted, wm.host=\"a\"): save_trace;";
        assert_eq!(
            told(rules, &[Basic, Project]),
            [
                "whether the model is asked about about_it and wanted can depend on window.title, wm.host and wm.pid, which it may not see",
            ]
        );
        let all = told(rules, &[Basic]).join("\n");
        assert!(all.contains(
            "context.project, window.mentions_project, window.title, wm.host and wm.pid"
        ));
    }

    #[test]
    fn built_in_sheets_give_nothing_away_that_they_do_not_say() {
        for sheet in crate::dsl::builtin_sheet_presets() {
            let told = |allowed| told_of(&[sheet.rule_text], allowed);
            assert_eq!(told(&[Basic, Title, Project]), [""; 0], "{}", sheet.name);
            // This one is about a project, and says so.
            let warns = sheet.name == "project-windows";
            assert_eq!(!told(&[Basic]).is_empty(), warns, "{}", sheet.name);
        }
    }
}
