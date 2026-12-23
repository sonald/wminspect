//! Three-valued logic that remembers why something is unknown and whether waiting or
//! asking could still settle it.

use std::fmt::{self, Display};

use super::{ProviderError, RequestId, State};
use crate::core::facts::Reason;
use crate::dsl::v2::check::{NodeId, Ref};

#[derive(Debug, Clone, PartialEq)]
pub enum Truth {
    True,
    False,
    Unknown(Unknown),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Unknown {
    /// Once the open questions are answered, can it still turn out true? And false?
    /// Neither means that it stays unknown whatever happens.
    pub may_be_true: bool,
    pub may_be_false: bool,
    /// In the order they were met.
    pub causes: Vec<Cause>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cause {
    pub what: Ref,
    pub why: Why,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    Missing(Reason),
    Failed(ProviderError),
    Pending(RequestId),
    /// Not asked so far. These decisions would have to be asked to find out.
    Idle(Vec<NodeId>),
}

impl Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Why::Missing(reason) => write!(f, "{reason}"),
            Why::Failed(error) => write!(f, "failed: {error}"),
            Why::Pending(request) => write!(f, "pending (request {request})"),
            Why::Idle(_) => f.write_str("not asked"),
        }
    }
}

impl Why {
    pub fn of(state: &State, wants: &[NodeId]) -> Option<Why> {
        match state {
            State::Ready(_) => None,
            State::Unknown(reason) => Some(Why::Missing(reason.clone())),
            State::Failed(error) => Some(Why::Failed(error.clone())),
            State::Pending(request) => Some(Why::Pending(*request)),
            State::Idle => Some(Why::Idle(wants.to_vec())),
        }
    }
}

/// What to do about an unknown.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    /// Nothing will change it.
    Stuck,
    Wait(RequestId),
    /// Ask these decisions.
    Ask(Vec<NodeId>),
}

impl Unknown {
    pub fn can_change(&self) -> bool {
        self.may_be_true || self.may_be_false
    }

    /// What a recording fails to tell, if that is what stands in the way.
    pub fn lost(&self) -> Option<&Reason> {
        self.causes.iter().find_map(|cause| match &cause.why {
            Why::Missing(reason) if reason.is_lost() => Some(reason),
            _ => None,
        })
    }

    /// One question at a time, from left to right: the answer to the first may make the
    /// second unnecessary.
    pub fn next(&self) -> Next {
        for cause in &self.causes {
            match &cause.why {
                Why::Missing(_) | Why::Failed(_) => {}
                Why::Pending(request) => return Next::Wait(*request),
                Why::Idle(wants) => return Next::Ask(wants.clone()),
            }
        }
        Next::Stuck
    }
}

impl Truth {
    pub fn known(value: bool) -> Truth {
        if value { Truth::True } else { Truth::False }
    }

    pub fn unknown(what: Ref, why: Why) -> Truth {
        let open = matches!(why, Why::Pending(_) | Why::Idle(_));
        Truth::Unknown(Unknown {
            may_be_true: open,
            may_be_false: open,
            causes: vec![Cause { what, why }],
        })
    }

    pub fn negate(self) -> Truth {
        match self {
            Truth::True => Truth::False,
            Truth::False => Truth::True,
            Truth::Unknown(unknown) => Truth::Unknown(Unknown {
                may_be_true: unknown.may_be_false,
                may_be_false: unknown.may_be_true,
                causes: unknown.causes,
            }),
        }
    }

    pub fn all(items: impl IntoIterator<Item = Truth>) -> Truth {
        let mut merged: Option<Unknown> = None;
        for item in items {
            match item {
                Truth::False => return Truth::False,
                Truth::True => {}
                Truth::Unknown(unknown) => match &mut merged {
                    None => merged = Some(unknown),
                    Some(merged) => {
                        merged.may_be_true &= unknown.may_be_true;
                        merged.may_be_false |= unknown.may_be_false;
                        merged.causes.extend(unknown.causes);
                    }
                },
            }
        }
        merged.map_or(Truth::True, Truth::Unknown)
    }

    pub fn any(items: impl IntoIterator<Item = Truth>) -> Truth {
        Truth::all(items.into_iter().map(Truth::negate)).negate()
    }

    /// Worth asking or waiting for, when only a true condition matters?
    pub fn may_be_true(&self) -> bool {
        match self {
            Truth::True => true,
            Truth::False => false,
            Truth::Unknown(unknown) => unknown.may_be_true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing() -> Truth {
        Truth::unknown(Ref::Node(0), Why::Missing(Reason::NotSet))
    }

    fn idle(node: NodeId) -> Truth {
        Truth::unknown(Ref::Node(node), Why::Idle(vec![node]))
    }

    fn pending() -> Truth {
        Truth::unknown(Ref::Node(9), Why::Pending(9))
    }

    fn is_unknown(truth: &Truth) -> bool {
        matches!(truth, Truth::Unknown(_))
    }

    fn next(truth: Truth) -> Next {
        match truth {
            Truth::Unknown(unknown) => unknown.next(),
            known => panic!("{known:?}"),
        }
    }

    /// The table in section 8 of the design.
    #[test]
    fn unknown_is_neither_true_nor_false() {
        use Truth::{False, True};
        for unknown in [missing, pending] {
            assert!(is_unknown(&unknown().negate()));
            assert_eq!(Truth::all([False, unknown()]), False);
            assert_eq!(Truth::all([unknown(), False]), False);
            assert_eq!(Truth::any([True, unknown()]), True);
            assert_eq!(Truth::any([unknown(), True]), True);
            assert!(is_unknown(&Truth::all([True, unknown()])));
            assert!(is_unknown(&Truth::any([False, unknown()])));
        }
        assert_eq!(Truth::all([True, True]), True);
        assert_eq!(Truth::any([False, False]), False);
    }

    #[test]
    fn questions_are_asked_from_left_to_right() {
        assert_eq!(next(Truth::all([idle(1), idle(2)])), Next::Ask(vec![1]));
        assert_eq!(next(Truth::all([pending(), idle(2)])), Next::Wait(9));
        // What stays missing does not block the rest.
        assert_eq!(next(Truth::any([missing(), idle(2)])), Next::Ask(vec![2]));
        assert_eq!(next(Truth::all([missing(), missing()])), Next::Stuck);
    }

    #[test]
    fn hopeless_conditions_are_recognised() {
        // all(missing, x) can turn false but never true.
        let all = Truth::all([missing(), idle(1)]);
        assert!(!all.may_be_true());
        assert!(all.clone().negate().may_be_true());
        let Truth::Unknown(unknown) = all else {
            panic!()
        };
        assert!(unknown.can_change());
        assert!(Truth::any([missing(), idle(1)]).may_be_true());
        assert!(!Truth::any([missing(), missing()]).may_be_true());
    }
}
