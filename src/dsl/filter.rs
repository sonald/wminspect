extern crate bincode as bc;
extern crate serde;
extern crate serde_json;

use crate::core::types::*;
use crate::core::wildcard::OptimizedWildcardMatcher;
use crate::{wm_error, wm_trace};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::convert::AsRef;

type FilterFunction = Box<dyn Fn(&Window) -> bool + Send + Sync>;

pub struct ActionFuncPair {
    pub action: Action,
    pub(crate) rule: FilterRule,
    pub func: FilterFunction,
}

impl std::fmt::Debug for ActionFuncPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActionFuncPair")
            .field("action", &self.action)
            .field("rule", &self.rule)
            .field("func", &"<function>")
            .finish()
    }
}

#[derive(Debug, Default)]
pub struct Filter {
    pub rules: Vec<ActionFuncPair>,
}

impl Filter {
    /// constructors
    pub fn new() -> Filter {
        Filter { rules: Vec::new() }
    }

    pub fn parse<S: AsRef<str>>(rule: S) -> Filter {
        let mut filter = Filter { rules: Vec::new() };

        let mut tokens = scan_tokens(rule);
        if let Some(top) = parse_rule(&mut tokens) {
            for item in top.into_iter() {
                wm_trace!("item: {:?}", item);
                let f = item.rule.gen_closure();
                filter.rules.push(ActionFuncPair {
                    action: item.action,
                    rule: item.rule,
                    func: f,
                });
            }
        }

        filter
    }

    pub fn apply_to(&self, w: &Window) -> bool {
        !self
            .rules
            .iter()
            .filter(|r| r.action == Action::FilterOut)
            .any(|r| !(r.func)(w))
    }

    /// Does a pin rule mark this window? Pinning never overrides filtering.
    pub fn pins(&self, w: &Window) -> bool {
        self.rules
            .iter()
            .any(|r| r.action == Action::Pin && (r.func)(w))
    }

    pub fn add_live_rule(&mut self, item: ActionFuncPair) {
        self.rules.push(item);
    }

    /// Clear all rules
    pub fn clear_rules(&mut self) {
        self.rules.clear();
    }

    /// Replace all rules with new ones
    pub fn replace_rules(&mut self, new_rules: Vec<ActionFuncPair>) {
        self.rules = new_rules;
    }

    /// Get rule count
    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    /// Get pinned window count from rules
    pub fn pinned_rule_count(&self) -> usize {
        self.rules
            .iter()
            .filter(|r| r.action == Action::Pin)
            .count()
    }

    /// Get filter rule count
    pub fn filter_rule_count(&self) -> usize {
        self.rules
            .iter()
            .filter(|r| r.action == Action::FilterOut)
            .count()
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone, Copy)]
pub enum Action {
    FilterOut,
    Pin,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Predicate {
    Id,
    Name,
    Attr(String), // String contains attr name (map_state or override_redirect)
    Geom(String), // String contains attr name (x,y,width,height)
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Matcher {
    IntegralValue(i16),
    BoolValue(bool),
    MapStateValue(MapState),
    Wildcard(String), // all string values are considered wildcard matcher
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, PartialOrd, Ord, Clone)]
pub enum Op {
    Eq,
    Neq,
    GT,
    LT,
    GE,
    LE,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum FilterRule {
    Adhoc,
    ClientsOnly,
    Single {
        pred: Predicate,
        op: Op,
        matcher: Matcher,
    },
    All(Vec<Box<FilterRule>>),
    Any(Vec<Box<FilterRule>>),
    Not(Box<FilterRule>),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FilterItem {
    pub action: Action,
    pub rule: FilterRule,
}

type BoxedRule = Box<FilterRule>;

pub fn wild_match(pat: &str, s: &str) -> bool {
    // non recursive algorithm
    fn mat2(pat: &[char], s: &[char]) -> bool {
        let (mut i, mut j) = (0, 0);
        let mut star = usize::MAX;
        let mut k = 0;
        while j < s.len() {
            if pat.get(i).unwrap_or(&'\0') == &'?' || pat.get(i).unwrap_or(&'\0') == &s[j] {
                i += 1;
                j += 1;
            } else if pat.get(i).unwrap_or(&'\0') == &'*' {
                star = i;
                k = j;
                i += 1;
            } else if pat.get(star).is_some() {
                k += 1;
                j = k;
                i = star + 1;
            } else {
                return false;
            }
        }

        while pat.get(i).unwrap_or(&'\0') == &'*' {
            i += 1;
        }
        i == pat.len()
    }

    #[allow(dead_code)]
    fn mat_star(pat: &[char], i: usize, s: &[char], mut j: usize) -> bool {
        while j <= s.len() {
            if mat(pat, i + 1, s, j) {
                return true;
            }
            j += 1;
        }

        false
    }

    #[allow(dead_code)]
    fn mat(pat: &[char], i: usize, s: &[char], j: usize) -> bool {
        if pat.len() == i || s.len() == j {
            return pat.len() == i && s.len() == j;
        }

        if pat[i] == '?' || pat[i] == s[j] {
            mat(pat, i + 1, s, j + 1)
        } else if pat[i] == '*' {
            mat_star(pat, i, s, j)
        } else {
            false
        }
    }

    if is_wild_string(pat) {
        //res = mat(&pat.chars().collect::<Vec<_>>(), 0, &s.chars().collect::<Vec<_>>(), 0);
        mat2(
            &pat.chars().collect::<Vec<_>>(),
            &s.chars().collect::<Vec<_>>(),
        )
    } else {
        s.contains(pat)
    }
}

fn is_wild_string(pattern: &str) -> bool {
    pattern.chars().any(|c| c == '?' || c == '*')
}

pub(crate) fn parse_id(id_str: &str) -> Option<u32> {
    let id_str = id_str.to_lowercase();
    match id_str.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => id_str.parse().ok(),
    }
}

impl Op {
    fn holds<T: PartialOrd>(&self, left: T, right: T) -> bool {
        match self {
            Op::Eq => left == right,
            Op::Neq => left != right,
            Op::GT => left > right,
            Op::LT => left < right,
            Op::GE => left >= right,
            Op::LE => left <= right,
        }
    }

