//! What a decision can come to while something it depends on is not known.
//!
//! Its branches are tried from the top. The first one that holds gives the value, and one
//! that does not hold is passed over. One that cannot be judged is not passed over: its value
//! stays possible, and so does what comes after it.

use super::logic::{Next, Truth, Unknown, Why};
use crate::core::facts::{Reason, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct Possible {
    /// Branches that may be the first to hold.
    pub branches: Vec<Candidate>,
    /// What it comes to if none of them does: the value of the branch that holds, or the
    /// answer to its question. Without either any value is possible, and this says why.
    pub end: Result<Value, Why>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// Which branch, counted from 1.
    pub number: usize,
    pub value: Value,
    /// Why it cannot be judged.
    pub when: Unknown,
}

impl Possible {
    pub fn only(end: Result<Value, Why>) -> Self {
        Self {
            branches: Vec::new(),
            end,
        }
    }

    /// What something comes to that comes to `check` in each single case: with one of the
    /// values, or with any value for the reason given.
    pub fn cases(&self, check: impl FnMut(Result<&Value, &Why>) -> Truth) -> Truth {
        self.cases_from(0, check)
    }

    fn cases_from(
        &self,
        first: usize,
        mut check: impl FnMut(Result<&Value, &Why>) -> Truth,
    ) -> Truth {
        let end = check(self.end.as_ref());
        let branches = self.branches[first..].iter().rev();
        branches.fold(end, |rest, branch| {
            Truth::choose(&branch.when, check(Ok(&branch.value)), rest)
        })
    }

    /// The value if there is only one, and otherwise why not.
    pub fn single(&self) -> Result<Value, Why> {
        match self.to_one() {
            Next::Done => return self.end.clone(),
            Next::Wait(request) => return Err(Why::Pending(request)),
            Next::Ask(wants) => return Err(Why::Idle(wants)),
            Next::Stuck => {}
        }
        // What a recording leaves out was known at the time, so there is no telling.
        let lost = self.branches.iter().find_map(|branch| branch.when.lost());
        Err(match (lost, &self.end) {
            (Some(reason), _) => Why::Missing(reason.clone()),
            (None, Err(why)) if self.branches.is_empty() => why.clone(),
            // Whether its question has been put makes no difference here, and must not make
            // one to the questions that pass this on.
            (None, _) => Why::Missing(Reason::Ambiguous(self.list())),
        })
    }

    /// How to get down to a single value.
    fn to_one(&self) -> Next {
        let end = match &self.end {
            Ok(_) => Next::Done,
            Err(why) => Next::of(why),
        };
        let branches = self.branches.iter().enumerate().rev();
        branches.fold(end, |rest, (position, branch)| {
            // As long as this value is possible, the rest has to come to the same.
            let is_same = |case: Result<&Value, &Why>| match case {
                Ok(value) => Truth::known(*value == branch.value),
                Err(why) => Truth::open(Next::of(why)),
            };
            let same = match self.cases_from(position + 1, is_same) {
                Truth::True => Next::Done,
                Truth::False => Next::Stuck,
                Truth::Unknown(unknown) => unknown.to_hold,
            };
            let not_this = branch.when.to_not_hold.and(&rest);
            branch.when.to_hold.or(&same).or(&not_this)
        })
    }

    /// The values as text: `red, green or blue`.
    fn list(&self) -> String {
        let mut names: Vec<String> = Vec::new();
        let values = self.branches.iter().map(|branch| branch.value.to_string());
        let end = match &self.end {
            Ok(value) => value.to_string(),
            Err(_) => "something else".to_string(),
        };
        for name in values.chain([end]) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let last = names.pop().unwrap_or_default();
        if names.is_empty() {
            last
        } else {
            format!("{} or {last}", names.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsl::v2::check::{NodeId, Ref};

    fn sym(name: &str) -> Value {
        Value::sym(name)
    }

    fn unreadable() -> Why {
        Why::Missing(Reason::Unreadable("not a number".into()))
    }

    fn idle(node: NodeId) -> Why {
        Why::Idle(vec![node])
    }

    fn possible(branches: &[(&str, Why)], end: Result<Value, Why>) -> Possible {
        let branches = branches.iter().zip(1..).map(|((name, why), number)| {
            let Truth::Unknown(when) = Truth::unknown(Ref::Node(number), why.clone()) else {
                unreachable!()
            };
            Candidate {
                number,
                value: sym(name),
                when,
            }
        });
        Possible {
            branches: branches.collect(),
            end,
        }
    }

    fn is(possible: &Possible, name: &str) -> Truth {
        possible.cases(|case| match case {
            Ok(value) => Truth::known(*value == sym(name)),
            Err(why) => Truth::open(Next::of(why)),
        })
    }

    #[test]
    fn a_branch_that_cannot_be_judged_keeps_its_value_possible() {
        let two = possible(&[("dialog", unreadable())], Ok(sym("work")));
        assert_eq!(is(&two, "other"), Truth::False);
        for name in ["dialog", "work"] {
            let Truth::Unknown(unknown) = is(&two, name) else {
                panic!("{name}")
            };
            assert!(unknown.may_hold() && !unknown.can_change());
        }
        let ambiguous = Reason::Ambiguous("dialog or work".into());
        assert_eq!(two.single(), Err(Why::Missing(ambiguous)));
    }

    #[test]
    fn it_does_not_matter_which_branch_it_is_if_the_value_is_the_same() {
        let one = possible(
            &[("work", unreadable()), ("work", idle(3))],
            Ok(sym("work")),
        );
        assert_eq!(one.single(), Ok(sym("work")));
        assert_eq!(is(&one, "work"), Truth::True);
        assert_eq!(is(&one, "dialog"), Truth::False);
    }

    #[test]
    fn only_questions_that_can_settle_it_are_asked() {
        // Whichever way the first branch goes, the answer to the second question tells.
        let both = possible(&[("dialog", idle(1))], Err(idle(2)));
        assert_eq!(both.single(), Err(idle(1)));
        // The first will never be known: only the same value would do.
        let same = possible(&[("dialog", unreadable())], Err(idle(2)));
        assert_eq!(same.single(), Err(idle(2)));
        // Two different values that stay possible are beyond any answer.
        let branches = [("dialog", unreadable()), ("work", unreadable())];
        let stuck = possible(&branches, Err(idle(2)));
        let ambiguous = Reason::Ambiguous("dialog, work or something else".into());
        assert_eq!(stuck.single(), Err(Why::Missing(ambiguous)));
        // It can still show that it is none of the others.
        let Truth::Unknown(other) = is(&stuck, "other") else {
            panic!()
        };
        assert_eq!(
            (other.to_hold, other.to_fail),
            (Next::Stuck, Next::Ask(vec![2]))
        );
    }

    #[test]
    fn the_reason_is_the_one_that_matters_most() {
        let failed = Why::Missing(Reason::Abstained);
        assert_eq!(
            Possible::only(Err(failed.clone())).single(),
            Err(failed.clone())
        );
        let two = possible(&[("dialog", unreadable())], Err(failed));
        let ambiguous = Reason::Ambiguous("dialog or something else".into());
        assert_eq!(two.single(), Err(Why::Missing(ambiguous)));
        let lost = Why::Missing(Reason::Redacted);
        let gap = possible(&[("dialog", lost.clone())], Ok(sym("work")));
        assert_eq!(gap.single(), Err(lost));
    }
}
