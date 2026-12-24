//! Three-valued logic. An unknown remembers why it is unknown, what it can still turn out to
//! be, and what to ask in order to find out.

use std::fmt::{self, Display};

use super::{ProviderError, RequestId, State};
use crate::core::facts::{Reason, Value};
use crate::dsl::v2::check::{NodeId, Ref};

#[derive(Debug, Clone, PartialEq)]
pub enum Truth {
    True,
    False,
    Unknown(Unknown),
}

/// The first steps towards finding out more. `Done` where that much is known already.
#[derive(Debug, Clone, PartialEq)]
pub struct Unknown {
    /// That it holds.
    pub to_hold: Next,
    /// That it fails.
    pub to_fail: Next,
    /// That it does not hold: it fails, or it is about something the window does not have.
    pub to_not_hold: Next,
    /// That it does not fail.
    pub to_not_fail: Next,
    /// In the order they were met.
    pub causes: Vec<Cause>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cause {
    pub what: Ref,
    pub why: Why,
}

/// Why something has no value.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    Missing(Reason),
    Failed(ProviderError),
    Pending(RequestId),
    /// Not asked so far. These decisions would have to be asked to find out.
    Idle(Vec<NodeId>),
    /// There may be one, but not without the answers that nothing backs. See `Next::Doubt`.
    Doubt(Option<Step>),
}

impl Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Why::Missing(reason) => write!(f, "{reason}"),
            Why::Failed(error) => write!(f, "failed: {error}"),
            Why::Pending(request) => write!(f, "pending (request {request})"),
            Why::Idle(_) => f.write_str("not asked"),
            Why::Doubt(_) => write!(f, "{}", Reason::Undecided),
        }
    }
}

impl State {
    pub fn of(result: &Result<Value, Why>) -> State {
        match result {
            Ok(value) => State::Ready(value.clone()),
            Err(Why::Missing(reason)) => State::Unknown(reason.clone()),
            Err(Why::Failed(error)) => State::Failed(error.clone()),
            Err(Why::Pending(request)) => State::Pending(*request),
            Err(Why::Idle(_)) => State::Idle,
            Err(Why::Doubt(_)) => State::Unknown(Reason::Undecided),
        }
    }

    /// The other way round. If nobody has asked, these decisions would have to be.
    pub fn result(self, wants: Vec<NodeId>) -> Result<Value, Why> {
        Err(match self {
            State::Ready(value) => return Ok(value),
            State::Unknown(reason) => Why::Missing(reason),
            State::Failed(error) => Why::Failed(error),
            State::Pending(request) => Why::Pending(request),
            State::Idle => Why::Idle(wants),
        })
    }
}

/// What there is to do about something that is open.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Wait(RequestId),
    /// Ask these decisions.
    Ask(Vec<NodeId>),
}

impl From<Step> for Why {
    fn from(step: Step) -> Self {
        match step {
            Step::Wait(request) => Why::Pending(request),
            Step::Ask(wants) => Why::Idle(wants),
        }
    }
}

/// How to find something out.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    /// It is known.
    Done,
    /// This comes first, and may tell.
    Open(Step),
    /// It depends on answers that nothing backs, so nothing will tell as long as those do not
    /// count. This step, if there is one, may show that it is out of the question with any
    /// other answers, too.
    Doubt(Option<Step>),
    /// It is out of the question.
    Stuck,
}

impl Next {
    pub fn of(why: &Why) -> Next {
        match why {
            Why::Missing(_) | Why::Failed(_) => Next::Stuck,
            Why::Pending(request) => Next::Open(Step::Wait(*request)),
            Why::Idle(wants) => Next::Open(Step::Ask(wants.clone())),
            Why::Doubt(step) => Next::Doubt(step.clone()),
        }
    }

    /// Whether answers can still tell.
    pub fn is_open(&self) -> bool {
        matches!(self, Next::Open(_))
    }

    /// The decisions to ask, if that is what comes first.
    pub fn wants(&self) -> &[NodeId] {
        match self {
            Next::Open(Step::Ask(wants)) => wants,
            _ => &[],
        }
    }

    /// Both have to be found out, this one first. It is out of the question if one of them is.
    pub fn and(&self, other: &Next) -> Next {
        use Next::*;
        match (self, other) {
            (Stuck, _) | (_, Stuck) => Stuck,
            (Done, other) | (other, Done) => other.clone(),
            (Open(step), Open(_)) => Open(step.clone()),
            (Open(step) | Doubt(Some(step)), _) => Doubt(Some(step.clone())),
            (Doubt(None), Open(step)) => Doubt(Some(step.clone())),
            (Doubt(None), Doubt(step)) => Doubt(step.clone()),
        }
    }

