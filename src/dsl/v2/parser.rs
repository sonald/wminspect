//! Tokens to syntax tree. Names are not looked up here; [`super::check`] does that.

use super::Diagnostic;
use super::ast::*;
use super::lexer::{Token, scan};
use super::text::plain;
use crate::core::facts::Micros;

/// The language version this module reads.
pub const VERSION: i64 = 2;

/// Deeper nesting is a mistake, and must not cost the stack.
const MAX_DEPTH: usize = 64;

type Parsed<T> = Result<T, Diagnostic>;

pub fn parse(source: &str) -> Result<Program, Vec<Diagnostic>> {
    let mut parser = Parser::new(source).map_err(|err| vec![err])?;
    parser.version().map_err(|err| vec![err])?;
    let mut program = Program::default();
    let mut errors = Vec::new();
    while parser.peek() != &Token::End {
        match parser.item() {
            Ok(item) => program.items.push(item),
            Err(err) => {
                errors.push(err);
                parser.skip_item();
            }
        }
    }
    if errors.is_empty() {
        Ok(program)
    } else {
        Err(errors)
    }
}

/// A single condition, for tools that put rules together.
pub fn parse_expr(source: &str) -> Parsed<Expr> {
    let mut parser = Parser::new(source)?;
    let expr = parser.expr(0)?;
    parser.expect_end()?;
    Ok(expr)
}

pub fn parse_path(source: &str) -> Parsed<Path> {
    let mut parser = Parser::new(source)?;
    let path = parser.path()?;
    parser.expect_end()?;
    Ok(path)
}

struct Parser {
    tokens: Vec<(Token, Span)>,
    position: usize,
    /// Where the current item began, for skipping the rest of it.
    item_start: usize,
}

fn is(token: &Token, keyword: &str) -> bool {
    matches!(token, Token::Word(word) if word.eq_ignore_ascii_case(keyword))
}

