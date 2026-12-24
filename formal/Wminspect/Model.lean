/-!
# What version 2 rules come to

The meaning of conditions, decisions and rules, function by function as the files
`logic.rs`, `possible.rs`, `scene.rs` and `engine.rs` in `src/runtime` work it out. The program
in `Main.lean` runs these definitions on cases that the real engine has written, and both have
to say the same, down to the next question to ask.

Left out is what makes no difference to a result: the reasons for something being unknown,
which are only shown, and the bookkeeping that saves the engine from doing things twice. What
a field holds is taken as given, and so is what comes of comparing anything but numbers.
Event blocks work like rules but never hide a window, so all there is of them is how a condition
about recent events deals with bursts, in `Time.lean`.
-/

namespace Wminspect

inductive Value
  /-- How many there are of something, or how long it has been. -/
  | number (it : Nat)
  /-- Anything else has a name. It does not matter what it is, only how comparisons turn out. -/
  | other (name : Nat)
  deriving DecidableEq, Repr, Inhabited

/-- What there is to do about something that is open. -/
inductive Step
  | wait (request : Nat)
  /-- Ask these decisions. -/
  | ask (nodes : List Nat)
  deriving DecidableEq, Repr, Inhabited

/-- How to find something out. -/
inductive Next
  /-- It is known. -/
  | done
  /-- This comes first, and may tell. `Open` in the engine. -/
  | first (step : Step)
  /-- It depends on answers that nothing backs, so nothing will tell as long as those do not
  count. This step, if there is one, may show that it is out of the question with any other
  answers, too. -/
  | doubt (step : Option Step)
  /-- It is out of the question. -/
  | stuck
  deriving DecidableEq, Repr, Inhabited

/-- Why something has no value. -/
inductive Why
  /-- It is missing, and no answer will change that. -/
  | missing
  | pending (request : Nat)
  /-- Not asked so far. These decisions would have to be asked. -/
  | idle (nodes : List Nat)
  /-- There may be one, but not without the answers that nothing backs. -/
  | doubt (step : Option Step)
  deriving DecidableEq, Repr, Inhabited

/-- `Result<Value, Why>` -/
inductive Result
  | ok (value : Value)
  | err (why : Why)
  deriving DecidableEq, Repr, Inhabited

namespace Next

/-- `Next::of` -/
def of : Why → Next
  | .missing => stuck
  | .pending request => first (.wait request)
  | .idle nodes => first (.ask nodes)
  | .doubt step => doubt step

/-- Why something has no value that is found out like this. -/
def why : Next → Why
  | first (.wait request) => .pending request
  | first (.ask nodes) => .idle nodes
  | doubt step => .doubt step
  | done | stuck => .missing

/-- `Next::is_open` -/
def isOpen : Next → Bool
  | first _ => true
  | _ => false

/-- Both have to be found out, this one first. It is out of the question if one of them is. -/
def and : Next → Next → Next
  | stuck, _ => stuck
  | _, stuck => stuck
  | done, other => other
  | other, done => other
  | first step, first _ => first step
  | first step, _ => doubt (some step)
  | doubt (some step), _ => doubt (some step)
  | doubt none, first step => doubt (some step)
  | doubt none, doubt step => doubt step

/-- One of them is enough, this one if possible. It is out of the question if both are. -/
def or : Next → Next → Next
  | done, _ => done
  | _, done => done
  | stuck, other => other
  | other, stuck => other
  | first step, _ => first step
  | doubt _, first step => first step
  | doubt step, doubt (some _) => doubt step
  | doubt _, doubt none => doubt none

end Next

/-! ### `logic.rs` -/

/-- What is not known to hold or to fail, with the first steps towards finding out more. -/
structure Unknown where
  /-- That it holds. -/
  toHold : Next
  /-- That it fails. -/
  toFail : Next
  /-- That it does not hold: it fails, or it is about something the window does not have. -/
  toNotHold : Next
  /-- That it does not fail. -/
  toNotFail : Next
  /-- Decisions that stand in the way. -/
  causes : List Nat
  deriving Repr, Inhabited