    /// One of them is enough, this one if possible. It is out of the question if both are.
    pub fn or(&self, other: &Next) -> Next {
        use Next::*;
        match (self, other) {
            (Done, _) | (_, Done) => Done,
            (Stuck, other) | (other, Stuck) => other.clone(),
            (Open(step), _) | (Doubt(_), Open(step)) => Open(step.clone()),
            (Doubt(step), Doubt(Some(_))) => Doubt(step.clone()),
            (Doubt(_), Doubt(None)) => Doubt(None),
        }
    }
}

impl Unknown {
    /// It holds or fails, and this is how to find out.
    fn open(next: Next) -> Self {
        Self {
            to_hold: next.clone(),
            to_fail: next.clone(),
            to_not_hold: next.clone(),
            to_not_fail: next,
            causes: Vec::new(),
        }
    }

    /// Whether it holds for some of what is not known to be.
    pub fn may_hold(&self) -> bool {
        self.to_not_hold != Next::Done
    }

    /// Whether answers can still settle it.
    pub fn can_change(&self) -> bool {
        self.to_tell().is_open()
    }

    /// How to find out whether it holds or fails.
    pub fn to_tell(&self) -> Next {
        self.to_hold.or(&self.to_fail)
    }

    /// What a recording fails to tell, if that is what stands in the way.
    pub fn lost(&self) -> Option<&Reason> {
        self.causes.iter().find_map(|cause| match &cause.why {
            Why::Missing(reason) if reason.is_lost() => Some(reason),
            _ => None,
        })
    }

    fn negate(self) -> Self {
        Self {
            to_hold: self.to_fail,
            to_fail: self.to_hold,
            to_not_hold: self.to_not_fail,
            to_not_fail: self.to_not_hold,
            causes: self.causes,
        }
    }

    /// Both of them have to hold, but one that fails is enough.
    fn and(mut self, mut other: Self) -> Self {
        self.causes.append(&mut other.causes);
        Self {
            to_hold: self.to_hold.and(&other.to_hold),
            to_fail: self.to_fail.or(&other.to_fail),
            to_not_hold: self.to_not_hold.or(&other.to_not_hold),
            to_not_fail: self.to_not_fail.and(&other.to_not_fail),
            causes: self.causes,
        }
    }

    /// One of them that holds is enough, but both have to fail.
    fn or(self, other: Self) -> Self {
        self.negate().and(other.negate()).negate()
    }
}

impl Truth {
    pub fn known(value: bool) -> Truth {
        if value { Truth::True } else { Truth::False }
    }

    /// A comparison with something that has no value.
    pub fn unknown(what: Ref, why: Why) -> Truth {
        let mut unknown = Unknown::open(Next::of(&why));
        if matches!(&why, Why::Missing(reason) if reason.is_absence()) {
            // It will never have one, so neither the comparison nor its opposite holds.
            (unknown.to_not_hold, unknown.to_not_fail) = (Next::Done, Next::Done);
        }
        unknown.causes.push(Cause { what, why });
        Truth::Unknown(unknown)
    }

    /// It holds or fails, and this is how to find out.
    pub fn open(next: Next) -> Truth {
        Truth::Unknown(Unknown::open(next))
    }

    pub fn negate(self) -> Truth {
        match self {
            Truth::True => Truth::False,
            Truth::False => Truth::True,
            Truth::Unknown(unknown) => Truth::Unknown(unknown.negate()),
        }
    }

    pub fn and(self, other: Truth) -> Truth {
        match (self, other) {
            (Truth::False, _) | (_, Truth::False) => Truth::False,
            (Truth::True, other) => other,
            (it, Truth::True) => it,
            (Truth::Unknown(one), Truth::Unknown(other)) => Truth::Unknown(one.and(other)),
        }
    }

    pub fn or(self, other: Truth) -> Truth {
        match (self, other) {
            (Truth::True, _) | (_, Truth::True) => Truth::True,
            (Truth::False, other) => other,
            (it, Truth::False) => it,
            (Truth::Unknown(one), Truth::Unknown(other)) => Truth::Unknown(one.or(other)),
        }
    }

    pub fn all(items: impl IntoIterator<Item = Truth>) -> Truth {
        items.into_iter().fold(Truth::True, Truth::and)
    }

    pub fn any(items: impl IntoIterator<Item = Truth>) -> Truth {
        items.into_iter().fold(Truth::False, Truth::or)
    }

