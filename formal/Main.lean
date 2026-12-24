import Wminspect

/-!
Reads cases that the engine has written (`src/runtime/formal.rs` says how) and prints what the
model makes of them, in the same words as the engine. `compare.sh` compares the two.
-/

open Wminspect

/-! ### Reading -/

/-- The words that are left of a line. -/
abbrev Reader := StateT (List String) (Except String)

def fail {α : Type} (what : String) : Reader α := fun words =>
  .error s!"{what} instead of {words.take 5}"

def word : Reader String := do
  match ← get with
  | [] => fail "a word"
  | first :: rest => set rest; return first

def toNumber (text : String) : Reader Nat :=
  match text.toNat? with
  | some number => return number
  | none => fail s!"a number, not {text}"

def number : Reader Nat := word >>= toNumber

def times {α : Type} (count : Nat) (one : Reader α) : Reader (List α) := do
  let mut found := #[]
  for _ in [0:count] do found := found.push (← one)
  return found.toList

def list {α : Type} (one : Reader α) : Reader (List α) := do times (← number) one

def ref : Reader Ref := do
  let text ← word
  let number ← toNumber (text.drop 1).toString
  if text.startsWith "f" then return .fact number
  if text.startsWith "d" then return .node number
  fail "a fact or a decision"

/-- How a comparison turns out, by the numbers of values. -/
inductive Check
  | one (check : Value → Option Bool)
  | two (check : Value → Value → Option Bool)

def outcome : Char → Option Bool
  | 'y' => some true
  | 'n' => some false
  | _ => none

/-- Where each value is in a list. -/
def positions (values : List Nat) : Array (Option Nat) :=
  let size := values.foldl (fun most it => max most (it + 1)) 0
  values.zipIdx.foldl (init := .replicate size none) fun found (value, position) =>
    found.set! value (some position)

/-- The rest of a line, without any if there was nothing to compare. -/
def outcomes : Reader (Array (Option Bool)) := do
  let words ← get
  set ([] : List String)
  return (words.flatMap (·.toList.map outcome)).toArray

def check : Reader Check := do
  let isOne := (← word) == "one"
  let rows := positions (← list number)
  if isOne then
    let found ← outcomes
    return .one fun a => do (found[← (rows[a]?).join]?).join
  else
    let columns ← list number
    let places := positions columns
    let found ← outcomes
    return .two fun a b => do
      (found[(← (rows[a]?).join) * columns.length + (← (places[b]?).join)]?).join

partial def condition (checks : Array Check) : Reader Cond := do
  match ← word with
  | "true" => return .top
  | "not" => return .not (← condition checks)
  | "all" => return .all (← condition checks) (← condition checks)
  | "any" => return .any (← condition checks) (← condition checks)
  | "test" =>
    match checks[← number]? with
    | some (.one check) => return .test (.one (← ref) check)
    | some (.two check) => return .test (.two (← ref) (← ref) check)
    | none => fail "a check"
  | _ => fail "a condition"

def decision (checks : Array Check) : Reader Decision := do
  let fact := do
    match ← ref with
    | .fact number => return number
    | .node _ => fail "a fact"
  let needs ← list (list fact)
  let branches ← list do
    let value ← number
    return { value, whenever := ← condition checks }
  let question ← match ← word with
    | "ask" => some <$> list ref
    | _ => pure none
  return { needs, branches, question }

def rule (checks : Array Check) : Reader Rule := do
  let action ← match ← word with
    | "filter" => pure (.filter false)
    | "filter-hide" => pure (.filter true)
    | "pin" => pure .pin
    | "highlight" => pure .highlight
    | "gather" => pure .gather
    | _ => fail "an action"
  return { action, condition := ← condition checks }

def fact : Reader Fact := do
  match ← word with
  | "absent" => return .absent
  | "lost" => return .lost
  | text => return .known (← toNumber text)

def reply : Reader Reply := do
  let text ← word
  let rest := (text.drop 1).toString
  match text with
  | "none" => return .nothing
  | "idle" | "-" => return .unasked
  | _ =>
    if text.startsWith "=" then return .answered (← toNumber rest) true
    if text.startsWith "~" then return .answered (← toNumber rest) false
    if text.startsWith "wait" then return .waiting (← toNumber (text.drop 4).toString)
    fail "a reply"

/-! ### Writing -/

def join (words : List String) (between : String) : String := between.intercalate words

def showStep : Step → String
  | .wait request => s!"wait{request}"
  | .ask nodes => "ask" ++ join (nodes.map (s!".{·}")) ""

def showNext : Next → String
  | .done => "+"
  | .first step => showStep step
  | .doubt step => "~" ++ (step.map showStep).getD ""
  | .stuck => "-"

def showResult : Result → String
  | .ok value => s!"={value}"
  | .err why => showNext (.of why)