inductive Truth
  | yes
  | no
  | unknown (it : Unknown)
  deriving Repr, Inhabited

namespace Unknown

/-- It holds or fails, and this is how to find out. -/
def openTo (next : Next) : Unknown := ⟨next, next, next, next, []⟩

/-- `Unknown::may_hold` -/
def mayHold (it : Unknown) : Bool := it.toNotHold != .done

/-- `Unknown::to_tell` -/
def toTell (it : Unknown) : Next := it.toHold.or it.toFail

/-- `Unknown::can_change` -/
def canChange (it : Unknown) : Bool := it.toTell.isOpen

def negate (it : Unknown) : Unknown :=
  ⟨it.toFail, it.toHold, it.toNotFail, it.toNotHold, it.causes⟩

/-- `Unknown::all` -/
def both (a b : Unknown) : Unknown where
  toHold := a.toHold.and b.toHold
  toFail := a.toFail.or b.toFail
  toNotHold := a.toNotHold.or b.toNotHold
  toNotFail := a.toNotFail.and b.toNotFail
  causes := a.causes ++ b.causes

end Unknown

namespace Truth

def known : Bool → Truth
  | true => yes
  | false => no

/-- It holds or fails, and this is how to find out. -/
def openTo (next : Next) : Truth := unknown (.openTo next)

/-- A comparison with something the window does not have: neither it nor its opposite holds. -/
def absent : Truth := unknown ⟨.stuck, .stuck, .done, .done, []⟩

def negate : Truth → Truth
  | yes => no
  | no => yes
  | unknown it => unknown it.negate

/-- One round of the loop in `Truth::all`. -/
def and : Truth → Truth → Truth
  | no, _ => no
  | _, no => no
  | yes, other => other
  | it, yes => it
  | unknown a, unknown b => unknown (a.both b)

/-- `Truth::any`, by way of `and` as there. -/
def or (a b : Truth) : Truth := (a.negate.and b.negate).negate

def all (items : List Truth) : Truth := items.foldl and yes

def any (items : List Truth) : Truth := items.foldl or no

/-- `Truth::outlook`: the same in the terms of an unknown. -/
def outlook : Truth → Unknown
  | yes => ⟨.done, .stuck, .stuck, .done, []⟩
  | no => ⟨.stuck, .done, .done, .stuck, []⟩
  | unknown it => it

/-- One line of `Truth::choose`: the condition holds, or it makes no difference, or it does not
hold. If the same comes next either way, it is not needed. -/
def choice (whenever : Unknown) (first rest : Next) : Next :=
  if first = rest then first
  else ((whenever.toHold.and first).or (first.and rest)).or (whenever.toNotHold.and rest)

/-- What it comes to: `first` where `whenever` holds, and otherwise `rest`. -/
def choose (whenever : Unknown) (first rest : Truth) : Truth :=
  if whenever.mayHold then
    match first, rest with
    | yes, yes => yes
    | no, no => no
    | first, rest =>
      let (a, b) := (first.outlook, rest.outlook)
      unknown {
        toHold := choice whenever a.toHold b.toHold
        toFail := choice whenever a.toFail b.toFail
        toNotHold := choice whenever a.toNotHold b.toNotHold
        toNotFail := choice whenever a.toNotFail b.toNotFail
        causes := a.causes ++ b.causes }
  else rest

/-- What a condition comes to that holds as it is, but only fails if it fails without the
answers that nothing backs. `strict` is the same condition without them. -/
def failingOnlyIf (it strict : Truth) : Truth :=
  match strict, it with
  | unknown strict, yes => let _ := strict; yes
  | unknown strict, it =>
    unknown { it.outlook with toFail := strict.toFail, toNotHold := strict.toNotHold }
  | _, it => it