    /// What it comes to: `then` where `when` holds, and otherwise `rest`.
    pub fn choose(when: &Unknown, then: Truth, rest: Truth) -> Truth {
        if !when.may_hold() {
            return rest;
        }
        match (then, rest) {
            (Truth::True, Truth::True) => Truth::True,
            (Truth::False, Truth::False) => Truth::False,
            (then, rest) => {
                let (then, rest) = (then.outlook(), rest.outlook());
                // The condition holds, or it makes no difference, or it does not hold. If the
                // same comes next either way, it is not needed.
                let find = |then: &Next, rest: &Next| {
                    if then == rest {
                        return then.clone();
                    }
                    let holds = when.to_hold.and(then);
                    holds.or(&then.and(rest)).or(&when.to_not_hold.and(rest))
                };
                Truth::Unknown(Unknown {
                    to_hold: find(&then.to_hold, &rest.to_hold),
                    to_fail: find(&then.to_fail, &rest.to_fail),
                    to_not_hold: find(&then.to_not_hold, &rest.to_not_hold),
                    to_not_fail: find(&then.to_not_fail, &rest.to_not_fail),
                    causes: [then.causes, rest.causes].concat(),
                })
            }
        }
    }

    /// What a condition comes to that holds as it is, but only fails if it fails without the
    /// answers that nothing backs. `strict` is the same condition without them.
    pub fn failing_only_if(self, strict: Truth) -> Truth {
        let Truth::Unknown(strict) = strict else {
            return self;
        };
        if self == Truth::True {
            return self;
        }
        let as_it_is = self.outlook();
        Truth::Unknown(Unknown {
            to_fail: strict.to_fail,
            to_not_hold: strict.to_not_hold,
            causes: match as_it_is.causes.is_empty() {
                true => strict.causes,
                false => as_it_is.causes,
            },
            ..as_it_is
        })
    }

    /// Where an unknown counts as a "no", asking is only worth it if it can still hold.
    pub fn or_false(self) -> Truth {
        match self {
            Truth::Unknown(unknown) if unknown.to_hold.is_open() => Truth::Unknown(Unknown {
                to_fail: unknown.to_hold.clone(),
                to_not_hold: unknown.to_hold.clone(),
                ..unknown
            }),
            Truth::Unknown(_) => Truth::False,
            known => known,
        }
    }

