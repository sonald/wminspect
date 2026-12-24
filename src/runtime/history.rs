//! The recent past: what happened, to which window, and what the window looked like then.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::core::facts::{EventId, EventKind, Micros, Reason, Value, WindowEvent, WindowKey};
use crate::dsl::v2::check::{EventQuery, Measure};

/// Events kept at most, whatever the rules ask for.
const MAX_EVENTS: usize = 50_000;

#[derive(Debug, Clone)]
pub struct PastEvent {
    pub event: Arc<WindowEvent>,
    pub title: Option<Value>,
    pub app: Option<String>,
    /// Size of its window after the event, if it is about one.
    pub size: Result<Option<(i64, i64)>, Reason>,
}

#[derive(Debug, Default)]
pub struct History {
    events: VecDeque<PastEvent>,
    /// When the last one happened that was dropped to stay within the limit.
    dropped: Option<Micros>,
}

/// Which part of the past a question is about.
#[derive(Debug, Clone, Copy)]
pub struct Reach {
    /// The moment to look back from.
    pub now: Micros,
    /// The last event that had happened by then.
    pub upto: EventId,
}

impl History {
    pub fn push(&mut self, event: PastEvent) {
        self.events.push_back(event);
        while self.events.len() > MAX_EVENTS {
            let dropped = self.events.pop_front().unwrap();
            self.dropped = Some(dropped.event.at);
        }
    }

    /// Forget what happened before `time`.
    pub fn forget_before(&mut self, time: Micros) {
        while self.events.front().is_some_and(|e| e.event.at < time) {
            self.events.pop_front();
        }
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// When a window was destroyed, if that is still remembered.
    pub fn end_of(&self, window: WindowKey) -> Option<Micros> {
        let mut events = self.events.iter().rev();
        events
            .find(|past| past.event.kind == EventKind::Destroy && past.event.window == Some(window))
            .map(|past| past.event.at)
    }

    /// Events in a stretch of time, and whether some of them had to be dropped.
    pub fn between(&self, from: Micros, to: Micros) -> (Vec<Arc<WindowEvent>>, bool) {
        let events: Vec<_> = self
            .events
            .iter()
            .filter(|past| (from..=to).contains(&past.event.at))
            .map(|past| past.event.clone())
            .collect();
        (events, self.dropped.is_some_and(|at| at >= from))
    }

    /// The events a query selects, oldest first. An event leaves the window exactly
    /// `query.last` after it happened.
    pub fn select<'a>(
        &'a self,
        query: &EventQuery,
        window: Option<WindowKey>,
        reach: Reach,
    ) -> impl Iterator<Item = &'a PastEvent> + 'a {
        let (kind, restricted) = (query.kind, query.of.is_some());
        let last = query.last;
        let start = self
            .events
            .partition_point(move |past| past.event.at + last <= reach.now);
        self.events
            .range(start..)
            .take_while(move |past| past.event.id <= reach.upto)
            .filter(move |past| kind.is_none_or(|kind| past.event.kind == kind))
            .filter(move |past| !restricted || (window.is_some() && past.event.window == window))
    }

    /// Until when some of the events a query selects may be missing because they were dropped.
    pub fn cut_until(&self, query: &EventQuery, reach: Reach) -> Option<Micros> {
        let until = self.dropped? + query.last;
        (until > reach.now).then_some(until)
    }

    /// A number about the selected events, unless something about them is not known or one of
    /// them may have been dropped, and when it changes if nothing else happens.
    pub fn measure(
        &self,
        measure: Measure,
        query: &EventQuery,
        window: Option<WindowKey>,
        reach: Reach,
    ) -> (Result<i64, Reason>, Option<Micros>) {
        if let Some(until) = self.cut_until(query, reach) {
            return (Err(Reason::TooManyEvents), Some(until));
        }
        let mut selected = self.select(query, window, reach).peekable();
        let expires = selected.peek().map(|past| past.event.at + query.last);
        let number = match measure {
            Measure::Count => Ok(selected.count()),
            Measure::DistinctSizes => sizes(selected).map(|mut sizes| {
                sizes.sort_unstable();
                sizes.dedup();
                sizes.len()
            }),
            Measure::SizeReversals => {
                let resized = selected.filter(|past| past.event.kind == EventKind::Configure);
                sizes(resized).map(|mut sizes| {
                    sizes.dedup();
                    let threes = sizes.windows(3);
                    threes.filter(|three| three[0] == three[2]).count()
                })
            }
        };
        (number.map(|number| number as i64), expires)
    }
}