/-- Where an unknown counts as a "no", asking is only worth it if it can still hold. -/
def orFalse : Truth → Truth
  | unknown it =>
    if it.toHold.isOpen then
      unknown { it with toFail := it.toHold, toNotHold := it.toHold }
    else no
  | known => known

end Truth

/-! ### `possible.rs` -/

/-- A branch that may be the first to hold. -/
structure Candidate where
  value : Value
  /-- Why it cannot be judged. -/
  whenever : Unknown
  deriving Repr, Inhabited

/-- What a decision can come to while something it depends on is not known. -/
structure Possible where
  branches : List Candidate
  /-- What it comes to if none of them holds. `end` in the engine. -/
  last : Result
  deriving Repr, Inhabited

namespace Possible

/-- What something comes to that comes to `check` in each single case. -/
def cases (it : Possible) (check : Result → Truth) : Truth :=
  go it.branches
where
  go : List Candidate → Truth
    | [] => check it.last
    | branch :: rest => .choose branch.whenever (check (.ok branch.value)) (go rest)

/-- Whether a decision has this value, in a single case. -/
def isSame (value : Value) : Result → Truth
  | .ok other => .known (other == value)
  | .err why => .openTo (.of why)

/-- How to get down to a single value. -/
def toOne : Possible → Next
  | ⟨branches, last⟩ => go last branches
where
  go (last : Result) : List Candidate → Next
    | [] =>
      match last with
      | .ok _ => .done
      | .err why => .of why
    | branch :: rest =>
      -- As long as this value is possible, the rest has to come to the same.
      let same : Next :=
        match cases ⟨rest, last⟩ (isSame branch.value) with
        | .yes => .done
        | .no => .stuck
        | .unknown it => it.toHold
      (branch.whenever.toHold.or same).or (branch.whenever.toNotHold.and (go last rest))

/-- The value if there is only one, and otherwise why not. -/
def single (it : Possible) : Result :=
  match it.toOne with
  | .done => it.last
  | next => .err next.why

end Possible

/-! ### Rules -/

/-- What a comparison reads: a field, or something else that is looked up, or a decision. -/
inductive Ref
  | fact (number : Nat)
  | node (number : Nat)
  deriving DecidableEq, Repr, Inhabited

/-- A comparison with something fixed. -/
inductive Check
  /-- With a number: what to make of less, the same, and more. -/
  | number (op : Ordering → Bool) (limit : Nat)
  /-- What comes of any other comparison is taken as given: `none` where a recording leaves out
  what would be needed to tell. -/
  | other (holds : Value → Option Bool)

/-- A comparison of two things that are looked up. -/
inductive Compare
  | numbers (op : Ordering → Bool)
  | others (holds : Value → Value → Option Bool)

inductive Test
  | one (left : Ref) (check : Check)
  | two (left right : Ref) (check : Compare)

/-- `compare` -/
def Compare.holds : Compare → Value → Value → Option Bool
  | numbers op, .number a, .number b => some (op (compare a b))
  | numbers _, _, _ => none
  | others holds, a, b => holds a b

/-- `holds` -/
def Check.holds : Check → Value → Option Bool
  | number op limit, it => (Compare.numbers op).holds it (.number limit)
  | other holds, it => holds it

/-- Lists of conditions are written as nested pairs. -/
inductive Cond
  /-- `all()` of nothing. -/
  | top
  | test (it : Test)
  | not (it : Cond)
  | all (a b : Cond)
  | any (a b : Cond)

structure Branch where
  whenever : Cond
  value : Value

structure Decision where
  /-- What it `requires`: of each group of facts, one has to be known. -/
  needs : List (List Nat)
  branches : List Branch
  /-- What its question passes on, if it has one: only what the model may see. -/
  question : Option (List Ref)

inductive Action
  | filter (hideUnknown : Bool)
  | pin
  | highlight
  /-- Gather evidence. -/
  | gather

structure Rule where
  condition : Cond
  action : Action

structure Program where
  decisions : List Decision
  rules : List Rule