    fn is_equality(&self) -> bool {
        matches!(self, Op::Eq | Op::Neq)
    }
}

fn geometry_field(w: &Window, field: &str) -> i32 {
    match field {
        "x" => w.geom.x.into(),
        "y" => w.geom.y.into(),
        "width" => w.geom.width.into(),
        _ => w.geom.height.into(),
    }
}

impl FilterRule {
    pub(crate) fn gen_closure(&self) -> FilterFunction {
        use self::FilterRule::*;
        match self {
            &Adhoc => Box::new(|_w| true),
            &ClientsOnly => FilterRule::clients_only_gen_closure(),
            Single { pred, op, matcher } => FilterRule::single_gen_closure(pred, op, matcher),
            All(rules) => FilterRule::all_gen_closure(rules),
            Any(rules) => FilterRule::any_gen_closure(rules),
            Not(rule) => FilterRule::not_gen_closure(rule),
        }
    }

    /// TODO: clients info can only be retreived from wm context
    fn clients_only_gen_closure() -> FilterFunction {
        Box::new(|w| !w.attrs.override_redirect && w.attrs.map_state != MapState::Unmapped)
    }

    fn any_gen_closure(rules: &Vec<BoxedRule>) -> FilterFunction {
        let mut closures = Vec::new();
        for r in rules {
            closures.push(r.gen_closure())
        }

        Box::new(move |w| {
            for f in &closures {
                if f(w) {
                    return true;
                }
            }

            false
        })
    }

    fn not_gen_closure(rule: &BoxedRule) -> FilterFunction {
        let f = rule.gen_closure();
        Box::new(move |w| !f(w))
    }

    fn all_gen_closure(rules: &Vec<BoxedRule>) -> FilterFunction {
        let mut closures = Vec::new();
        for r in rules {
            closures.push(r.gen_closure())
        }

        Box::new(move |w| {
            for f in &closures {
                if !f(w) {
                    return false;
                }
            }

            true
        })
    }

    /// Whether it looks at window titles, which are names here.
    pub(crate) fn reads_names(&self) -> bool {
        match self {
            FilterRule::Adhoc | FilterRule::ClientsOnly => false,
            FilterRule::Single { pred, .. } => *pred == Predicate::Name,
            FilterRule::All(rules) | FilterRule::Any(rules) => {
                rules.iter().any(|rule| rule.reads_names())
            }
            FilterRule::Not(rule) => rule.reads_names(),
        }
    }

    /// Check combinations the types cannot rule out. Sheets are checked when they are
    /// decoded, so nothing the user writes can reach a closure that has no meaning.
    pub(crate) fn validate(&self) -> Result<(), String> {
        let (pred, op, matcher) = match self {
            FilterRule::Adhoc | FilterRule::ClientsOnly => return Ok(()),
            FilterRule::All(rules) | FilterRule::Any(rules) => {
                return rules.iter().try_for_each(|rule| rule.validate());
            }
            FilterRule::Not(rule) => return rule.validate(),
            FilterRule::Single { pred, op, matcher } => (pred, op, matcher),
        };

        let (name, needs_equality) = match (pred, matcher) {
            (Predicate::Name, _) => ("name", true),
            (Predicate::Id, Matcher::Wildcard(id)) => {
                if !is_wild_string(id) && parse_id(id).is_none() {
                    return Err(format!(
                        "invalid window id {id:?}; expected decimal, 0x-hexadecimal, or wildcards"
                    ));
                }
                ("id wildcards", is_wild_string(id))
            }
            (Predicate::Id, Matcher::IntegralValue(_)) => ("id", false),
            (Predicate::Attr(attr), Matcher::MapStateValue(_)) if attr == "map_state" => {
                ("attrs.map_state", true)
            }
            (Predicate::Attr(attr), Matcher::BoolValue(_)) if attr == "override_redirect" => {
                ("attrs.override_redirect", true)
            }
            (Predicate::Geom(field), Matcher::IntegralValue(_) | Matcher::Wildcard(_))
                if ["x", "y", "width", "height"].contains(&field.as_str()) =>
            {
                (
                    "geometry wildcards",
                    matches!(matcher, Matcher::Wildcard(_)),
                )
            }
            _ => return Err(format!("{pred:?} cannot be compared with {matcher:?}")),
        };
        if needs_equality && !op.is_equality() {
            return Err(format!("{name} can only be compared with = or <>"));
        }
        Ok(())
    }