def showUnknown (it : Unknown) : String :=
  let steps := [it.toHold, it.toFail, it.toNotHold, it.toNotFail]
  "?" ++ join (steps.map showNext) ":"

def showTruth : Truth → String
  | .yes => "yes"
  | .no => "no"
  | .unknown it => showUnknown it

def showPossible (it : Possible) : String :=
  let branches := it.branches.map fun it => s!"{it.value}{showUnknown it.whenever} "
  s!"[{join branches ""}{showResult it.last}]"

def showStanding (it : Standing) (question : Option Shown) (inputs : List Ref) : String :=
  let strict := showPossible (it.strict.getD it.possible)
  let known := s!"d {showResult it.result} {showPossible it.possible} {strict}"
  match question with
  | none => known
  | some shown =>
    let inputs := (inputs.zip shown).map fun
      | (_, none) => " -"
      | (.fact _, some _) => " +"
      | (.node _, some value) => s!" {value}"
    known ++ " asks" ++ join inputs ""

def showRuling (it : Ruling) : String :=
  let rule := fun | none => "-" | some number => toString number
  let undecided := it.undecided.map fun (_, canChange) => if canChange then " open" else " stuck"
  let evidence := it.evidence.map fun (number, holds) =>
    let holds := match holds with
      | none => "open"
      | some holds => if holds then "yes" else "no"
    s!" {number}:{holds}"
  s!"hidden {rule it.hiddenBy} pinned {rule it.pinnedBy} highlighted {rule it.highlightedBy} " ++
    s!"undecided{join undecided ""} evidence{join evidence ""} " ++
    s!"wants{join (it.wants.map (s!" {·}")) ""}"

/-! ### Running -/

/-- What has been read of a program so far. -/
structure State where
  checks : Array Check := #[]
  decisions : Array Decision := #[]
  rules : Array Rule := #[]
  looks : Nat := 0

def look (state : State) (facts : Array Fact) (replies : Array Reply) (listed : Bool) :
    Array String :=
  let program := { decisions := state.decisions.toList, rules := state.rules.toList }
  let situation : Situation := {
    facts := fun number => facts.getD number .lost
    ledger := fun id _ => replies.getD id .unasked
    limit := some 1000 }
  let nodes := situation.standings program.decisions
  let scene := situation.after program
  -- The question of a decision, as it was when the decision was worked out.
  let shown (id : Nat) (it : Decision) : Option Shown :=
    let before := situation.scene (nodes.take id)
    if before.meets it.needs && !holds (before.strictly.try? it.branches) then
      (before.question situation.ledger id it).shown
    else none
  let decisions := (program.decisions.zipIdx.map fun (it, id) =>
    showStanding (nodes.getD id .nothing) (shown id it) (it.question.getD []))
  let rules := program.rules.map fun it => s!"r {showTruth (scene.weigh it)}"
  (decisions ++ rules ++ [showRuling (scene.judge program.rules listed)]).toArray
where
  /-- Whether a branch holds. -/
  holds (tried : List Tried) : Bool := tried.any fun it => it.whenever matches .yes

def line (state : State) (text : String) : Except String (State × Array String) := do
  let words := (text.splitOn " ").filter (· ≠ "")
  let run {α : Type} (reader : Reader α) (words : List String) : Except String α := do
    let (found, rest) ← reader.run words
    if rest.isEmpty then return found else throw s!"left over: {rest}"
  match words with
  | [] => return (state, #[])
  | "program" :: _ => return ({}, #[text])
  | "check" :: words =>
    return ({ state with checks := state.checks.push (← run check words) }, #[])
  | "decision" :: words =>
    let it ← run (decision state.checks) words
    return ({ state with decisions := state.decisions.push it }, #[])
  | "rule" :: words =>
    let it ← run (rule state.checks) words
    return ({ state with rules := state.rules.push it }, #[])
  | "look" :: listed :: words =>
    let count := words.length - state.decisions.size
    let (facts, rest) ← (times count fact).run words
    let replies ← run (times state.decisions.size reply) rest
    let state := { state with looks := state.looks + 1 }
    let results := look state facts.toArray replies.toArray (listed == "1")
    return (state, #[s!"look {state.looks}"] ++ results)
  | first :: _ => throw s!"unexpected {first}"

partial def loop (input output : IO.FS.Stream) (state : State) (number : Nat) : IO UInt32 := do
  let text ← input.getLine
  if text.isEmpty then
    output.flush
    return 0
  match line state text.trimAsciiEnd.toString with
  | .ok (state, results) =>
    for result in results do output.putStrLn result
    loop input output state (number + 1)
  | .error message =>
    IO.eprintln s!"line {number}: {message}"
    return 2

def main : IO UInt32 := do loop (← IO.getStdin) (← IO.getStdout) {} 1
