//! Mistakes that show in the rules alone, whatever there is on the screen: conditions that never
//! hold, branches that never decide, filters that never hold together, and questions
//! whose answers make no difference.
//!
//! All of these say that something is so in no world; see `worlds.rs`. What the engine takes
//! for certain is so in every world that agrees with what it knows, so it never comes to
//! anything that is reported here. The other way round there may be mistakes that this does not
//! see.

use std::collections::BTreeSet;

use super::in_words;
use super::worlds::{
    self, FAILS, HOLDS, NEITHER, TooMuch, Wish, makes_a_difference, with_all_behind,
};
use crate::dsl::v2::Diagnostic;
use crate::dsl::v2::ast::{OnUnknown, Span};
use crate::dsl::v2::check::{Compiled, CompiledAction, CompiledStmt, Cond, LetDef, NodeId, Uses};

/// Something that is wrong with the rules.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// This rule never holds.
    Rule(usize),
    /// This branch of a decision, counted from 1, never decides. It never holds, or one of
    /// these others does whenever it could.
    Branch {
        node: NodeId,
        number: usize,
        others: Vec<usize>,
    },
    /// This condition of an event block never holds, or not inside these others.
    When {
        block: usize,
        path: Vec<usize>,
        others: Vec<String>,
    },
    /// These filters never hold together.
    Filters(Vec<usize>),
    /// Whatever the question of this decision is answered, all rules come to the same.
    Question(NodeId),
}

/// What there is to say about some rules.
#[derive(Debug, Default)]
pub struct Checkup {
    pub problems: Vec<Problem>,
    /// These may be problems too, but it takes too long to find out.
    pub open: Vec<Problem>,
}

impl Checkup {
    pub fn of(program: &Compiled) -> Self {
        let mut survey = Survey {
            program,
            checkup: Self::default(),
            behind: BTreeSet::new(),
            whens: Vec::new(),
        };
        survey.branches();
        survey.rules();
        for (number, block) in program.blocks.iter().enumerate() {
            survey.body(number, &block.body, &mut Vec::new(), &mut Vec::new());
        }
        survey.questions();
        survey.checkup
    }

    /// The same in words, in the order of the text.
    pub fn report(&self, program: &Compiled) -> Vec<Diagnostic> {
        let problems = self.problems.iter();
        let problems = problems.map(|it| (it.at(program), it.describe(program)));
        let open = self.open.iter().map(|it| {
            let text = format!(
                "it takes too long to find out whether {}",
                it.doubt(program)
            );
            (it.at(program), text)
        });
        let lines = problems.chain(open);
        let mut lines: Vec<_> = lines.map(|(at, text)| Diagnostic::new(at, text)).collect();
        lines.sort_by_key(|line| (line.at.line, line.at.column));
        lines
    }
}

impl Problem {
    fn at(&self, program: &Compiled) -> Span {
        match self {
            Problem::Rule(number) => program.rules[*number].at,
            Problem::Branch { node, number, .. } => program.nodes[*node].branches[number - 1].at,
            Problem::When { block, path, .. } => when(program, *block, path).1,
            // With the last one it became too much.
            Problem::Filters(rules) => program.rules[*rules.last().unwrap()].at,
            Problem::Question(node) => program.nodes[*node].at,
        }
    }

