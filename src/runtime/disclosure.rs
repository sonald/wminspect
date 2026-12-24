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
    Basis, Compiled, CompiledAction, CompiledBlock, CompiledQuery, CompiledStmt, NodeId,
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
        allowed,
        needed: BTreeMap::new(),
        asked: BTreeMap::new(),
    };
    // Which windows are listed comes first. Then filters work together, and of the rules that
    // pin a window, or highlight it, one is enough. Evidence is gathered whatever else the
    // rules say.
    let mut filters = basis(program, |action| *action == CompiledAction::Filter);
    let mut pins = basis(program, |action| matches!(action, CompiledAction::Pin(_)));
    let mut highlights = basis(program, |action| {
        matches!(action, CompiledAction::Highlight(_))
    });
    filters.extend(listing(view));
    pins.extend(&filters);
    highlights.extend(&filters);
    for rule in &program.rules {
        let occasion = match rule.action {
            CompiledAction::Filter => &filters,
            CompiledAction::Pin(_) => &pins,
            CompiledAction::Highlight(_) => &highlights,
            CompiledAction::Capture { .. } | CompiledAction::SaveTrace => &rule.uses.basis,
        };
        survey.need(rule.uses.nodes.iter().copied(), occasion);
    }
    // An event sets a block off, unless it is about a frame that nobody wants to see.
    let mut event = Basis::from([("events", Sensitivity::Basic)]);
    event.extend(listing(&ViewOptions {
        include_frames: view.include_frames,
        ..ViewOptions::default()
    }));
    for block in &program.blocks {
        survey.body(block, &block.body, &event);
    }
    // Decisions come after the ones they use, so going backwards every occasion is known.
    // What a decision looks at itself is part of it: rules, branches and blocks count that as
    // their own, and a question that would pass it on to someone who may not see it does not.
    for (id, node) in program.nodes.iter().enumerate().rev() {
        let Some(occasion) = survey.needed.remove(&id) else {
            continue;
        };
        survey.need(node.nodes.iter().copied(), &occasion);
        if let Some(query) = &node.otherwise {
            survey.ask(&node.name, query, &occasion);
        }
    }
    let asked = survey.asked.into_iter().map(|(name, occasion)| {
        let hidden = occasion.into_iter().filter(|(_, it)| !allowed.contains(it));
        (name, hidden.map(|(field, _)| field).collect())
    });
    asked.collect()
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

/// What rules with such actions look at.
fn basis(program: &Compiled, wanted: impl Fn(&CompiledAction) -> bool) -> Basis {
    let rules = program.rules.iter().filter(|rule| wanted(&rule.action));
    let bases = rules.flat_map(|rule| &rule.uses.basis);
    bases.map(|(name, group)| (*name, *group)).collect()
}

struct Survey<'a> {
    allowed: &'a BTreeSet<Sensitivity>,
    /// Decisions that something else depends on, and what decides whether it does.
    needed: BTreeMap<NodeId, Basis>,
    asked: BTreeMap<String, Basis>,
}

impl Survey<'_> {
    fn need(&mut self, nodes: impl Iterator<Item = NodeId>, occasion: &Basis) {
        for id in nodes {
            self.needed.entry(id).or_default().extend(occasion);
        }
    }

    fn ask(&mut self, name: &str, query: &CompiledQuery, occasion: &Basis) {
        let may_see = |groups: &BTreeSet<Sensitivity>| groups.is_subset(self.allowed);
        // With nothing to go by, no question is put.
        if !query.inputs.iter().any(|input| may_see(&input.groups)) {
            return;
        }
        let asked = self.asked.entry(name.to_string()).or_default();
        asked.extend(occasion);
        // What is kept back is not asked for either.
        let shown = query.decisions().filter(|(_, groups)| may_see(groups));
        self.need(shown.map(|(id, _)| id), occasion);
    }

    fn body(&mut self, block: &CompiledBlock, body: &[CompiledStmt], outer: &Basis) {
        for stmt in body {
            match stmt {
                CompiledStmt::Let(number) => {
                    let def = &block.lets[*number];
                    self.ask(&def.name, &def.query, outer);
                }
                CompiledStmt::When { body, uses, .. } => {
                    let mut occasion = outer.clone();
                    occasion.extend(&uses.basis);
                    self.need(uses.nodes.iter().copied(), &occasion);
                    self.body(block, body, &occasion);
                }
                CompiledStmt::Act(_) => {}
            }
        }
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
                "whether the model is asked about wanted can depend on window.title, wm.host and wm.pid, which it may not see",
                "whether the model is asked about about_it can depend on window.title and wm.pid, which it may not see",
            ]
        );
        let all = told(rules, &[Basic]).join("\n");
        assert!(all.contains("context.project, window.mentions_project, window.title and wm.pid"));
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