impl Parser {
    fn new(source: &str) -> Parsed<Self> {
        Ok(Self {
            tokens: scan(source)?,
            position: 0,
            item_start: 0,
        })
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.position].0
    }

    fn peek_second(&self) -> &Token {
        let last = self.tokens.len() - 1;
        &self.tokens[(self.position + 1).min(last)].0
    }

    fn at(&self) -> Span {
        self.tokens[self.position].1
    }

    fn next(&mut self) -> Token {
        let token = self.peek().clone();
        if token != Token::End {
            self.position += 1;
        }
        token
    }

    fn unexpected<T>(&self, expected: &str) -> Parsed<T> {
        Err(Diagnostic::new(
            self.at(),
            format!("expected {expected}, found {}", self.peek()),
        ))
    }

    fn accept(&mut self, sign: &'static str) -> bool {
        let found = self.peek() == &Token::Sign(sign);
        if found {
            self.next();
        }
        found
    }

    fn expect(&mut self, sign: &'static str) -> Parsed<()> {
        if self.accept(sign) {
            return Ok(());
        }
        self.unexpected(&format!("`{sign}`"))
    }

    fn expect_end(&mut self) -> Parsed<()> {
        match self.peek() {
            Token::End => Ok(()),
            _ => self.unexpected("nothing more"),
        }
    }

    fn accept_word(&mut self, keyword: &str) -> bool {
        let found = is(self.peek(), keyword);
        if found {
            self.next();
        }
        found
    }

    fn word(&mut self, what: &str) -> Parsed<String> {
        match self.peek() {
            Token::Word(word) => {
                let word = word.clone();
                self.next();
                Ok(word)
            }
            _ => self.unexpected(what),
        }
    }

    /// After an error: go on behind the item that has it.
    fn skip_item(&mut self) {
        let mut depth = 0;
        for position in self.item_start..self.tokens.len() {
            let done = match self.tokens[position].0 {
                Token::Sign("{") => {
                    depth += 1;
                    false
                }
                Token::Sign("}") => {
                    depth -= 1;
                    depth <= 0
                }
                Token::Sign(";") => depth == 0,
                Token::End => {
                    self.position = position;
                    return;
                }
                _ => false,
            };
            if done && position >= self.position {
                self.position = position + 1;
                return;
            }
        }
    }

    fn version(&mut self) -> Parsed<()> {
        let at = self.at();
        if !self.accept_word("version") {
            return self.unexpected("`version 2;`");
        }
        match self.next() {
            Token::Int(VERSION) => {}
            Token::Int(other) => {
                let message = format!("version {other} is not supported, this is version 2");
                return Err(Diagnostic::new(at, message));
            }
            _ => return Err(Diagnostic::new(at, "expected `version 2;`")),
        }
        if self.peek() == &Token::End {
            return Ok(());
        }
        self.expect(";")
    }

    fn item(&mut self) -> Parsed<Item> {
        self.item_start = self.position;
        let named = matches!(self.peek_second(), Token::Word(_));
        let token = self.peek().clone();
        if named && is(&token, "enum") {
            return self.enum_def().map(Item::Enum);
        }
        if named && is(&token, "decision") {
            return self.decision().map(Item::Decision);
        }
        if named && is(&token, "on") {
            return self.block().map(Item::On);
        }
        let braced = self.peek_second() == &Token::Sign("{");
        if (named || braced) && is(&token, "rule") {
            return self.rule().map(Item::Rule);
        }
        self.short_rule().map(Item::Rule)
    }

    /// Blocks do not need a semicolon after the brace, but may have one.
    fn close(&mut self) {
        self.accept(";");
    }

    fn enum_def(&mut self) -> Parsed<EnumDef> {
        let at = self.at();
        self.next();
        let name = self.word("a name")?;
        self.expect("{")?;
        let variants = self.words("}")?;
        self.close();
        Ok(EnumDef { name, variants, at })
    }

    /// Words separated by commas, up to and including `end`.
    fn words(&mut self, end: &'static str) -> Parsed<Vec<String>> {
        let mut words = Vec::new();
        while !self.accept(end) {
            words.push(self.word("a name")?);
            if !self.accept(",") {
                self.expect(end)?;
                break;
            }
        }
        Ok(words)
    }

    fn decision(&mut self) -> Parsed<Decision> {
        let at = self.at();
        self.next();
        let name = self.word("a name")?;
        self.expect(":")?;
        let ty = self.word("a type: Bool, Score or an enum")?;
        let mut requires = Vec::new();
        if self.accept_word("requires") {
            requires.push(self.path()?);
            while self.accept(",") {
                requires.push(self.path()?);
            }
        }
        let mut decision = Decision {
            name,
            ty,
            requires,
            branches: Vec::new(),
            otherwise: None,
            at,
        };
        if self.accept("=") {
            decision.otherwise = Some(self.query()?);
            self.expect(";")?;
            return Ok(decision);
        }
        if !self.accept("{") {
            return self.unexpected("`{` or `=`");
        }
        while !self.accept("}") {
            let at = self.at();
            if decision.otherwise.is_some() {
                return self.unexpected("`}`, because `otherwise` comes last");
            }
            if self.accept_word("when") {
                let when = self.expr(0)?;
                self.expect("=>")?;
                let value = self.operand()?;
                self.expect(";")?;
                decision.branches.push(Branch { when, value, at });
            } else if self.accept_word("otherwise") {
                decision.otherwise = Some(self.query()?);
                self.expect(";")?;
            } else {
                return self.unexpected("`when`, `otherwise` or `}`");
            }
        }
        self.close();
        Ok(decision)
    }

    fn at_query(&self) -> bool {
        [Ask::Choose, Ask::Decide, Ask::Score]
            .iter()
            .any(|ask| is(self.peek(), ask.name()))
            && self.peek_second() == &Token::Sign("(")
    }

    fn query(&mut self) -> Parsed<Query> {
        let at = self.at();
        if !self.at_query() {
            return self.unexpected("`choose(…)`, `decide(…)` or `score(…)`");
        }
        let word = self.word("a question")?;
        let ask = [Ask::Choose, Ask::Decide, Ask::Score]
            .into_iter()
            .find(|ask| word.eq_ignore_ascii_case(ask.name()))
            .unwrap();
        self.expect("(")?;
        let prompt = match self.next() {
            Token::Str(literal) => plain(&literal),
            _ => {
                let message = format!("{} begins with the question in quotes", ask.name());
                return Err(Diagnostic::new(at, message));
            }
        };
        let (mut inputs, mut options) = (None, None);
        while self.accept(",") {
            let at = self.at();
            let name = self.word("`inputs=` or `options=`")?;
            self.expect("=")?;
            let twice = if name.eq_ignore_ascii_case("inputs") {
                self.expect("[")?;
                let mut paths = Vec::new();
                while !self.accept("]") {
                    paths.push(self.path()?);
                    if !self.accept(",") {
                        self.expect("]")?;
                        break;
                    }
                }
                inputs.replace(paths).is_some()
            } else if name.eq_ignore_ascii_case("options") {
                let list = if self.accept("[") {
                    Options::List(self.words("]")?)
                } else {
                    Options::Enum(self.word("an enum or a list of options")?)
                };
                options.replace(list).is_some()
            } else {
                let message = format!("`{name}` is not a parameter of {}", ask.name());
                return Err(Diagnostic::new(at, message));
            };
            if twice {
                return Err(Diagnostic::new(at, format!("`{name}` is given twice")));
            }
        }
        self.expect(")")?;
        Ok(Query {
            ask,
            prompt,
            inputs: inputs.unwrap_or_default(),
            options,
            at,
        })
    }

    fn expr(&mut self, depth: usize) -> Parsed<Expr> {
        if depth > MAX_DEPTH {
            return Err(Diagnostic::new(
                self.at(),
                "conditions are nested too deeply",
            ));
        }
        let call = self.peek_second() == &Token::Sign("(");
        if call && (is(self.peek(), "all") || is(self.peek(), "any")) {
            let all = is(self.peek(), "all");
            let at = self.at();
            self.next();
            self.next();
            let mut items = Vec::new();
            while !self.accept(")") {
                items.push(self.expr(depth + 1)?);
                if !self.accept(",") {
                    self.expect(")")?;
                    break;
                }
            }
            if items.is_empty() {
                let name = if all { "all" } else { "any" };
                return Err(Diagnostic::new(at, format!("{name}() needs a condition")));
            }
            return Ok(if all {
                Expr::All(items)
            } else {
                Expr::Any(items)
            });
        }
        if call && is(self.peek(), "not") {
            self.next();
            self.next();
            let item = self.expr(depth + 1)?;
            self.expect(")")?;
            return Ok(Expr::Not(Box::new(item)));
        }
        if call && is(self.peek(), "has") {
            self.next();
            self.next();
            let set = self.path()?;
            self.expect(",")?;
            let at = self.at();
            let Token::Str(literal) = self.next() else {
                return Err(Diagnostic::new(at, "has() compares with text in quotes"));
            };
            self.expect(")")?;
            let item = plain(&literal);
            return Ok(Expr::Has { set, item });
        }
        let left = self.path()?;
        let op = match self.peek() {
            Token::Sign("=") => CmpOp::Eq,
            Token::Sign("<>" | "!=") => CmpOp::Ne,
            Token::Sign("<") => CmpOp::Lt,
            Token::Sign("<=") => CmpOp::Le,
            Token::Sign(">") => CmpOp::Gt,
            Token::Sign(">=") => CmpOp::Ge,
            _ => return Ok(Expr::Is(left)),
        };
        self.next();
        let right = self.operand()?;
        Ok(Expr::Compare { left, op, right })
    }

    fn operand(&mut self) -> Parsed<Operand> {
        let operand = match self.peek().clone() {
            Token::Str(literal) => Operand::Str(literal),
            Token::Int(value) => Operand::Int(value),
            Token::Num(value) => Operand::Num(value),
            Token::Duration(value) => Operand::Duration(value),
            word if is(&word, "true") => Operand::Bool(true),
            word if is(&word, "false") => Operand::Bool(false),
            Token::Word(_) => return self.path().map(Operand::Path),
            _ => return self.unexpected("a value"),
        };
        self.next();
        Ok(operand)
    }

    fn path(&mut self) -> Parsed<Path> {
        let at = self.at();
        let mut parts = Vec::new();
        loop {
            let name = self.word("a name")?;
            let mut args = None;
            if !parts.is_empty() && self.accept("(") {
                let mut values = Vec::new();
                while !self.accept(")") {
                    values.push(self.operand()?);
                    if !self.accept(",") {
                        self.expect(")")?;
                        break;
                    }
                }
                args = Some(values);
            }
            parts.push(Part { name, args });
            if !self.accept(".") {
                return Ok(Path { parts, at });
            }
        }
    }

    /// `condition: action;` The action can be left out and means `filter`; the last
    /// semicolon of a source can be left out as well.
    fn short_rule(&mut self) -> Parsed<Rule> {
        let at = self.at();
        let condition = self.expr(0)?;
        let action = if self.accept(":") {
            self.action()?
        } else {
            Action::Filter
        };
        if self.peek() != &Token::End {
            self.expect(";")?;
        }
        Ok(Rule {
            name: None,
            condition,
            on_unknown: None,
            action,
            at,
        })
    }

    fn rule(&mut self) -> Parsed<Rule> {
        let at = self.at();
        self.next();
        let name = match self.peek() {
            Token::Word(_) => Some(self.word("a name")?),
            _ => None,
        };
        self.expect("{")?;
        let (mut condition, mut on_unknown, mut action) = (None, None, None);
        while !self.accept("}") {
            let at = self.at();
            let part = self.word("`match`, `on_unknown`, `action` or `}`")?;
            let twice = if part.eq_ignore_ascii_case("match") {
                condition.replace(self.expr(0)?).is_some()
            } else if part.eq_ignore_ascii_case("on_unknown") {
                let choice = if self.accept_word("show") {
                    OnUnknown::Show
                } else if self.accept_word("hide") {
                    OnUnknown::Hide
                } else {
                    return self.unexpected("`show` or `hide`");
                };
                on_unknown.replace(choice).is_some()
            } else if part.eq_ignore_ascii_case("action") {
                action.replace(self.action()?).is_some()
            } else {
                let message = format!("expected `match`, `on_unknown` or `action`, found `{part}`");
                return Err(Diagnostic::new(at, message));
            };
            if twice {
                return Err(Diagnostic::new(at, format!("`{part}` is given twice")));
            }
            self.expect(";")?;
        }
        self.close();
        let Some(condition) = condition else {
            return Err(Diagnostic::new(at, "this rule has no `match`"));
        };
        Ok(Rule {
            name,
            condition,
            on_unknown,
            action: action.unwrap_or(Action::Filter),
            at,
        })
    }

    fn action(&mut self) -> Parsed<Action> {
        let at = self.at();
        let name = self.word("an action")?;
        let name = name.to_lowercase();
        match name.as_str() {
            "filter" => Ok(Action::Filter),
            "pin" | "highlight" => {
                let mut target = None;
                if self.accept("(") && !self.accept(")") {
                    target = Some(self.path()?);
                    self.expect(")")?;
                }
                Ok(match name.as_str() {
                    "pin" => Action::Pin(target),
                    _ => Action::Highlight(target),
                })
            }
            "capture" => {
                let (before, after) = self.capture_range(at)?;
                Ok(Action::Capture { before, after })
            }
            "save_trace" => {
                if self.accept("(") {
                    self.expect(")")?;
                }
                Ok(Action::SaveTrace)
            }
            _ => Err(Diagnostic::new(
                at,
                format!(
                    "unknown action `{name}`; actions are filter, pin, highlight, capture and save_trace"
                ),
            )),
        }
    }

    fn capture_range(&mut self, at: Span) -> Parsed<(Micros, Micros)> {
        let usage = || Diagnostic::new(at, "write capture(before=2s, after=1s)");
        self.expect("(")?;
        let (mut before, mut after) = (None, None);
        while !self.accept(")") {
            let name = self.word("`before=` or `after=`")?;
            self.expect("=")?;
            let Token::Duration(value) = self.next() else {
                return Err(usage());
            };
            let slot = match name.to_lowercase().as_str() {
                "before" => &mut before,
                "after" => &mut after,
                _ => return Err(usage()),
            };
            if slot.replace(value).is_some() {
                return Err(Diagnostic::new(at, format!("`{name}` is given twice")));
            }
            if !self.accept(",") {
                self.expect(")")?;
                break;
            }
        }
        if before.is_none() && after.is_none() {
            return Err(usage());
        }
        Ok((before.unwrap_or(0), after.unwrap_or(0)))
    }

    fn block(&mut self) -> Parsed<Block> {
        let at = self.at();
        self.next();
        let event = self.word("an event")?;
        let body = self.body(0)?;
        self.close();
        Ok(Block { event, body, at })
    }

    fn body(&mut self, depth: usize) -> Parsed<Vec<Stmt>> {
        if depth > MAX_DEPTH {
            return Err(Diagnostic::new(self.at(), "blocks are nested too deeply"));
        }
        self.expect("{")?;
        let mut body = Vec::new();
        while !self.accept("}") {
            let at = self.at();
            if is(self.peek(), "let") && matches!(self.peek_second(), Token::Word(_)) {
                self.next();
                let name = self.word("a name")?;
                self.expect("=")?;
                let value = if self.at_query() {
                    LetValue::Query(self.query()?)
                } else {
                    LetValue::Path(self.path()?)
                };
                self.expect(";")?;
                body.push(Stmt::Let { name, value, at });
            } else if self.accept_word("when") {
                let condition = self.expr(0)?;
                let inner = self.body(depth + 1)?;
                self.close();
                body.push(Stmt::When {
                    condition,
                    body: inner,
                    at,
                });
            } else {
                let action = self.action()?;
                self.expect(";")?;
                body.push(Stmt::Act { action, at });
            }
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn errors(source: &str) -> Vec<String> {
        parse(source)
            .unwrap_err()
            .iter()
            .map(Diagnostic::to_string)
            .collect()
    }

    #[test]
    fn printed_programs_parse_to_the_same_tree() {
        let source = r#"
            VERSION 2;
            enum Role { application, dialog, other, }
            Decision role: Role requires context.project.goal, context.project.topics {
                WHEN all(wm.type=DIALOG, NOT(wm.modal)) => dialog;
                otherwise choose("What is \"this\"?\n*really*", inputs=[window.title, app.categories], options=Role);
            }
            decision s: Score = score("how much", inputs=[role]);
            window.title="a\*b*\\" : pin;
            has(app.categories, "Text*Editor"): highlight;
            geom.x<-10;
            events.of(window).kind(configure).last(500ms).count()>10: capture(after=1.5s);
            rule keep { match role=application; on_unknown hide; action Filter; }
            on destroy {
                let kind = choose("?", inputs=[last_snapshot], options=[menu, other]);
                let h = events.last(2m);
                when any(kind=menu, lifetime<300ms) { save_trace(); when wm.modal { pin(window); } }
            }"#;
        let program = parse(source).unwrap();
        assert_eq!(program.items.len(), 9);
        let printed = program.to_string();
        assert_eq!(parse(&printed).unwrap(), program, "{printed}");

        let json = serde_json::to_string(&program).unwrap();
        assert_eq!(serde_json::from_str::<Program>(&json).unwrap(), program);
        let bytes = bincode::serialize(&program).unwrap();
        assert_eq!(bincode::deserialize::<Program>(&bytes).unwrap(), program);
    }

    #[test]
    fn printed_numbers_can_be_read_back() {
        for number in [
            "0.5",
            "0.00001",
            "0.000000000000123",
            "1.0",
            "10000000000000000000000.0",
            "-0.000001",
            "7",
            "0.0015s",
            "1.234567ms",
        ] {
            let source = format!("version 2;\ns>{number}: pin;\n");
            let program = parse(&source).unwrap();
            let printed = program.to_string();
            assert_eq!(parse(&printed).as_ref(), Ok(&program), "{printed}");
        }
        let endless = format!("version 2; s>{}.0: pin;", "9".repeat(400));
        assert!(errors(&endless)[0].contains("is not a number"));
    }

    #[test]
    fn a_wrong_version_is_the_only_error() {
        let found = errors("version 3; nonsense nonsense;");
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("version 3 is not supported"), "{found:?}");
        assert!(errors("wm.modal: filter;")[0].contains("version 2;"));
    }

    #[test]
    fn errors_name_the_place_and_do_not_hide_the_next_one() {
        let source = "version 2;\nwm.modal: remove;\nenum E { a b }\nrule r { action pin; }\nwm.modal: pin;\n(";
        let found = errors(source);
        assert_eq!(found.len(), 4, "{found:#?}");
        assert!(found[0].starts_with("line 2:11: unknown action `remove`"));
        assert!(found[1].starts_with("line 3:12: expected `}`"));
        assert!(found[2].contains("no `match`"));
        assert!(found[3].starts_with("line 6:1"));
    }

    #[test]
    fn mistakes_get_an_explanation() {
        for (source, message) in [
            ("version 2; all(): filter;", "needs a condition"),
            ("version 2; name=*dock*: filter;", "only inside quotes"),
            (
                "version 2; wm.modal: capture();",
                "capture(before=2s, after=1s)",
            ),
            (
                "version 2; wm.modal: capture(before=2);",
                "capture(before=2s",
            ),
            ("version 2; has(app.categories, TextEditor);", "in quotes"),
            (
                "version 2; decision a: Bool { otherwise decide(\"\", inputs=[wm.class]); when wm.modal => true; }",
                "`otherwise` comes last",
            ),
            (
                "version 2; decision a: Bool = decide(\"\", model=x);",
                "not a parameter",
            ),
        ] {
            let found = errors(source).join("\n");
            assert!(found.contains(message), "{source}: {found}");
        }
        let deep = format!(
            "version 2; {}wm.modal{};",
            "not(".repeat(5000),
            ")".repeat(5000)
        );
        assert!(errors(&deep)[0].contains("too deeply"));
    }
}