    /// The same in the terms of an unknown.
    fn outlook(self) -> Unknown {
        let (yes, no) = match self {
            Truth::True => (Next::Done, Next::Stuck),
            Truth::False => (Next::Stuck, Next::Done),
            Truth::Unknown(unknown) => return unknown,
        };
        Unknown {
            to_hold: yes.clone(),
            to_fail: no.clone(),
            to_not_hold: no,
            to_not_fail: yes,
            causes: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Next::{Done, Doubt, Open, Stuck};
    use Truth::{False, True};

    /// The window has no such thing.
    fn absent() -> Truth {
        Truth::unknown(Ref::Node(0), Why::Missing(Reason::NotSet))
    }

    /// It has it, but there is no telling what it is.
    fn unreadable() -> Truth {
        let reason = Reason::Unreadable("not a number".into());
        Truth::unknown(Ref::Node(0), Why::Missing(reason))
    }

    fn idle(node: NodeId) -> Truth {
        Truth::unknown(Ref::Node(node), Why::Idle(vec![node]))
    }

    fn pending() -> Truth {
        Truth::unknown(Ref::Node(9), Why::Pending(9))
    }

    fn unknown(truth: Truth) -> Unknown {
        match truth {
            Truth::Unknown(unknown) => unknown,
            known => panic!("{known:?}"),
        }
    }

    fn ask(node: NodeId) -> Next {
        Open(Step::Ask(vec![node]))
    }

    /// The table in section 8 of the design.
    #[test]
    fn unknown_is_neither_true_nor_false() {
        for it in [absent, unreadable, pending] {
            unknown(it().negate());
            assert_eq!(Truth::all([False, it()]), False);
            assert_eq!(Truth::all([it(), False]), False);
            assert_eq!(Truth::any([True, it()]), True);
            assert_eq!(Truth::any([it(), True]), True);
            unknown(Truth::all([True, it()]));
            unknown(Truth::any([False, it()]));
        }
        assert_eq!(Truth::all([True, True]), True);
        assert_eq!(Truth::any([False, False]), False);
    }

    #[test]
    fn questions_are_asked_from_left_to_right() {
        let next = |truth| unknown(truth).to_tell();
        assert_eq!(next(Truth::all([idle(1), idle(2)])), ask(1));
        assert_eq!(next(Truth::all([pending(), idle(2)])), Open(Step::Wait(9)));
        // What stays missing does not block the rest.
        assert_eq!(next(Truth::any([absent(), idle(2)])), ask(2));
        assert_eq!(next(Truth::all([unreadable(), idle(2)])), ask(2));
        assert_eq!(next(Truth::all([absent(), unreadable()])), Stuck);
    }

    #[test]
    fn hopeless_conditions_are_recognised() {
        // It can turn false but never true, and the opposite the other way round.
        let all = unknown(Truth::all([unreadable(), idle(1)]));
        assert_eq!((&all.to_hold, &all.to_fail), (&Stuck, &ask(1)));
        let not = all.negate();
        assert_eq!((&not.to_hold, &not.to_fail), (&ask(1), &Stuck));
        // The first question cannot make this true, so it comes last.
        let any = Truth::any([Truth::all([absent(), idle(1)]), idle(2)]);
        let any = unknown(any);
        assert_eq!((&any.to_hold, any.to_tell()), (&ask(2), ask(2)));
        assert_eq!(any.to_fail, ask(1));
    }

    #[test]
    fn what_is_not_there_is_no_reason_to_wonder() {
        let may_hold = |truth| unknown(truth).may_hold();
        assert!(!may_hold(absent()) && !may_hold(absent().negate()));
        assert!(may_hold(unreadable()) && may_hold(unreadable().negate()));
        assert!(!may_hold(Truth::all([unreadable(), absent()])));
        assert!(may_hold(Truth::any([unreadable(), absent()])));
        // Neither fails it for certain, but both together leave no way for it to hold.
        let mixed = Truth::all([unreadable(), Truth::any([absent(), idle(1)])]);
        let mixed = unknown(mixed);
        assert!(mixed.may_hold() && !mixed.can_change());
        assert_eq!(mixed.to_not_hold, ask(1));
    }

    #[test]
    fn a_choice_is_known_where_both_ways_lead_to_the_same() {
        let when = unknown(unreadable());
        let choose = |when: &Unknown, then, rest| Truth::choose(when, then, rest);
        assert_eq!(choose(&when, True, True), True);
        assert_eq!(choose(&when, False, False), False);
        let split = unknown(choose(&when, True, False));
        assert!(split.may_hold() && !split.can_change());
        // Only the same as the other way would tell.
        let half = unknown(choose(&when, True, idle(1)));
        assert_eq!((&half.to_hold, &half.to_fail), (&ask(1), &Stuck));

        let when = unknown(idle(1));
        let split = unknown(choose(&when, True, False));
        assert_eq!((&split.to_hold, &split.to_fail), (&ask(1), &ask(1)));
        // If the condition fails, the second question remains.
        let half = unknown(choose(&when, True, idle(2)));
        assert_eq!((&half.to_hold, &half.to_fail), (&ask(1), &ask(1)));
        assert_eq!(choose(&unknown(absent()), True, False), False);
    }

    #[test]
    fn an_unknown_that_counts_as_no_is_only_worth_a_question_that_can_say_yes() {
        assert_eq!(unreadable().or_false(), False);
        assert_eq!(Truth::all([unreadable(), idle(1)]).or_false(), False);
        let open = unknown(Truth::any([unreadable(), idle(1)]).or_false());
        assert_eq!((&open.to_hold, &open.to_fail), (&ask(1), &ask(1)));
        assert_eq!(True.or_false(), True);
        assert_eq!(Done.and(&Stuck), Stuck);
    }

    /// Nothing lifts a doubt, but it may turn out to be about something that is out of the
    /// question anyway.
    #[test]
    fn doubts_remain_until_they_do_not_matter() {
        let doubt = |node| Doubt(Some(Step::Ask(vec![node])));
        let never = Doubt(None);
        for (one, other, both, either) in [
            (&never, &Done, never.clone(), Done),
            (&never, &Stuck, Stuck, never.clone()),
            (&never, &never, never.clone(), never.clone()),
            // If the answer shows that one of them is out of the question, so are both.
            (&never, &ask(1), doubt(1), ask(1)),
            (&never, &doubt(1), doubt(1), never.clone()),
            (&doubt(1), &Done, doubt(1), Done),
            (&doubt(1), &Stuck, Stuck, doubt(1)),
        ] {
            assert_eq!((one.and(other), other.and(one)), (both.clone(), both));
            assert_eq!((one.or(other), other.or(one)), (either.clone(), either));
        }
        assert_eq!(doubt(1).and(&doubt(2)), doubt(1));
        assert_eq!(doubt(1).or(&doubt(2)), doubt(1));
        assert_eq!(ask(1).and(&doubt(2)), doubt(1));
        assert_eq!(doubt(1).or(&ask(2)), ask(2));
        assert!(ask(1).is_open() && !doubt(1).is_open());
    }
}