    fn single_gen_closure(pred: &Predicate, op: &Op, matcher: &Matcher) -> FilterFunction {
        let op = op.clone();
        let wildcard = |op: Op, pattern: String, text: fn(&Window) -> String| -> FilterFunction {
            Box::new(move |w| {
                OptimizedWildcardMatcher::match_pattern(&pattern, &text(w)) == (op == Op::Eq)
            })
        };

        match (pred, matcher.clone()) {
            (Predicate::Name, Matcher::Wildcard(pattern)) => {
                wildcard(op, pattern, |w| w.name.clone())
            }
            (Predicate::Name, Matcher::IntegralValue(i)) => {
                let name = i.to_string();
                Box::new(move |w| op.holds(w.name.as_str(), name.as_str()))
            }
            (Predicate::Id, Matcher::Wildcard(id)) if is_wild_string(&id) => {
                wildcard(op, id.to_lowercase(), |w| format!("0x{:x}", w.id))
            }
            (Predicate::Id, Matcher::Wildcard(id)) => {
                let id = parse_id(&id);
                Box::new(move |w| id.is_some_and(|id| op.holds(w.id, id)))
            }
            (Predicate::Id, Matcher::IntegralValue(i)) => {
                Box::new(move |w| op.holds(i64::from(w.id), i64::from(i)))
            }
            (Predicate::Attr(_), Matcher::MapStateValue(state)) => {
                Box::new(move |w| (w.attrs.map_state == state) == (op == Op::Eq))
            }
            (Predicate::Attr(_), Matcher::BoolValue(value)) => {
                Box::new(move |w| (w.attrs.override_redirect == value) == (op == Op::Eq))
            }
            (Predicate::Geom(field), Matcher::IntegralValue(i)) => {
                let field = field.clone();
                Box::new(move |w| op.holds(geometry_field(w, &field), i.into()))
            }
            (Predicate::Geom(field), Matcher::Wildcard(pattern)) => {
                let field = field.clone();
                Box::new(move |w| {
                    let value = geometry_field(w, &field).to_string();
                    OptimizedWildcardMatcher::match_pattern(&pattern, &value) == (op == Op::Eq)
                })
            }
            // `validate` rejects everything else.
            (pred, matcher) => {
                wm_error!("unsupported comparison: {pred:?} {op:?} {matcher:?}");
                Box::new(|_w| false)
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Token {
    OP(Op),
    StrLit(String), // ID or VALUE
    ACTION(Action),
    ANY,
    ALL,
    NOT,
    LBRACE,
    RBRACE,
    COMMA,
    COLON,
    SEMICOLON,
    DOT,
    /// Text the scanner could not read, with the reason.
    INVALID(String),
    EOT, // special
}

use std::collections::VecDeque;
pub(crate) type Tokens = VecDeque<Token>;
pub type ParseDiagnostics = Vec<String>;

fn push_diag<S: Into<String>>(diagnostics: &mut ParseDiagnostics, message: S) {
    diagnostics.push(message.into());
}

fn pop_token(
    tokens: &mut Tokens,
    diagnostics: &mut ParseDiagnostics,
    expected: &str,
) -> Option<Token> {
    match tokens.pop_front() {
        Some(token) => Some(token),
        None => {
            push_diag(
                diagnostics,
                format!("expected {expected}, found end of input"),
            );
            None
        }
    }
}

/// Like `pop_token`, with names folded to lower case.
fn pop_word(
    tokens: &mut Tokens,
    diagnostics: &mut ParseDiagnostics,
    expected: &str,
) -> Option<Token> {
    Some(match pop_token(tokens, diagnostics, expected)? {
        Token::StrLit(word) => Token::StrLit(word.to_lowercase()),
        other => other,
    })
}

fn peek_token(tokens: &Tokens) -> Option<&Token> {
    tokens.front()
}

fn expect_token(tokens: &mut Tokens, expected: Token, diagnostics: &mut ParseDiagnostics) -> bool {
    match tokens.front() {
        Some(token) if *token == expected => {
            tokens.pop_front();
            true
        }
        Some(token) => {
            push_diag(
                diagnostics,
                format!("expected {:?}, found {:?}", expected, token),
            );
            false
        }
        None => {
            push_diag(
                diagnostics,
                format!("expected {:?}, found end of input", expected),
            );
            false
        }
    }
}

fn parse_bool_value(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

fn parse_map_state_value(value: &str) -> Option<MapState> {
    match value.to_ascii_lowercase().as_str() {
        "viewable" => Some(MapState::Viewable),
        "unmapped" => Some(MapState::Unmapped),
        "unviewable" => Some(MapState::Unviewable),
        _ => None,
    }
}

fn parse_matcher(
    pred: &Predicate,
    raw_value: &str,
    diagnostics: &mut ParseDiagnostics,
) -> Option<Matcher> {
    match pred {
        Predicate::Id => Some(Matcher::Wildcard(raw_value.to_string())),
        Predicate::Name => Some(Matcher::Wildcard(raw_value.to_string())),
        Predicate::Attr(attr) if attr == "override_redirect" => parse_bool_value(raw_value)
            .map(Matcher::BoolValue)
            .or_else(|| {
                push_diag(
                    diagnostics,
                    format!(
                        "invalid override_redirect value {:?}; expected true, false, 1, or 0",
                        raw_value
                    ),
                );
                None
            }),
        Predicate::Attr(attr) if attr == "map_state" => parse_map_state_value(raw_value)
            .map(Matcher::MapStateValue)
            .or_else(|| {
                push_diag(
                    diagnostics,
                    format!(
                        "invalid map_state value {:?}; expected viewable, unmapped, or unviewable",
                        raw_value
                    ),
                );
                None
            }),
        Predicate::Attr(attr) => {
            push_diag(
                diagnostics,
                format!("unsupported attribute predicate {:?}", attr),
            );
            None
        }
        Predicate::Geom(_) => raw_value
            .parse::<i16>()
            .map(Matcher::IntegralValue)
            .ok()
            .or_else(|| {
                push_diag(
                    diagnostics,
                    format!(
                        "invalid geometry value {:?}; expected an integer from {} to {}",
                        raw_value,
                        i16::MIN,
                        i16::MAX
                    ),
                );
                None
            }),
    }
}

/// parse `Tokens` into FilterItem list
pub fn parse_rule(tokens: &mut Tokens) -> Option<Vec<FilterItem>> {
    match parse_rule_with_diagnostics(tokens) {
        Ok(items) => Some(items),
        Err(errors) => {
            for error in errors {
                wm_error!("{}", error);
            }
            None
        }
    }
}

pub fn parse_rule_with_diagnostics(
    tokens: &mut Tokens,
) -> Result<Vec<FilterItem>, ParseDiagnostics> {
    use self::Token::*;

    let mut diagnostics = Vec::new();
    let mut items = Vec::new();

    loop {
        match peek_token(tokens) {
            Some(EOT) => {
                tokens.pop_front();
                break;
            }
            None => break,
            _ => {}
        }

        let Some(item) = parse_item(tokens, &mut diagnostics) else {
            return Err(diagnostics);
        };
        items.push(item);

        match peek_token(tokens) {
            Some(SEMICOLON) | Some(COMMA) => {
                tokens.pop_front();
            }
            Some(EOT) => {
                tokens.pop_front();
                break;
            }
            Some(token) => {
                push_diag(
                    &mut diagnostics,
                    format!("expected rule separator or end of input, found {:?}", token),
                );
                return Err(diagnostics);
            }
            None => break,
        }
    }

    Ok(items)
}

pub fn parse_rule_text_with_diagnostics<S: AsRef<str>>(
    rule: S,
) -> Result<Vec<FilterItem>, ParseDiagnostics> {
    let mut tokens = scan_tokens(rule);
    parse_rule_with_diagnostics(&mut tokens)
}

fn parse_item(tokens: &mut Tokens, diagnostics: &mut ParseDiagnostics) -> Option<FilterItem> {
    use self::Token::*;

    let mut action = Action::FilterOut;

    if matches!(peek_token(tokens), Some(EOT) | None) {
        return None;
    }

    let cond = parse_cond(tokens, diagnostics)?;

    if matches!(peek_token(tokens), Some(COLON)) {
        tokens.pop_front();
        match pop_token(tokens, diagnostics, "action")? {
            ACTION(act) => action = act,
            token => {
                push_diag(
                    diagnostics,
                    format!("expected action after ':', found {:?}", token),
                );
                return None;
            }
        }
    }

    Some(FilterItem { action, rule: cond })
}

fn parse_predicate(
    first: String,
    tokens: &mut Tokens,
    diagnostics: &mut ParseDiagnostics,
) -> Option<Predicate> {
    use self::Token::*;

    match first.to_lowercase().as_str() {
        "attrs" => {
            if !expect_token(tokens, DOT, diagnostics) {
                return None;
            }
            match pop_word(tokens, diagnostics, "attribute name")? {
                StrLit(name) if name == "map_state" || name == "override_redirect" => {
                    Some(Predicate::Attr(name))
                }
                StrLit(name) => {
                    push_diag(diagnostics, format!("wrong attr token: {:?}", name));
                    None
                }
                token => {
                    push_diag(diagnostics, format!("wrong token: {:?}", token));
                    None
                }
            }
        }
        "geom" => {
            if !expect_token(tokens, DOT, diagnostics) {
                return None;
            }
            match pop_word(tokens, diagnostics, "geometry field")? {
                StrLit(name)
                    if name == "x" || name == "y" || name == "width" || name == "height" =>
                {
                    Some(Predicate::Geom(name))
                }
                StrLit(name) => {
                    push_diag(diagnostics, format!("wrong geometry token: {:?}", name));
                    None
                }
                token => {
                    push_diag(diagnostics, format!("wrong token: {:?}", token));
                    None
                }
            }
        }
        "id" => Some(Predicate::Id),
        "name" => Some(Predicate::Name),
        other => {
            push_diag(diagnostics, format!("wrong token: {:?}", other));
            None
        }
    }
}

fn parse_cond(tokens: &mut Tokens, diagnostics: &mut ParseDiagnostics) -> Option<FilterRule> {
    use self::Token::*;

    let tk = pop_token(tokens, diagnostics, "condition")?;
    match tk {
        StrLit(s) => {
            if s.eq_ignore_ascii_case("clients") {
                return Some(FilterRule::ClientsOnly);
            }

            let pred = parse_predicate(s, tokens, diagnostics)?;
            let op = match pop_token(tokens, diagnostics, "operator")? {
                OP(op) => op,
                token => {
                    push_diag(
                        diagnostics,
                        format!("wrong rule: expected operator, found {:?}", token),
                    );
                    return None;
                }
            };

            let raw_value = match pop_token(tokens, diagnostics, "value")? {
                StrLit(value) => value,
                INVALID(reason) => {
                    push_diag(diagnostics, reason);
                    return None;
                }
                token => {
                    push_diag(
                        diagnostics,
                        format!("wrong rule: expected value, found {:?}", token),
                    );
                    return None;
                }
            };

            let matcher = parse_matcher(&pred, &raw_value, diagnostics)?;
            let rule = FilterRule::Single { pred, op, matcher };
            if let Err(reason) = rule.validate() {
                push_diag(diagnostics, reason);
                return None;
            }
            Some(rule)
        }

        ANY | ALL => {
            if !expect_token(tokens, LBRACE, diagnostics) {
                return None;
            }

            let mut rules = Vec::new();
            loop {
                if matches!(peek_token(tokens), Some(RBRACE) | Some(EOT) | None) && rules.is_empty()
                {
                    push_diag(diagnostics, "expected condition inside logical group");
                    return None;
                }

                let cond = parse_cond(tokens, diagnostics)?;
                rules.push(Box::new(cond));

                match peek_token(tokens) {
                    Some(COMMA) => {
                        tokens.pop_front();
                        if matches!(peek_token(tokens), Some(RBRACE)) {
                            push_diag(diagnostics, "expected condition after ','");
                            return None;
                        }
                    }
                    Some(RBRACE) => {
                        tokens.pop_front();
                        break;
                    }
                    Some(token) => {
                        push_diag(
                            diagnostics,
                            format!("expected ',' or ')', found {:?}", token),
                        );
                        return None;
                    }
                    None => {
                        push_diag(diagnostics, "expected ')' to close logical group");
                        return None;
                    }
                }
            }

            if tk == ANY {
                Some(FilterRule::Any(rules))
            } else {
                Some(FilterRule::All(rules))
            }
        }

        NOT => {
            if !expect_token(tokens, LBRACE, diagnostics) {
                return None;
            }

            let cond = parse_cond(tokens, diagnostics)?;
            match pop_token(tokens, diagnostics, "')'")? {
                RBRACE => Some(FilterRule::Not(Box::new(cond))),
                COMMA => {
                    push_diag(diagnostics, "not rule accepts only one condition");
                    None
                }
                token => {
                    push_diag(
                        diagnostics,
                        format!("expected ')' after not(...) condition, found {:?}", token),
                    );
                    None
                }
            }
        }
        _ => {
            push_diag(diagnostics, format!("wrong match: [{:?}]", tk));
            None
        }
    }
}

pub fn scan_tokens<S: AsRef<str>>(rule: S) -> Tokens {
    use self::Token::*;
    macro_rules! append_tok {
        ($tokens:tt, $tk:expr) => {{
            $tokens.push_back($tk);
        }};
    }

    let mut tokens = Tokens::new();
    let mut chars = rule.as_ref().chars().peekable();
    let metas: HashSet<_> = ['.', ',', ';', ':', '(', ')', '<', '>', '=']
        .iter()
        .cloned()
        .collect();
    let mut need_act = false;

    while let Some(ch) = chars.next() {
        match ch {
            '=' => {
                append_tok!(tokens, OP(Op::Eq));
            }

            '>' => {
                let op = if chars.next_if_eq(&'=').is_some() {
                    Op::GE
                } else {
                    Op::GT
                };
                append_tok!(tokens, OP(op));
            }

            '<' => {
                let op = if chars.next_if_eq(&'=').is_some() {
                    Op::LE
                } else if chars.next_if_eq(&'>').is_some() {
                    Op::Neq
                } else {
                    Op::LT
                };
                append_tok!(tokens, OP(op));
            }

            '.' => {
                append_tok!(tokens, DOT);
            }
            ',' => {
                append_tok!(tokens, COMMA);
            }
            ';' => {
                append_tok!(tokens, SEMICOLON);
                need_act = false;
            }
            ':' => {
                append_tok!(tokens, COLON);
                need_act = true;
            }
            '(' => {
                append_tok!(tokens, LBRACE);
            }
            ')' => {
                append_tok!(tokens, RBRACE);
            }

            _ if ch.is_whitespace() => {}

            '#' => {
                // Skip comment until end of line
                loop {
                    match chars.peek() {
                        Some('\n') | None => break,
                        _ => {
                            chars.next();
                        }
                    }
                }
            }

            '\'' | '"' => {
                // Quoted text is always a value. A backslash protects a quote or itself.
                let mut s = String::new();
                let mut closed = false;
                while let Some(next) = chars.next() {
                    if next == ch {
                        closed = true;
                        break;
                    }
                    if next == '\\'
                        && let Some(escaped) = chars.next_if(|c| matches!(c, '\'' | '"' | '\\'))
                    {
                        s.push(escaped);
                        continue;
                    }
                    s.push(next);
                }
                if closed {
                    append_tok!(tokens, StrLit(s.trim().to_string()));
                } else {
                    append_tok!(tokens, INVALID(format!("unterminated string: {ch}{s}")));
                }
            }

            _ => {
                let mut s = String::from(ch);
                while let Some(&next) = chars.peek() {
                    let starts_comment = next == '#' && s.ends_with(char::is_whitespace);
                    if metas.contains(&next) || starts_comment {
                        break;
                    }
                    s.push(next);
                    chars.next();
                }

                let word = s.trim();
                match word.to_lowercase().as_str() {
                    "all" => append_tok!(tokens, ALL),
                    "any" => append_tok!(tokens, ANY),
                    "not" => append_tok!(tokens, NOT),
                    "pin" if need_act => {
                        append_tok!(tokens, ACTION(Action::Pin));
                        need_act = false;
                    }
                    "filter" if need_act => {
                        append_tok!(tokens, ACTION(Action::FilterOut));
                        need_act = false;
                    }
                    _ => append_tok!(tokens, StrLit(word.to_string())),
                }
            }
        }
    }

    append_tok!(tokens, EOT);
    tokens
}

pub fn filter_grammar() -> &'static str {
    "grammar:
    top -> ( item ( ';' item )* )?
    item -> cond ( ':' action)? 
        | 'clients'
    cond -> pred op VAL
        | ANY '(' cond (',' cond )* ')'
        | ALL '(' cond (',' cond )* ')'
        | NOT '(' cond ')'
        | 'clients'
    pred -> ID ('.' ID)*
    op -> '=' | '>' | '<' | '>=' | '<=' | '<>'
    action -> 'filter' | 'pin'
    ID -> STRING_LIT
    VAL -> STRING_LIT
    
pred could be:
    attrs.(map_state|override_redirect)
    geom.(x|y|width|height)
    id
    name
"
}

#[cfg(test)]
mod more_tests {
    use super::*;
    use pretty_assertions::assert_eq; // For better assertion messages

    #[test]
    fn test_scan_tokens_edge_cases() {
        let tokens = scan_tokens("all(name = 'example', id = 0x123);");
        assert_eq!(tokens.len(), 12);
    }

    #[test]
    fn test_parser_ast_equality() {
        let mut tokens = scan_tokens("name = example;");
        let parsed1 = parse_rule(&mut tokens);
        let serialized = serde_json::to_string(&parsed1).unwrap();
        let deserialized: Vec<FilterItem> = serde_json::from_str(&serialized).unwrap();
        assert_eq!(parsed1, Some(deserialized));
    }

    #[test]
    fn test_wildcard_matching() {
        assert!(wild_match("exa?ple", "example"));
        assert!(!wild_match("exa?ple", "samples"));
    }

    #[test]
    fn test_serde_round_trip() {
        let item = FilterItem {
            action: Action::Pin,
            rule: FilterRule::ClientsOnly,
        };
        let serialized = serde_json::to_string(&item).unwrap();
        let deserialized: FilterItem = serde_json::from_str(&serialized).unwrap();
        assert_eq!(item, deserialized);
    }
}

#[cfg(test)]
mod tests {
    use super::Token::*;
    use super::*;

    macro_rules! append_tok {
        ($tokens:expr, $tk:expr) => {
            $tokens.push_back($tk);
        };
    }

    #[test]
    fn test_parse_rule() {
        let mut tokens = Tokens::new();
        append_tok!(tokens, StrLit("name".to_string()));
        append_tok!(tokens, OP(Op::Eq));
        append_tok!(tokens, StrLit("dde-osd".to_string()));
        append_tok!(tokens, EOT);

        let rule = parse_rule(&mut tokens);
        println!("{:?}", rule);
        assert!(rule.is_some());
    }

    #[test]
    fn test_parse_rule2() {
        let mut tokens = Tokens::new();
        append_tok!(tokens, StrLit("name".to_string()));
        append_tok!(tokens, OP(Op::Eq));
        append_tok!(tokens, StrLit("dde-osd".to_string()));
        append_tok!(tokens, COLON);
        append_tok!(tokens, ACTION(Action::Pin));

        append_tok!(tokens, COMMA);

        append_tok!(tokens, StrLit("id".to_string()));
        append_tok!(tokens, OP(Op::Eq));
        append_tok!(tokens, StrLit("0x8a000??".to_string()));
        append_tok!(tokens, EOT);

        let rule = parse_rule(&mut tokens);
        println!("{:?}", rule);
        assert!(rule.is_some());
        assert_eq!(rule.unwrap().len(), 2);
    }

    #[test]
    fn test_parse_rule3() {
        let mut tokens = Tokens::new();
        append_tok!(tokens, StrLit("attrs".to_string()));
        append_tok!(tokens, DOT);
        append_tok!(tokens, StrLit("map_state".to_string()));
        append_tok!(tokens, OP(Op::Eq));
        append_tok!(tokens, StrLit("Viewable".to_string()));
        append_tok!(tokens, COLON);
        append_tok!(tokens, ACTION(Action::Pin));

        append_tok!(tokens, COMMA);

        append_tok!(tokens, StrLit("id".to_string()));
        append_tok!(tokens, OP(Op::Eq));
        append_tok!(tokens, StrLit("0x8a000??".to_string()));
        append_tok!(tokens, EOT);

        let rule = parse_rule(&mut tokens);
        println!("{:?}", rule);
        assert!(rule.is_some());
        assert_eq!(rule.unwrap().len(), 2);
    }

    #[test]
    fn test_parse_rule4() {
        let mut tokens = Tokens::new();
        append_tok!(tokens, ALL);
        append_tok!(tokens, LBRACE);
        append_tok!(tokens, StrLit("attrs".to_string()));
        append_tok!(tokens, DOT);
        append_tok!(tokens, StrLit("map_state".to_string()));
        append_tok!(tokens, OP(Op::Eq));
        append_tok!(tokens, StrLit("Viewable".to_string()));
        append_tok!(tokens, COMMA);
        append_tok!(tokens, StrLit("geom".to_string()));
        append_tok!(tokens, DOT);
        append_tok!(tokens, StrLit("width".to_string()));
        append_tok!(tokens, OP(Op::GE));
        append_tok!(tokens, StrLit("400".to_string()));
        append_tok!(tokens, RBRACE);
        append_tok!(tokens, COLON);
        append_tok!(tokens, ACTION(Action::Pin));

        append_tok!(tokens, COMMA);

        append_tok!(tokens, StrLit("id".to_string()));
        append_tok!(tokens, OP(Op::Eq));
        append_tok!(tokens, StrLit("0x8a000??".to_string()));
        append_tok!(tokens, EOT);

        let rule = parse_rule(&mut tokens);
        println!("{:?}", rule);
        assert!(rule.is_some());
        assert_eq!(rule.unwrap().len(), 2);
    }

    #[test]
    fn test_scan_tokens1() {
        let tokens = scan_tokens("not(attrs.map_state = Viewable): pin;");
        println!("{:?}", tokens);
        assert_eq!(tokens.len(), 12);
    }

    #[test]
    fn test_scan_tokens2() {
        let tokens = scan_tokens("not(geom.x > 2, geom.width < 500): filter;");
        println!("{:?}", tokens);
        assert_eq!(tokens.len(), 18);
    }

    #[test]
    fn test_scan_tokens3() {
        let tokens = scan_tokens("any(name =dde?osd, all(geom.x > 2, geom.width < 500));");
        println!("{:?}", tokens);
        assert_eq!(tokens.len(), 23);
    }

    #[test]
    fn test_scan_tokens4() {
        let tokens = scan_tokens("not(name =dde?osd): pin; attrs.map_state=Viewable;");
        println!("{:?}", tokens);
        assert_eq!(tokens.len(), 16);
    }

    #[test]
    fn test_scan_tokens5() {
        // compound string literal
        let tokens = scan_tokens("any(name = 'inside, this', name = \"name ; any\"): pin");
        println!("{:?}", tokens);
        assert_eq!(tokens.len(), 13);
    }

    #[test]
    fn test_parse_flow() {
        let mut tokens = scan_tokens("any(name =dde?osd*, all(geom.x > 2, geom.width < 500));");
        println!("tokens: {:?}", tokens);
        assert_eq!(tokens.len(), 23);

        let rule = parse_rule(&mut tokens);
        println!("rule: {:?}", rule);
        assert!(rule.is_some());
        assert_eq!(rule.unwrap().len(), 1);
    }

    #[test]
    fn test_wild_match() {
        assert!(is_wild_string("dde*"));
        assert!(is_wild_string("*"));
        assert!(is_wild_string("dde?desktop"));
        assert!(!is_wild_string("dde-desktop"));

        assert!(wild_match("dd?", "dde"));
        assert!(wild_match("dd*", "dde"));
        assert!(wild_match("dde*", "dde-osd"));
        assert!(wild_match("dde*osd", "dde-osd"));
        assert!(wild_match("dde*-osd", "dde-osd"));
        assert!(wild_match("dd*?osd", "dde-osd"));
        assert!(wild_match("dd*?", "dde-osd"));
        assert!(wild_match("dd?*", "dde-osd"));
        assert!(wild_match("*dde*", "dde-osd"));
        assert!(wild_match("*dde*", "dde-desktop"));
        assert!(wild_match("*?", "dde-osd"));
        assert!(wild_match("?*", "dde-osd"));
        assert!(wild_match("*", "dde-osd"));
        assert!(wild_match("?*d", "dde-osd"));
        assert!(wild_match("*d", "dde-osd"));
        assert!(wild_match("???*sd", "dde-osd"));
        assert!(wild_match("??*-*", "deepin-wm-switcher"));
        assert!(!wild_match("??*-*-??", "deepin-wm-switcher"));
        assert!(wild_match("??*-wm-*", "deepin-wm-switcher"));

        assert!(!wild_match(
            "*dde*",
            "ClutterActor: Clutter Reference Manual"
        ));
    }

    #[test]
    fn test_whole() {
        use super::super::sheets::SheetFormat;
        let mut filter = Filter::new();
        filter
            .extend_with("name = dde*;", SheetFormat::Plain)
            .unwrap();
        assert_eq!(filter.rules.len(), 1);
    }

    #[test]
    fn test_store1() {
        let act = Action::FilterOut;
        let serialized = serde_json::to_string(&act).unwrap();
        println!("serialized = {}", serialized);
        let act2 = serde_json::from_str::<Action>(&serialized).unwrap();
        assert_eq!(act, act2);

        let act = Action::Pin;
        let serialized = serde_json::to_string(&act).unwrap();
        println!("serialized = {}", serialized);
        let act2 = serde_json::from_str::<Action>(&serialized).unwrap();
        assert_eq!(act, act2);

        let mut tokens = scan_tokens("all(name = dde*, geom.x > 100);");
        if let Some(top) = parse_rule(&mut tokens) {
            let serialized = serde_json::to_string(&top).unwrap();
            println!("serialized = {}", serialized);
        }
    }

    #[test]
    fn test_store2() {
        let mut tokens = scan_tokens("name = dde*;");
        if let Some(top) = parse_rule(&mut tokens) {
            let serialized = serde_json::to_string(&top).unwrap();
            println!("serialized = {}", serialized);

            //let json = &mut serde_json::de::Deserializer::from_slice(serialized.as_bytes());
            //let mut format = Deserializer::erase(json);
            //let top2: Vec<FilterItem> = deserialize(&mut format).unwrap();

            let act2 = serde_json::from_str::<Vec<FilterItem>>(&serialized).unwrap();
            println!("deserialized = {:?}", act2);
            assert_eq!(top, act2);
        }
    }

    #[test]
    fn test_store3() {
        let r = r#"
        any(all(geom.x > 0, geom.y > 0), 
            all(name = dde*, geom.x > 100)): filter;
        not(attr.map_state == unmapped)
        "#;
        let mut tokens = scan_tokens(r);
        if let Some(top) = parse_rule(&mut tokens) {
            let serialized = serde_json::to_string(&top).unwrap();
            println!("serialized = {}", serialized);

            let act2 = serde_json::from_str::<Vec<FilterItem>>(&serialized).unwrap();
            println!("deserialized = {:?}", act2);
            assert_eq!(top, act2);
        }
    }
}