def Ref.nodes : Ref → List Nat
  | fact _ => []
  | node number => [number]

/-- `Test::nodes` -/
def Test.nodes : Test → List Nat
  | one left _ => left.nodes
  | two left right _ => left.nodes ++ right.nodes

/-- The decisions a condition names, in the order they are written. -/
def Cond.nodes : Cond → List Nat
  | top => []
  | test it => it.nodes
  | not it => it.nodes
  | all a b => a.nodes ++ b.nodes
  | any a b => a.nodes ++ b.nodes

/-! ### `scene.rs` -/

inductive Fact
  | known (value : Value)
  /-- The window has no such thing. -/
  | absent
  /-- It may have it, but there is no telling. -/
  | lost
  deriving DecidableEq, Repr, Inhabited

/-- A decision as it currently stands. -/
structure Standing where
  possible : Possible
  /-- What is possible as long as answers that nothing backs do not count, where that makes a
  difference. -/
  strict : Option Possible
  result : Result
  deriving Repr

/-- A decision without a value. -/
def Standing.nothing : Standing := ⟨⟨[], .err .missing⟩, none, .err .missing⟩

/-- `Standing::to_be_sure`: how to find out that it comes to the same without the answers that
nothing backs, to the same value or to none. -/
def Standing.toBeSure (it : Standing) : Next :=
  match (it.strict.getD it.possible).toOne with
  | .done | .stuck => .done
  | .doubt (some step) => .first step
  | next => next

instance : Inhabited Standing := ⟨.nothing⟩

/-- One situation as conditions see it. -/
structure Scene where
  facts : Nat → Fact
  nodes : Nat → Standing
  /-- Combinations of values that one condition is looked at for, at most. -/
  limit : Option Nat
  /-- Leave out answers that nothing backs. -/
  strict : Bool := false
  /-- Decisions taken to have one of their values, or any. The latest comes first. -/
  assumed : List (Nat × Result) := []

namespace Scene

/-- The strict reading of a decision, where it is wanted and differs. -/
def strictly? (s : Scene) (node : Nat) : Option Possible :=
  if s.strict then (s.nodes node).strict else none

/-- `Scene::cases` -/
def cases (s : Scene) (node : Nat) (check : Result → Truth) : Truth :=
  match (s.nodes node).result, s.strictly? node with
  | .ok value, none => check (.ok value)
  | _, strict =>
    match (strict.getD (s.nodes node).possible).cases check with
    | .unknown it => .unknown { it with causes := node :: it.causes }
    | known => known

/-- `Scene::each`: compare something with whatever `check` stands for. -/
def each (s : Scene) (what : Ref) (check : Value → Truth) : Truth :=
  match what with
  | .fact number =>
    match s.facts number with
    | .known value => check value
    | .absent => .absent
    | .lost => .openTo .stuck
  | .node number =>
    match s.assumed.lookup number with
    | some it => case it
    | none => s.cases number case
where
  case : Result → Truth
    | .ok value => check value
    | .err why => .openTo (.of why)

/-- What a comparison gives. If there is no telling, that is due to its first side. -/
def decided (left : Ref) : Option Bool → Truth
  | some outcome => .known outcome
  | none => .unknown { Unknown.openTo .stuck with causes := left.nodes }

/-- `Scene::test` -/
def test (s : Scene) : Test → Truth
  | .one left check => s.each left fun a => decided left (check.holds a)
  | .two left right check =>
    s.each left fun a => s.each right fun b => decided left (check.holds a b)

/-- `Scene::combine` -/
def combine (s : Scene) : Cond → Truth
  | .top => .yes
  | .test it => s.test it
  | .not it => (s.combine it).negate
  | .all a b => (s.combine a).and (s.combine b)
  | .any a b => (s.combine a).or (s.combine b)

/-- How many cases there are for a decision. -/
def width (s : Scene) (node : Nat) : Nat :=
  ((s.strictly? node).getD (s.nodes node).possible).branches.length + 1