    fn describe(&self, program: &Compiled) -> String {
        match self {
            Problem::Rule(number) => {
                format!("{} never holds", quoted(&program.rules[*number].name))
            }
            Problem::Branch {
                node,
                number,
                others,
            } => {
                let node = &program.nodes[*node];
                let text = quoted(&node.branches[number - 1].text);
                if others.is_empty() {
                    return format!(
                        "{text} never holds, so this branch of `{}` never decides",
                        node.name
                    );
                }
                let others: Vec<String> = others.iter().map(usize::to_string).collect();
                format!(
                    "this branch of `{}` never decides: whenever {text} holds, branch {} does",
                    node.name,
                    in_words(&others, "or")
                )
            }
            Problem::When {
                block,
                path,
                others,
            } => {
                let text = quoted(when(program, *block, path).0);
                let others: Vec<String> = others.iter().map(|text| quoted(text)).collect();
                match others.is_empty() {
                    true => format!("{text} never holds"),
                    false => format!("{text} never holds inside {}", in_words(&others, "and")),
                }
            }
            Problem::Filters(rules) => {
                let names = rules.iter().map(|it| quoted(&program.rules[*it].name));
                let names = in_words(&names.collect::<Vec<_>>(), "and");
                // One of them fails, or it neither holds nor fails.
                let marks = |it: &usize| program.rules[*it].on_unknown == OnUnknown::Show;
                let or_marked = match rules.iter().any(marks) {
                    true => " or marked as undecided",
                    false => "",
                };
                format!("{names} never hold together, so every window is dropped{or_marked}")
            }
            Problem::Question(node) => {
                let name = &program.nodes[*node].name;
                match is_used(program, *node) {
                    true => format!("whatever the answer for `{name}` is, it makes no difference"),
                    false => format!("nothing uses `{name}`, so its question is never put"),
                }
            }
        }
    }

    /// What there is to find out, to go after "whether".
    fn doubt(&self, program: &Compiled) -> String {
        match self {
            Problem::Rule(number) => {
                format!("{} ever holds", quoted(&program.rules[*number].name))
            }
            Problem::Branch { node, .. } => {
                format!(
                    "this branch of `{}` ever decides",
                    program.nodes[*node].name
                )
            }
            Problem::When { block, path, .. } => {
                format!("{} ever holds here", quoted(when(program, *block, path).0))
            }
            Problem::Filters(_) => "all filters can hold together".to_string(),
            Problem::Question(node) => {
                let name = &program.nodes[*node].name;
                format!("the answer for `{name}` can make a difference")
            }
        }
    }
}

/// A name or a condition, but no more of it than it takes to know it again.
fn quoted(text: &str) -> String {
    match text.char_indices().nth(80) {
        Some((end, _)) => format!("`{}…`", &text[..end]),
        None => format!("`{text}`"),
    }
}

/// The text and the place of a condition of an event block.
fn when<'a>(program: &'a Compiled, block: usize, path: &[usize]) -> (&'a str, Span) {
    let mut found = ("", Span::default());
    let mut inside = &program.blocks[block].body;
    for number in path {
        if let CompiledStmt::When { text, body, at, .. } = &inside[*number] {
            found = (text, *at);
            inside = body;
        }
    }
    found
}

/// Decisions that a statement of an event block names, whatever it says on the way.
fn named(stmt: &CompiledStmt) -> BTreeSet<NodeId> {
    let CompiledStmt::When { body, uses, .. } = stmt else {
        return BTreeSet::new();
    };
    let inside = body.iter().flat_map(named);
    inside.chain(uses.nodes.iter().copied()).collect()
}

/// Whether a rule or an event block has to do with this decision.
fn is_used(program: &Compiled, node: NodeId) -> bool {
    let rules = program.rules.iter().flat_map(|rule| &rule.uses.nodes);
    let blocks = program.blocks.iter().flat_map(|block| &block.nodes);
    let named = rules.chain(blocks).copied().collect();
    with_all_behind(program, named).contains(&node)
}

/// What must hold for a part of an event block to be carried out, if that is possible.
struct When<'a> {
    condition: Cond,
    /// What the innermost condition uses. The ones around it have their own turn.
    uses: &'a Uses,
    lets: &'a [LetDef],
}

struct Survey<'a> {
    program: &'a Compiled,
    checkup: Checkup,
    /// Decisions that the problems found so far have to do with.
    behind: BTreeSet<NodeId>,
    whens: Vec<When<'a>>,
}

impl<'a> Survey<'a> {
    /// Which of these wishes cannot be granted together. `None` if they can be, or if it takes
    /// too long to find out whether there is this problem.
    fn against(
        &mut self,
        lets: &'a [LetDef],
        wishes: Vec<Wish<'a>>,
        problem: Problem,
    ) -> Option<BTreeSet<usize>> {
        let result = worlds::against(self.program, lets, wishes);
        result.unwrap_or_else(|TooMuch| {
            self.checkup.open.push(problem);
            None
        })
    }