/// The sizes windows had after these events.
fn sizes<'a>(events: impl Iterator<Item = &'a PastEvent>) -> Result<Vec<(i64, i64)>, Reason> {
    events
        .filter_map(|past| past.size.clone().transpose())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::facts::{Facts, MILLISECOND};
    use crate::dsl::v2::check::Moment;

    fn key(xid: u32) -> WindowKey {
        WindowKey {
            session: 1,
            xid,
            generation: 1,
        }
    }

    fn history(sizes: &[(u64, u32, (i64, i64))]) -> History {
        let mut history = History::default();
        for (id, (ms, xid, size)) in sizes.iter().enumerate() {
            history.push(PastEvent {
                event: Arc::new(WindowEvent {
                    id: id as u64 + 1,
                    at: ms * MILLISECOND,
                    server_time: None,
                    kind: EventKind::Configure,
                    window: Some(key(*xid)),
                    facts: Facts::new(),
                    stacking: None,
                }),
                title: None,
                app: None,
                size: Ok(Some(*size)),
            });
        }
        history
    }

    fn query(last_ms: u64) -> EventQuery {
        EventQuery {
            of: Some(Moment::Window),
            kind: Some(EventKind::Configure),
            last: last_ms * MILLISECOND,
        }
    }

    #[test]
    fn a_window_of_time_moves_on_without_events() {
        let history = history(&[(0, 1, (1, 1)), (100, 1, (2, 2)), (150, 2, (3, 3))]);
        let count = |ms: u64| {
            let reach = Reach {
                now: ms * MILLISECOND,
                upto: EventId::MAX,
            };
            history.measure(Measure::Count, &query(500), Some(key(1)), reach)
        };
        assert_eq!(count(200), (Ok(2), Some(500 * MILLISECOND)));
        assert_eq!(count(499).0, Ok(2));
        assert_eq!(count(500), (Ok(1), Some(600 * MILLISECOND)));
        assert_eq!(count(600), (Ok(0), None));
    }

    #[test]
    fn a_question_about_the_past_does_not_see_later_events() {
        let history = history(&[(0, 1, (1, 1)), (10, 1, (2, 2)), (10, 1, (3, 3))]);
        let reach = Reach {
            now: 10 * MILLISECOND,
            upto: 2,
        };
        let (count, _) = history.measure(Measure::Count, &query(500), Some(key(1)), reach);
        assert_eq!(count, Ok(2));
    }

    #[test]
    fn going_back_and_forth_differs_from_dragging() {
        let measure = |sizes: &[(i64, i64)], measure| {
            let events: Vec<_> = sizes
                .iter()
                .enumerate()
                .map(|(i, &size)| (i as u64, 1, size))
                .collect();
            let reach = Reach {
                now: 20 * MILLISECOND,
                upto: EventId::MAX,
            };
            let history = history(&events);
            history.measure(measure, &query(500), Some(key(1)), reach).0
        };
        let (a, b) = ((100, 100), (120, 100));
        let fight = [a, b, a, b, b, a, b];
        assert_eq!(measure(&fight, Measure::DistinctSizes), Ok(2));
        assert_eq!(measure(&fight, Measure::SizeReversals), Ok(4));
        let drag: Vec<_> = (0..8).map(|i| (100 + i, 100)).collect();
        assert_eq!(measure(&drag, Measure::DistinctSizes), Ok(8));
        assert_eq!(measure(&drag, Measure::SizeReversals), Ok(0));
    }

    #[test]
    fn events_that_had_to_be_dropped_are_not_left_out_of_the_count() {
        let events: Vec<_> = (0..MAX_EVENTS as u64 + 2)
            .map(|i| (i / 100, 1, (1, 1)))
            .collect();
        let history = history(&events);
        let count = |ms: u64| {
            let reach = Reach {
                now: ms * MILLISECOND,
                upto: EventId::MAX,
            };
            history.measure(Measure::Count, &query(600), Some(key(1)), reach)
        };
        let (unknown, forgotten) = (Err(Reason::TooManyEvents), Some(600 * MILLISECOND));
        assert_eq!(count(500), (unknown, forgotten));
        assert_eq!(count(600).0, Ok(events.len() as i64 - 100));
        let is_cut = |from| history.between(from, 500 * MILLISECOND).1;
        assert!(is_cut(0) && !is_cut(1));
    }

    #[test]
    fn a_size_that_could_not_be_read_is_not_left_out_of_the_count() {
        let mut history = history(&[(0, 1, (1, 1)), (10, 1, (2, 2)), (500, 1, (3, 3))]);
        history.events[0].size = Err(Reason::SnapshotUnavailable);
        let measure = |measure, ms: u64, upto| {
            let now = ms * MILLISECOND;
            history.measure(measure, &query(500), Some(key(1)), Reach { now, upto })
        };
        let (unknown, forgotten) = (Err(Reason::SnapshotUnavailable), Some(500 * MILLISECOND));
        assert_eq!(measure(Measure::DistinctSizes, 20, 2), (unknown, forgotten));
        assert_eq!(measure(Measure::Count, 20, 2), (Ok(2), forgotten));
        assert_eq!(measure(Measure::DistinctSizes, 500, 3).0, Ok(2));
    }
}