/-- Whether there is more than one. -/
def several (s : Scene) (node : Nat) : Bool := s.width node > 1

/-- What of a list comes again, in the order of the second time. -/
def again (nodes : List Nat) : List Nat := go nodes [] []
where
  go : List Nat → List Nat → List Nat → List Nat
    | [], _, found => found
    | node :: rest, seen, found =>
      if seen.contains node && !found.contains node then go rest seen (found ++ [node])
      else go rest (node :: seen) found

/-- `Scene::named_twice`, among those that stand in the way. -/
def namedTwice (s : Scene) (condition : Cond) (causes : List Nat) : List Nat :=
  let nodes := again (condition.nodes.filter fun node => s.several node && causes.contains node)
  let total := (nodes.map s.width).foldl (· * ·) 1
  match s.limit with
  | some limit => if total > limit then [] else nodes
  | none => nodes

/-- `Scene::case_by_case` -/
def caseByCase (condition : Cond) (s : Scene) : List Nat → Truth
  | [] => s.combine condition
  | node :: rest =>
    s.cases node fun it =>
      caseByCase condition { s with assumed := (node, it) :: s.assumed } rest

/-- `Scene::eval` -/
def eval (s : Scene) (condition : Cond) : Truth :=
  match s.combine condition with
  | .unknown it =>
    match s.namedTwice condition it.causes with
    | [] => .unknown it
    | nodes => s.caseByCase condition nodes
  | known => known

/-- `Scene::strictly` -/
def strictly (s : Scene) : Scene := { s with strict := true }

/-- `Scene::read`, for the inputs of a question. -/
def read (s : Scene) : Ref → Result
  | .fact number =>
    match s.facts number with
    | .known value => .ok value
    | _ => .err .missing
  | .node number => (s.nodes number).result

end Scene

/-! ### Decisions -/

/-- Where a question stands. -/
inductive Reply
  /-- `backed`: the record of whoever gave it lets it hide windows. -/
  | answered (value : Value) (backed : Bool)
  /-- There was an attempt and no answer, or there will be none. -/
  | nothing
  | waiting (request : Nat)
  | unasked
  deriving DecidableEq, Repr, Inhabited

/-- What a question passes on, a value or nothing for each input. -/
abbrev Shown := List (Option Value)

/-- What has been asked and answered: by decision and by what its question passes on. -/
abbrev Ledger := Nat → Shown → Reply

/-- What `Scene::pose` fills in. -/
structure Posed where
  answer : Result
  backed : Bool := true
  /-- How to find out that it would be the same question without the answers that nothing
  backs. -/
  sure : Next := .done
  /-- The question itself, once its inputs are settled. -/
  shown : Option Shown := none
  deriving Repr, Inhabited

namespace Scene

/-- What has to be settled before the question can be put: everything that has to be asked, or
the first thing to wait for. -/
def blocked (read : List Result) : Option Why :=
  let wants := read.flatMap fun
    | .err (.idle nodes) => nodes
    | _ => []
  let waiting := read.findSome? fun
    | .err (.pending request) => some request
    | _ => none
  match wants with
  | [] => waiting.map .pending
  | wants => some (.idle wants)

def value? : Result → Option Value
  | .ok value => some value
  | .err _ => none

/-- That all of these come to the same without the answers that nothing backs. -/
def toBeSure (s : Scene) (nodes : List Nat) : Next :=
  nodes.foldl (fun all node => all.and (s.nodes node).toBeSure) .done

/-- `Scene::pose` with `Scene::project` -/
def pose (s : Scene) (ledger : Ledger) (id : Nat) (inputs : List Ref) : Posed :=
  let read := inputs.map s.read
  let sure := s.toBeSure (inputs.flatMap Ref.nodes)
  let shown := read.map value?
  match blocked read with
  | some why => { answer := .err why, sure }
  | none =>
    if shown.all (·.isNone) then { answer := .err .missing, sure }
    else
      let shown? := some shown
      match ledger id shown with
      | .answered value backed => { answer := .ok value, backed, sure, shown := shown? }
      | .nothing => { answer := .err .missing, sure, shown := shown? }
      | .waiting request => { answer := .err (.pending request), sure, shown := shown? }
      | .unasked => { answer := .err (.idle [id]), sure, shown := shown? }