    fn branches(&mut self) {
        for (id, node) in self.program.nodes.iter().enumerate() {
            for (number, branch) in (1..).zip(&node.branches) {
                let this = [Wish::Met(id), Wish::Comes(&branch.when, HOLDS)];
                let before = node.branches[..number - 1].iter();
                let before = before.map(|it| Wish::Comes(&it.when, FAILS.or(NEITHER)));
                let wishes = this.into_iter().chain(before).collect();
                let problem = |others| Problem::Branch {
                    node: id,
                    number,
                    others,
                };
                let some = self.against(&[], wishes, problem((1..number).collect()));
                if let Some(some) = some {
                    // Branches have their numbers from 1, and come after two other wishes.
                    let others = some.into_iter().filter(|it| *it > 1).map(|it| it - 1);
                    self.checkup.problems.push(problem(others.collect()));
                    self.behind.extend(&node.nodes);
                }
            }
        }
    }

    fn rules(&mut self) {
        let rules = &self.program.rules;
        let mut filters = Vec::new();
        for (number, rule) in rules.iter().enumerate() {
            let wishes = vec![Wish::Comes(&rule.condition, HOLDS)];
            let problem = Problem::Rule(number);
            if self.against(&[], wishes, problem.clone()).is_some() {
                self.checkup.problems.push(problem);
                self.behind.extend(&rule.uses.nodes);
            } else if rule.action == CompiledAction::Filter {
                filters.push(number);
            }
        }
        // Those that are too much together are left out of the next round.
        loop {
            let conditions = filters.iter().map(|it: &usize| &rules[*it].condition);
            let wishes = conditions.map(|it| Wish::Comes(it, HOLDS)).collect();
            let problem = Problem::Filters(filters.clone());
            let Some(some) = self.against(&[], wishes, problem) else {
                break;
            };
            let some: Vec<usize> = some.into_iter().map(|it| filters[it]).collect();
            filters.retain(|it| !some.contains(it));
            self.checkup.problems.push(Problem::Filters(some));
        }
    }

    fn body(
        &mut self,
        block: usize,
        body: &'a [CompiledStmt],
        path: &mut Vec<usize>,
        around: &mut Vec<(&'a Cond, &'a String)>,
    ) {
        let lets = &self.program.blocks[block].lets;
        for (number, stmt) in body.iter().enumerate() {
            let CompiledStmt::When {
                condition,
                text,
                body,
                uses,
                ..
            } = stmt
            else {
                continue;
            };
            path.push(number);
            let all = [condition]
                .into_iter()
                .chain(around.iter().map(|(it, _)| *it));
            let wishes = all.map(|it| Wish::Comes(it, HOLDS)).collect();
            let problem = |others: Vec<&(&Cond, &String)>| Problem::When {
                block,
                path: path.clone(),
                others: others.iter().map(|(_, text)| text.to_string()).collect(),
            };
            let some = self.against(lets, wishes, problem(around.iter().collect()));
            if let Some(some) = some {
                let others = some.into_iter().filter(|it| *it > 0);
                let others = others.map(|it| &around[it - 1]).collect();
                self.checkup.problems.push(problem(others));
                self.behind.extend(named(stmt));
            } else {
                around.push((condition, text));
                let all = around.iter().map(|(it, _)| (*it).clone()).collect();
                self.whens.push(When {
                    condition: Cond::All(all),
                    uses,
                    lets,
                });
                self.body(block, body, path, around);
                around.pop();
            }
            path.pop();
        }
    }

