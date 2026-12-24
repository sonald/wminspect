import Wminspect.Model

/-!
# What time does

Some things are not the same a moment later although nothing has happened: for how long a window
has been there, how many events there were within the last second, whether a question that has
failed may be put again. This has what the files `history.rs`, `scene.rs`, `ledger.rs` and
`blocks.rs` in `src/runtime` make of the time, with the moments at which the engine is told to
look again.
-/

namespace Wminspect

/-- A point in time, or how long something takes, in microseconds. -/
scoped macro "Time" : term => `(Nat)

/-! ### `history.rs` -/

structure Event where
  id : Nat
  time : Time
  kind : String
  window : Option Nat
  /-- How wide and how high its window is after it, if it is about one. -/
  size : Option (Fact × Fact)
  deriving Repr, Inhabited

structure EventQuery where
  /-- Whose events count: anybody's, or those of one window if there is one. -/
  whose : Option (Option Nat)
  kind : Option String
  last : Time

def EventQuery.selects (query : EventQuery) (event : Event) : Bool :=
  query.kind.all (· == event.kind) &&
    query.whose.all fun window => window.isSome && event.window == window

/-- `History::select`: the oldest event comes first, and counts until exactly `last` after it
happened. Here nothing is ever dropped, while the engine takes numbers for unknown once it has to
drop events that would count. -/
def select (events : List Event) (query : EventQuery) (now : Time) (upto : Nat) : List Event :=
  ((events.dropWhile fun it => it.time + query.last ≤ now).takeWhile fun it => it.id ≤ upto).filter
    query.selects

/-- `sizes`, or what there is instead of the first one that is not known. -/
def sizes (events : List Event) : Except Fact (List (Value × Value)) :=
  (events.filterMap (·.size)).mapM fun
    | (.known width, .known height) => .ok (width, height)
    | (.known _, height) => .error height
    | (width, _) => .error width

/-- `Vec::dedup` -/
def dedup {α : Type} [DecidableEq α] : List α → List α
  | a :: b :: rest => if a = b then dedup (b :: rest) else a :: dedup (b :: rest)
  | short => short

/-- How many come back right after another one. -/
def reversals {α : Type} [DecidableEq α] : List α → Nat
  | a :: b :: c :: rest => (if a = c then 1 else 0) + reversals (b :: c :: rest)
  | _ => 0

inductive Measure
  | count
  | distinctSizes
  | sizeReversals

/-- `History::measure` -/
def Measure.of (what : Measure) (events : List Event) : Fact :=
  let number : Except Fact Nat := match what with
    | count => .ok events.length
    | distinctSizes => (sizes events).map fun sizes => sizes.eraseDups.length
    | sizeReversals =>
      (sizes (events.filter (·.kind == "configure"))).map fun sizes => reversals (dedup sizes)
  match number with
  | .ok number => .known (.number number)
  | .error missing => missing

/-! ### `ledger.rs` -/

/-- What is remembered of a question. -/
inductive Entry
  /-- Under way, for the so-manieth time. -/
  | asked (request attempts : Nat)
  | settled (reply : Reply)
  /-- It has failed, and may be put again from this time on, if at all. -/
  | failed (attempts : Nat) (again : Option Time)
  deriving DecidableEq, Repr, Inhabited

/-- `Ledger::state`: where a question stands, and when that changes without an answer. -/
def Entry.state (spent : Bool) (now : Time) : Option Entry → Reply × Option Time
  | none => (unasked, none)
  | some (.asked request _) => (.waiting request, none)
  | some (.settled reply) => (reply, none)
  | some (.failed _ none) => (.nothing, none)
  | some (.failed _ (some again)) =>
    if again ≤ now then (unasked, none) else (.nothing, some again)
where
  /-- Once the budget is spent, there is no asking any more. -/
  unasked : Reply := if spent then .nothing else .unasked

/-- What can become of a question. -/
inductive Turn
  /-- It is put, if it can be. `Engine::put` -/
  | ask (request : Nat)
  /-- `Ledger::receive`: an answer, or none for good. It may come late. -/
  | answer (reply : Reply)
  /-- The answer to this request has not come, for a reason that may pass or not. -/
  | fail (request : Nat) (passes : Bool)
  /-- Nobody wants to know any more. -/
  | cancel (request : Nat)

/-- How often the same question is put after failures. -/
def maxAttempts : Nat := 4

def second : Time := 1000000

/-- `Ledger::ask`, `Ledger::receive` and `Ledger::expire`, for one question. -/
def Entry.turn (now : Time) (entry : Option Entry) : Turn → Option Entry
  | .ask request =>
    match (state false now entry).1, entry with
    | .unasked, some (.failed attempts _) => some (.asked request (attempts + 1))
    | .unasked, _ => some (.asked request 1)
    | _, entry => entry
  | .answer reply => some (.settled reply)
  | .fail request passes =>
    match entry with
    | some (.asked current attempts) =>
      if current = request then
        let again := passes && attempts < maxAttempts
        some (.failed attempts (if again then some (now + second * 2 ^ attempts) else none))
      else entry
    | _ => entry
  | .cancel request =>
    match entry with
    | some (.asked current _) => if current = request then none else entry
    | _ => entry

/-! ### `scene.rs` -/

/-- Where a fact comes from. -/
inductive Source
  /-- It is like this until something happens. -/
  | given (it : Fact)
  /-- For how long something has been the case. -/
  | since (start : Time)
  /-- A number about recent events. -/
  | recent (what : Measure) (query : EventQuery)

/-- What there is to know about a window as long as nothing happens. -/
structure Lull where
  sources : Nat → Source
  events : List Event
  /-- The last event so far. -/
  upto : Nat
  entries : Nat → Shown → Option Entry
  /-- Whether the budget is spent. -/
  spent : Bool
  limit : Option Nat

namespace Lull

/-- `Scene::read`, for everything but decisions. -/
def fact (it : Lull) (now : Time) (number : Nat) : Fact :=
  match it.sources number with
  | .given fact => fact
  | .since start => .known (.number (now - start))
  | .recent what query => what.of (select it.events query now it.upto)

/-- How things stand at some time. -/
def situation (it : Lull) (now : Time) : Situation where
  facts := it.fact now
  ledger := fun id shown => (Entry.state it.spent now (it.entries id shown)).1
  limit := it.limit

def start? (it : Lull) : Ref → Option Time
  | .fact number =>
    match it.sources number with
    | .since start => some start
    | _ => none
  | .node _ => none

/-- When something that is read may change by itself: once the first event does not count any
more. For clocks, that depends on what they are compared with. -/
def expires (it : Lull) (now : Time) : Ref → List Time
  | .fact number =>
    match it.sources number with
    | .recent _ query =>
      (select it.events query now it.upto).head?.toList.map (·.time + query.last)
    | _ => []
  | .node _ => []

/-- `Scene::watch`: a clock compares differently once it reaches the limit, and again right after
it. -/
def watch (now start limit : Time) : List Time :=
  [start + limit, start + limit + 1].filter (now < ·)

/-- When a comparison may turn out differently. Two clocks run side by side and never pass each
other. -/
def wakes (it : Lull) (now : Time) : Test → List Time
  | .one left check =>
    it.expires now left ++
      match it.start? left, check with
      | some start, .number _ limit => watch now start limit
      | _, _ => []
  | .two (.node _) _ _ => []
  | .two (.fact left) right _ =>
    it.expires now (.fact left) ++
      match it.fact now left with
      | .known value =>
        it.expires now right ++
          match it.start? (.fact left), right with
          | some start, .fact right =>
            match it.start? (.fact right), it.fact now right with
            | none, .known (.number limit) => watch now start limit
            | _, _ => []
          | none, right =>
            match it.start? right, value with
            | some start, .number limit => watch now start limit
            | _, _ => []
          | _, _ => []
      | _ => []

end Lull

/-- `Cond::tests` -/
def Cond.tests : Cond → List Test
  | top => []
  | test it => [it]
  | not it => it.tests
  | all a b => a.tests ++ b.tests
  | any a b => a.tests ++ b.tests

/-- The conditions of a decision that are looked at: down to the first one that holds. -/
def Scene.looked (s : Scene) : List Branch → List Cond
  | [] => []
  | branch :: rest =>
    branch.whenever ::
      match s.eval branch.whenever with
      | .yes => []
      | _ => s.looked rest

/-- Whether one of these holds. -/
def Scene.hasBranch (s : Scene) (branches : List Branch) : Bool :=
  branches.any fun it => s.eval it.whenever matches .yes

/-- Whether the question of a decision is put together: unless some branch holds, and does so
without the answers that nothing backs, too. -/
def Scene.poses (s : Scene) (decision : Decision) : Bool :=
  s.meets decision.needs &&
    !(s.hasBranch decision.branches && s.strictly.hasBranch decision.branches)

namespace Lull

/-- When a condition may come to something else. -/
def wakesOf (it : Lull) (now : Time) (condition : Cond) : List Time :=
  condition.tests.flatMap (it.wakes now)

/-- What `decide` and `doubt` note about a decision. `s` has the ones that come before it. -/
def decisionWakes (it : Lull) (now : Time) (s : Scene) (decision : Decision) : List Time :=
  if s.meets decision.needs then
    (s.looked decision.branches ++ s.strictly.looked decision.branches).flatMap (it.wakesOf now)
  else []

/-- When its question may be put again, if it has failed. -/
def retry (it : Lull) (now : Time) (s : Scene) (id : Nat) (decision : Decision) : Option Time :=
  if s.poses decision then
    (s.question (it.situation now).ledger id decision).shown.bind fun shown =>
      (Entry.state it.spent now (it.entries id shown)).2
  else none

/-- When to look at a window again, for all that `Engine::settle` has looked at. If the window is
not listed, only rules that gather evidence matter. -/
def alarms (it : Lull) (program : Program) (listed : Bool) (now : Time) : List Time :=
  (program.decisions.zipIdx.flatMap fun (decision, id) =>
    let s := (it.situation now).before program id
    it.decisionWakes now s decision ++ (it.retry now s id decision).toList) ++
  (program.rules.filter fun rule => listed || rule.action.isGather).flatMap fun rule =>
    it.wakesOf now rule.condition

end Lull

/-! ### `blocks.rs` -/

/-- `Engine::is_first`: whether a condition holds for the first time in a burst, if it has held at
these times before. They come in the order in which they were judged. -/
def isFirst (last : Time) (held : List Time) (now : Time) : Bool :=
  held.all fun other => last ≤ max other now - min other now

end Wminspect