end Scene

/-- `Standing::strict_answer`: what the question comes to without the answers that nothing
backs. -/
def Posed.strictAnswer (it : Posed) : Result :=
  match it.answer, it.backed, it.sure with
  | .ok _, false, _ => .err (.doubt none)
  | _, _, .doubt _ => .err (.doubt none)
  | _, _, .stuck => .err (.doubt none)
  | .ok _, _, .first step => .err (Next.first step).why
  -- This one has no answer, but another one might have.
  | .err .missing, _, .first step => .err (.doubt (some step))
  | answer, _, _ => answer

/-- A branch, and what its condition comes to. -/
structure Tried where
  whenever : Truth
  value : Value

/-- `Scene::branches`: the branches that may hold, down to the first one that does. If none
does, the answer is what comes after them. -/
def possible (answer : Result) : List Tried → Possible
  | [] => ⟨[], answer⟩
  | branch :: rest =>
    match branch.whenever with
    | .yes => ⟨[], .ok branch.value⟩
    | .no => possible answer rest
    | .unknown it =>
      let after := possible answer rest
      if it.mayHold then ⟨⟨branch.value, it⟩ :: after.branches, after.last⟩ else after

namespace Scene

def try? (s : Scene) (branches : List Branch) : List Tried :=
  branches.map fun it => ⟨s.eval it.whenever, it.value⟩

def isKnown (s : Scene) (fact : Nat) : Bool :=
  match s.facts fact with
  | .known _ => true
  | _ => false

def meets (s : Scene) (needs : List (List Nat)) : Bool :=
  needs.all fun facts => facts.any s.isKnown

/-- What becomes of the question of a decision, if it is put. -/
def question (s : Scene) (ledger : Ledger) (id : Nat) (it : Decision) : Posed :=
  match it.question with
  | some inputs => s.pose ledger id inputs
  | none => { answer := .err .missing }

/-- `Scene::decide` and `Scene::doubt`. The decisions it uses must be up to date. -/
def decide (s : Scene) (ledger : Ledger) (id : Nat) (it : Decision) : Standing :=
  if s.meets it.needs then
    let posed := s.question ledger id it
    let possible := Wminspect.possible posed.answer (s.try? it.branches)
    let result := possible.single
    let strict := Wminspect.possible posed.strictAnswer (s.strictly.try? it.branches)
    { possible
      result
      strict := if value? result != none && strict.single == result then none else some strict }
  else .nothing

end Scene

/-- What there is to know when a window is looked at. -/
structure Situation where
  facts : Nat → Fact
  ledger : Ledger
  limit : Option Nat

namespace Situation

def scene (it : Situation) (nodes : Array Standing) : Scene :=
  { facts := it.facts, nodes := fun node => nodes.getD node .nothing, limit := it.limit }