    fn questions(&mut self) {
        let program = self.program;
        // What another question passes on is of use, or else that one is not. And as long as
        // there is something wrong with a condition, nobody knows what it is going to need.
        let passed_on = program.queries().flat_map(|query| query.decisions());
        let passed_on = passed_on.map(|(id, _)| id);
        let used = passed_on.chain(self.behind.iter().copied()).collect();
        let used = with_all_behind(program, used);
        for (id, node) in program.nodes.iter().enumerate() {
            if node.otherwise.is_none() || used.contains(&id) {
                continue;
            }
            match self.matters(id) {
                Ok(true) => {}
                Ok(false) => self.checkup.problems.push(Problem::Question(id)),
                Err(TooMuch) => self.checkup.open.push(Problem::Question(id)),
            }
        }
    }

    /// Whether what the question of a decision is answered can make a difference to a rule or
    /// to an event block.
    fn matters(&self, asked: NodeId) -> Result<bool, TooMuch> {
        let program = self.program;
        let looks_at = |uses: &Uses| with_all_behind(program, uses.nodes.clone()).contains(&asked);
        let rules = program.rules.iter().filter(|rule| looks_at(&rule.uses));
        let rules = rules.map(|rule| {
            // Such a filter marks the window if its condition neither holds nor fails.
            let marks = rule.action == CompiledAction::Filter && rule.on_unknown == OnUnknown::Show;
            makes_a_difference(program, &[], asked, &rule.condition, !marks)
        });
        let whens = self.whens.iter().filter(|when| looks_at(when.uses));
        let whens =
            whens.map(|when| makes_a_difference(program, when.lets, asked, &when.condition, true));
        let mut result = Ok(false);
        for it in rules.chain(whens) {
            match it {
                Ok(true) => return it,
                Ok(false) => {}
                Err(TooMuch) => result = it,
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::super::{legacy, session};
    use super::*;
    use crate::dsl::{RuleSet, builtin_sheet_presets};
    use pretty_assertions::assert_eq;

    fn compile(text: &str) -> Compiled {
        let mut rules = RuleSet::default();
        rules.add_text(text).unwrap();
        session::compile(&rules).unwrap()
    }

    /// What there is to say about some rules, which begin in the second line.
    fn check(source: &str) -> Vec<String> {
        let program = compile(&format!("version 2;\n{source}"));
        let checkup = Checkup::of(&program);
        assert_eq!(checkup.open, [], "{source}");
        let lines = checkup.report(&program);
        lines.iter().map(Diagnostic::to_string).collect()
    }

    /// A decision with a question, for rules to use.
    const KIND: &str = "enum Kind { work, chat, other }
        decision kind: Kind {
            when window.title=\"*mail*\" => work;
            otherwise choose(\"What is it for?\", inputs=[window.title], options=[work, chat]);
        }";

    /// What else conditions can be about, with something that uses all of it.
    const SHARE: &str = "kind=chat: pin; share=0.5: pin;
        decision share: Score = score(\"How much?\", inputs=[window.title]);";

    #[test]
    fn conditions_that_never_hold_are_found() {
        for never in [
            "all(geom.width<100, geom.width>=100)",
            "all(geom.width>1, geom.width<2)",
            "all(wm.type=DOCK, wm.type=NORMAL)",
            "not(any(clients, clients<>true, clients=false, not(clients)))",
            "all(window.title=\"a\", window.title=\"b\")",
            "all(window.title=\"mail\", window.title<>\"m*\")",
            "all(window.title=\"mail*\", window.title=\"* - chat\", window.title=\"????\")",
            "all(window.title=\"*mail*\", not(window.title=\"*a*\"))",
            "all(not(window.title=\"*a*\"), window.title=\"*mail*\")",
            "window.title<>\"*\"",
            "geom.width<>geom.width",
            "all(geom.width<geom.height, geom.height<geom.width)",
            "all(has(app.categories, \"Game\"), not(has(app.categories, \"Game\")))",
            "events.of(window).last(1s).count()<0",
            "all(share>0.4, share<0.3)",
            // Neither the branch nor the question gives this.
            "kind=other",
            // Then it is work.
            "all(kind=chat, window.title=\"*a mail*\")",
        ] {
            let lines = check(&format!("{KIND}\n{never}: pin; {SHARE}"));
            assert_eq!(lines, [format!("line 7:1: `{never}` never holds")]);
        }
    }

    #[test]
    fn conditions_that_may_hold_are_left_alone() {
        for may in [
            "all(geom.width<101, geom.width>=100)",
            // This takes the numbers of a window for what they are.
            "geom.width<0",
            "all(window.title=\"mail*\", window.title=\"* - chat\")",
            "all(window.title<>\"mail\", window.title=\"m*\")",
            // With one of the patterns the other one matches, too, and without it need not.
            "all(any(all(window.title=\"*mail*\", wm.modal), window.title<>\"*a*\"), not(wm.modal))",
            "all(has(app.categories, \"Game\"), not(has(app.categories, \"Office\")))",
            "all(geom.width<=geom.height, geom.height<=geom.width)",
            "window.title=app.name",
            "share>0.99",
            "share<0.01",
            "all(share>0.3, share<0.31)",
            "all(kind=chat, window.title=\"*mai*\")",
            "all(events.of(window).last(1s).count()=0, session.mapped_for=0ms)",
        ] {
            let lines = check(&format!("{KIND} {may}: pin; {SHARE}"));
            assert_eq!(lines, [""; 0], "{may}");
        }
    }

    #[test]
    fn branches_that_never_decide_are_found() {
        let lines = check(
            "decision size: Bool requires context.project {
                when geom.width<100 => false;
                when geom.width<50 => true;
                when all(geom.width=1, wm.modal) => true;
                when geom.width>=100 => true;
                when any(geom.width=7, geom.width=700) => false;
                when all(wm.modal, not(wm.modal)) => false;
                when geom.height>1 => true;
             }
             size: pin;",
        );
        assert_eq!(
            lines,
            [
                "line 4:17: this branch of `size` never decides: \
                 whenever `geom.width<50` holds, branch 1 does",
                "line 5:17: this branch of `size` never decides: \
                 whenever `all(geom.width=1, wm.modal)` holds, branch 1 does",
                "line 7:17: this branch of `size` never decides: \
                 whenever `any(geom.width=7, geom.width=700)` holds, branch 1 or 4 does",
                "line 8:17: `all(wm.modal, not(wm.modal))` never holds, \
                 so this branch of `size` never decides",
            ]
        );
        // Having a goal is enough to be a project, but not to have a name.
        let decision = |needs: &str| {
            check(&format!(
                "decision known: Bool requires {needs} {{
                    when any(context.project.name=\"x\", context.project.name<>\"x\") => true;
                    when context.project.goal=\"*\" => false;
                 }}
                 known: pin;"
            ))
        };
        assert_eq!(decision("context.project"), [""; 0]);
        assert_eq!(
            decision("context.project.name"),
            ["line 4:21: this branch of `known` never decides: \
                 whenever `context.project.goal=\"*\"` holds, branch 1 does"]
        );
    }

    #[test]
    fn conditions_of_event_blocks_are_seen_with_those_around_them() {
        let lines = check(
            "on configure {
                when geom.width<100 {
                    when wm.modal {
                        when geom.width>200 { pin; when wm.modal=false { highlight; } }
                        when all(geom.width>200, geom.width<=200) { pin; }
                        when any(geom.width>200, not(wm.modal)) { pin; }
                    }
                    when geom.width>10 { pin; }
                }
                when geom.width>200 { pin; }
                let kind = choose(\"What?\", inputs=[window.title], options=[a, b]);
                when kind=a { when kind=b { save_trace(); } }
             }",
        );
        assert_eq!(
            lines,
            [
                "line 5:25: `geom.width>200` never holds inside `geom.width<100`",
                "line 6:25: `all(geom.width>200, geom.width<=200)` never holds",
                "line 7:25: `any(geom.width>200, not(wm.modal))` never holds inside \
                 `geom.width<100` and `wm.modal`",
                "line 13:31: `kind=b` never holds inside `kind=a`",
            ]
        );
    }

    #[test]
    fn filters_that_clash_are_found() {
        let lines = check(
            "geom.width>100: filter;
             wm.modal: filter;
             rule narrow { match geom.width<50; action filter; }
             geom.width>200: filter;
             not(clients): filter;
             any(clients, wm.modal=false): filter;
             geom.width<90: pin;
             all(wm.pid=1, wm.pid=2): filter;
             wm.pid=1: filter;",
        );
        assert_eq!(
            lines,
            [
                "line 4:14: `geom.width>100` and `narrow` never hold together, \
                 so every window is dropped or marked as undecided",
                "line 7:14: `wm.modal`, `not(clients)` and `any(clients, wm.modal=false)` \
                 never hold together, so every window is dropped or marked as undecided",
                "line 9:14: `all(wm.pid=1, wm.pid=2)` never holds",
            ]
        );
        // Without marks there is nothing left at all.
        let lines = check(
            "rule a { match wm.modal; on_unknown hide; }
             rule b { match not(wm.modal); on_unknown hide; }",
        );
        let text = "line 3:14: `a` and `b` never hold together, so every window is dropped";
        assert_eq!(lines, [text]);
    }

    #[test]
    fn questions_that_make_no_difference_are_found() {
        let checked = |rest: &str| check(&format!("{KIND}\n{rest}"));
        let unused = "line 3:9: nothing uses `kind`, so its question is never put";
        let useless = "line 3:9: whatever the answer for `kind` is, it makes no difference";
        let nothing: [&str; 0] = [];
        let no_class = "any(all(kind=chat, wm.class=\"x\", wm.class<>\"x\"), clients)";
        assert_eq!(checked("clients: pin;"), [unused]);
        for (rest, lines) in [
            ("kind=chat: pin;", &nothing[..]),
            // Without an answer such a filter shows windows marked, but which one it is does
            // not matter.
            ("any(kind=chat, kind=work): filter;", &[useless]),
            (
                "all(kind=chat, kind=work): pin;",
                &["line 7:1: `all(kind=chat, kind=work)` never holds"],
            ),
            // Of a condition that never holds nobody knows yet what it is going to need.
            (
                "on map { when all(kind=chat, kind=work) { pin; } }",
                &["line 7:10: `all(kind=chat, kind=work)` never holds"],
            ),
            (
                "decision d: Bool { when all(kind=chat, kind=work) => false; when clients => true; }
                 d: pin;",
                &["line 7:20: `all(kind=chat, kind=work)` never holds, \
                   so this branch of `d` never decides"],
            ),
            // If there is no class, this neither holds nor fails for a chat. That counts for
            // filters that mark such windows, and for nothing else.
            (&format!("{no_class}: filter;"), &nothing),
            (&format!("{no_class}: pin;"), &[useless]),
            (
                &format!("rule {{ match {no_class}; on_unknown hide; action filter; }}"),
                &[useless],
            ),
            // Where a window is has nothing to do with the answer.
            (
                "any(all(kind=chat, geom.x<geom.y), all(kind=work, geom.x<geom.y)): pin;",
                &[useless],
            ),
            (
                "decision d: Kind = choose(\"And now?\", inputs=[wm.class], options=[work, chat]);
                 kind=d: pin;",
                &nothing,
            ),
            // With such a title there is no question, and without a title there is.
            ("all(kind=work, window.title=\"*mail*\"): pin;", &[useless]),
            ("any(kind=chat, window.title<>\"*mail*\"): pin;", &nothing),
            ("on map { when kind=chat { pin; } }", &nothing),
            (
                "on map { when wm.modal { when any(kind=chat, wm.modal) { pin; } } }",
                &[useless],
            ),
            // Whoever asks passes the answer on.
            (
                "on map { let a = decide(\"Yes?\", inputs=[kind]); pin; }",
                &nothing,
            ),
            (
                "decision d: Bool = decide(\"Yes?\", inputs=[kind]); d: pin;",
                &nothing,
            ),
            (
                "decision d: Bool { when kind=chat => true; }
                 on map { let a = decide(\"Yes?\", inputs=[d]); pin; }",
                &nothing,
            ),
            // Then it is the other question that nobody needs.
            (
                "decision d: Bool = decide(\"Yes?\", inputs=[kind]);",
                &["line 7:1: nothing uses `d`, so its question is never put"],
            ),
            // Without a project nobody asks, and with one this holds anyway.
            (
                "decision d: Bool requires context.project.name = decide(\"Yes?\", inputs=[kind]);
                 any(d, context.project.name=\"x\", context.project.name<>\"x\"): pin;",
                &["line 7:1: whatever the answer for `d` is, it makes no difference"],
            ),
        ] {
            assert_eq!(checked(rest), lines, "{rest}");
        }
    }

    #[test]
    fn long_lists_are_no_obstacle() {
        let list = |what: &str| {
            let items: Vec<String> = (0..30)
                .map(|it| format!("{what}=\"*{it} {what}*\""))
                .collect();
            format!("any({})", items.join(", "))
        };
        let lists = ["window.title", "wm.class", "wm.instance", "app.name"].map(list);
        let lists = lists.join(",\n");
        let checked = |rest: &str| check(&format!("{KIND}\n{rest}"));
        let useless = "line 3:9: whatever the answer for `kind` is, it makes no difference";
        assert_eq!(checked(&format!("all({lists}, kind=chat): pin;")), [""; 0]);
        let any = format!("all({lists}, any(kind=chat, kind=work)): pin;");
        assert_eq!(checked(&any), [useless]);
        let never = format!("all({lists}, geom.width<10, geom.width>20): pin; kind=chat: pin;");
        assert_eq!(checked(&never).len(), 1);
        let clash = format!(
            "rule a {{ match all({lists}, geom.width<10); }}
             rule b {{ match all({lists}, geom.width>20); }}
             kind=chat: pin;"
        );
        let clash = checked(&clash);
        assert_eq!(clash.len(), 1);
        assert!(clash[0].contains("`a` and `b` never hold together"));
    }

    #[test]
    fn a_search_without_an_end_is_given_up() {
        // Eleven numbers below ten cannot all be different, but it takes a while to see that.
        let number = |it| format!("events.of(window).last({}ms).count()", it + 1);
        let mut all: Vec<String> = (0..11).map(|it| number(it) + "<10").collect();
        for one in 0..11 {
            let same = (0..one).flat_map(|other| (0..10).map(move |value| (other, value)));
            all.extend(same.map(|(other, value)| {
                format!(
                    "not(all({}={value}, {}={value}))",
                    number(one),
                    number(other)
                )
            }));
        }
        let text = format!(
            "version 2;\n{KIND}\nall(kind=chat, {}): pin;",
            all.join(", ")
        );
        let program = compile(&text);
        let checkup = Checkup::of(&program);
        assert_eq!(
            (checkup.problems, checkup.open),
            (vec![], vec![Problem::Rule(0), Problem::Question(0)])
        );
    }

    #[test]
    fn the_example_in_the_reference_is_right() {
        let reference = include_str!("../../docs/dsl.md");
        let (_, section) = reference.split_once("### Looking for Mistakes").unwrap();
        // Commands, rules, and what comes of them.
        let examples: Vec<&str> = section.split("```").skip(1).step_by(2).collect();
        let program = compile(examples[1].trim_start());
        let lines = Checkup::of(&program).report(&program);
        let lines: Vec<String> = lines.iter().map(|line| format!("{line}\n")).collect();
        assert_eq!(lines.concat(), examples[2].trim_start());
    }

    #[test]
    fn built_in_sheets_have_no_problems() {
        for preset in builtin_sheet_presets() {
            let mut rules = RuleSet::default();
            rules.add_text(preset.rule_text).unwrap();
            let program = session::compile(&rules).unwrap();
            for program in [legacy::as_program(&rules.legacy), program] {
                let checkup = Checkup::of(&program);
                assert_eq!(checkup.problems, [], "{}", preset.name);
                assert_eq!(checkup.open, [], "{}", preset.name);
            }
        }
    }
}