/-- What decisions come to, each after the ones it uses. -/
def standings (it : Situation) (decisions : List Decision) : Array Standing :=
  decisions.foldl (init := #[]) fun nodes decision =>
    nodes.push ((it.scene nodes).decide it.ledger nodes.size decision)

/-- The scene in which a decision is worked out: with the ones before it. -/
def before (it : Situation) (program : Program) (node : Nat) : Scene :=
  it.scene (it.standings (program.decisions.take node))

/-- The situation with all decisions of a program. -/
def after (it : Situation) (program : Program) : Scene :=
  it.scene (it.standings program.decisions)

end Situation

/-! ### `engine.rs` -/

/-- `weigh`: what a rule makes of a window. -/
def Scene.weigh (s : Scene) (rule : Rule) : Truth :=
  let truth := s.eval rule.condition
  match rule.action with
  | .filter _ => truth.failingOnlyIf (s.strictly.eval rule.condition)
  | _ => truth

/-- What the rules say about a window, by the numbers of rules. -/
structure Ruling where
  hiddenBy : Option Nat := none
  /-- Filters without a result, and whether answers can still settle them. -/
  undecided : List (Nat × Bool) := []
  pinnedBy : Option Nat := none
  highlightedBy : Option Nat := none
  evidence : List (Nat × Option Bool) := []
  wants : List Nat := []
  deriving Repr, Inhabited

/-- `Next::wants` -/
def Next.wants : Next → List Nat
  | first (.ask nodes) => nodes
  | _ => []

/-- What to ask so that it holds. -/
def Truth.wantsToHold : Truth → List Nat
  | unknown it => it.toHold.wants
  | _ => []

/-- Whether a filter leaves out a window that it comes to this for. -/
def Truth.isOut (hideUnknown : Bool) : Truth → Bool
  | yes => false
  | no => true
  | unknown _ => hideUnknown

/-- For an unknown, whether answers can still settle it. -/
def Truth.open? : Truth → Option Bool
  | unknown it => some it.canChange
  | _ => none

def Truth.known? : Truth → Option Bool
  | yes => some true
  | no => some false
  | unknown _ => none

/-- The filters among rules that come to this, by number, and whether they leave out what is
unknown. -/
def filters (rules : List (Action × Truth)) : List (Nat × Bool × Truth) :=
  rules.zipIdx.filterMap fun
    | ((.filter hide, truth), number) => some (number, hide, truth)
    | _ => none

def Action.isPin : Action → Bool
  | pin => true
  | _ => false

def Action.isHighlight : Action → Bool
  | highlight => true
  | _ => false

def Action.isGather : Action → Bool
  | gather => true
  | _ => false

/-- The rules with some other action, by number. -/
def chosen (kind : Action → Bool) (rules : List (Action × Truth)) : List (Nat × Truth) :=
  rules.zipIdx.filterMap fun ((action, truth), number) =>
    if kind action then some (number, truth) else none

/-- The first one that holds. -/
def holding (rules : List (Nat × Truth)) : Option Nat :=
  (rules.find? fun (_, truth) => truth matches .yes).map (·.1)

/-- What the filters come to together. -/
def together (rules : List (Nat × Bool × Truth)) : Truth :=
  .all (rules.map fun (_, hide, truth) => if hide then truth.orFalse else truth)

/-- What to ask so that one of them holds. -/
def wantsOne (rules : List (Nat × Truth)) : List Nat :=
  (Truth.any (rules.map (·.2))).wantsToHold

/-- `Engine::judge`, once it is known what each rule comes to. Evidence is gathered for every
window, while the other rules only matter for those that are listed. -/
def judge (rules : List (Action × Truth)) (listed : Bool) : Ruling :=
  let evidence := chosen Action.isGather rules
  let ruling : Ruling := {
    evidence := evidence.map fun (number, truth) => (number, truth.known?)
    wants := evidence.flatMap fun (_, truth) => truth.wantsToHold }
  if listed then
    let filters := filters rules
    let pins := chosen Action.isPin rules
    let highlights := chosen Action.isHighlight rules
    let marks := wantsOne pins ++ wantsOne highlights
    { ruling with
      hiddenBy := (filters.find? fun (_, hide, truth) => truth.isOut hide).map (·.1)
      undecided := filters.filterMap fun (number, _, truth) => truth.open?.map (number, ·)
      pinnedBy := holding pins
      highlightedBy := holding highlights
      wants := ruling.wants ++ match together filters with
        | .no => []
        | .yes => marks
        | .unknown it => if it.canChange then it.toTell.wants else marks }
  else ruling

/-- `Engine::judge` -/
def Scene.judge (s : Scene) (rules : List Rule) (listed : Bool) : Ruling :=
  Wminspect.judge (rules.map fun rule => (rule.action, s.weigh rule)) listed

end Wminspect
