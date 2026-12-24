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

/-- What follows this beginning, if the word has it. -/
def after (text beginning : String) : Option String :=
  if text.startsWith beginning then some (text.drop beginning.length).toString else none

def ref : Reader Ref := do
  let text ← word
  if let some rest := after text "f" then return .fact (← toNumber rest)
  if let some rest := after text "d" then return .node (← toNumber rest)
  fail "a fact or a decision"

def toValue (text : String) : Reader Value := do
  if let some rest := after text "#" then return .number (← toNumber rest)
  if let some rest := after text "v" then return .other (← toNumber rest)
  fail s!"a value, not {text}"

def value : Reader Value := word >>= toValue

def op : Reader (Ordering → Bool) := do
  match ← word with
  | "=" => return Ordering.isEq
  | "<>" => return Ordering.isNe
  | "<" => return Ordering.isLT
  | "<=" => return Ordering.isLE
  | ">" => return Ordering.isGT
  | ">=" => return Ordering.isGE
  | _ => fail "a sign"

/-- What the engine has found out about a comparison. -/
inductive Known
  | one (check : Check)
  | two (check : Compare)

def outcome : Char → Option Bool
  | 'y' => some true
  | 'n' => some false
  | _ => none

/-- The rest of a line, without any if there was nothing to compare. -/
def outcomes : Reader (Array (Option Bool)) := do
  let words ← get
  set ([] : List String)
  return (words.flatMap (·.toList.map outcome)).toArray

def check : Reader Known := do
  match ← word with
  | "number" =>
    let op ← op
    match ← value with
    | .number limit => return .one (.number op limit)
    | .other _ => fail "a limit"
  | "numbers" => return .two (.numbers (← op))
  | "one" =>
    let rows ← list value
    let found ← outcomes
    return .one (.other fun a => do (← found[← rows.idxOf? a]?))
  | "two" =>
    let rows ← list value
    let columns ← list value
    let found ← outcomes
    return .two (.others fun a b => do
      (← found[(← rows.idxOf? a) * columns.length + (← columns.idxOf? b)]?))
  | _ => fail "a comparison"

partial def condition (checks : Array Known) : Reader Cond := do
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

def decision (checks : Array Known) : Reader Decision := do
  let fact := do
    match ← ref with
    | .fact number => return number
    | .node _ => fail "a fact"
  let needs ← list (list fact)
  let branches ← list do
    let value ← value
    return { value, whenever := ← condition checks }
  let question ← match ← word with
    | "ask" => some <$> list ref
    | _ => pure none
  return { needs, branches, question }

def rule (checks : Array Known) : Reader Rule := do
  let action ← match ← word with
    | "filter" => pure (.filter false)
    | "filter-hide" => pure (.filter true)
    | "pin" => pure .pin
    | "highlight" => pure .highlight
    | "gather" => pure .gather
    | _ => fail "an action"
  return { action, condition := ← condition checks }

def toFact (text : String) : Reader Fact := do
  match text with
  | "absent" => return .absent
  | "lost" => return .lost
  | text => return .known (← toValue text)

/-- Something with a `-` if it is not there. -/
def orNone {α : Type} (one : String → Reader α) : Reader (Option α) := do
  match ← word with
  | "-" => return none
  | text => some <$> one text

/-- Whose events a number is about. -/
inductive Whose
  | anybody
  | own
  | previous

/-- Where a fact comes from, before it is known which window it is about. -/
inductive Origin
  | given
  | recent (what : Measure) (whose : Whose) (kind : Option String) (last : Time)

def origin : Reader Origin := do
  match ← word with
  | "given" => return .given
  | "recent" =>
    let what ← match ← word with
      | "count" => pure .count
      | "distinct" => pure .distinctSizes
      | "reversals" => pure .sizeReversals
      | _ => fail "a measure"
    let whose ← match ← word with
      | "any" => pure .anybody
      | "own" => pure .own
      | "previous" => pure .previous
      | _ => fail "whose events"
    let kind ← word
    return .recent what whose (if kind == "*" then none else some kind) (← number)
  | _ => fail "a source"

def Whose.windows (own previous : Option Nat) : Whose → Option (Option Nat)
  | .anybody => none
  | .own => some own
  | .previous => some previous

/-- What a look says about a fact. A number of events is for the model to count. -/
def source (own previous : Option Nat) : Origin → Reader Source
  | .given => do
    let text ← word
    if let some start := after text "since" then return .since (← toNumber start)
    return .given (← toFact text)
  | .recent what whose kind last =>
    match whose, whose.windows own previous with
    -- Nobody knows of an earlier window, or there is no window to speak of.
    | .previous, some none => return .given .lost
    | _, some none => return .given .absent
    | _, whose => return .recent what { whose, kind, last }

/-- Where a question stands, and when it can be put if it waits for that. -/
def entry : Reader (Option Entry × Option Time) := do
  let text ← word
  match text with
  | "none" => return (some (.settled .nothing), none)
  | "idle" | "-" => return (none, none)
  | _ =>
    if let some at' := after text "none@" then return (some (.failed 0 (some (← toNumber at'))), none)
    if let some at' := after text "idle@" then return (none, some (← toNumber at'))
    if let some rest := after text "=" then return (some (.settled (.answered (← toValue rest) true)), none)
    if let some rest := after text "~" then
      return (some (.settled (.answered (← toValue rest) false)), none)
    if let some rest := after text "wait" then return (some (.asked (← toNumber rest) 0), none)
    fail "a reply"

def turn : Reader Turn := do
  match ← word with
  | "ask" => return .ask (← number)
  | "answer" =>
    match ← entry with
    | (some (.settled reply), _) => return .answer reply
    | _ => fail "an answer"
  | "fail" => return .fail (← number) ((← number) == 1)
  | "cancel" => return .cancel (← number)
  | _ => fail "a turn"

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

def showValue : Value → String
  | .number it => s!"#{it}"
  | .other name => s!"v{name}"

def showResult : Result → String
  | .ok value => s!"={showValue value}"
  | .err why => showNext (.of why)

def showUnknown (it : Unknown) : String :=
  let steps := [it.toHold, it.toFail, it.toNotHold, it.toNotFail]
  "?" ++ join (steps.map showNext) ":"

def showTruth : Truth → String
  | .yes => "yes"
  | .no => "no"
  | .unknown it => showUnknown it

def showPossible (it : Possible) : String :=
  let branches := it.branches.map fun it => s!"{showValue it.value}{showUnknown it.whenever} "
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
      | (.node _, some value) => s!" {showValue value}"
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

def showFact : Fact → String
  | .known value => showValue value
  | .absent => "absent"
  | .lost => "lost"

def showTime (at' : Option Time) : String := (at'.map toString).getD "-"

/-- The first of these times. -/
def showFirst (times : List Time) : String := showTime times.min?

def showReply : Reply → String
  | .answered value backed => (if backed then "=" else "~") ++ showValue value
  | .nothing => "none"
  | .waiting request => s!"wait{request}"
  | .unasked => "idle"

/-! ### Running -/

structure Block where
  kind : String
  condition : Cond

/-- What has been read of a program so far. -/
structure State where
  checks : Array Known := #[]
  origins : Array Origin := #[]
  decisions : Array Decision := #[]
  rules : Array Rule := #[]
  blocks : Array Block := #[]
  /-- What has happened, the latest first. -/
  events : List Event := []
  /-- How wide and how high each window is. -/
  sizes : List (Nat × Fact × Fact) := []
  /-- When conditions of blocks have held, by the windows they are about. -/
  held : List (List (Option (Option Nat)) × Time) := []
  /-- What is remembered of a question. -/
  entry : Option Entry := none
  looks : Nat := 0

def State.lull (state : State) (sources : Array Source) (entries : Array (Option Entry)) : Lull where
  sources number := sources.getD number (.given .lost)
  events := state.events.reverse
  upto := (state.events.head?.map (·.id)).getD 0
  entries id _ := (entries.getD id none)
  spent := false
  limit := some 1000

/-- Something happens. Sizes are only told when they change. -/
def State.happens (state : State) (event : Event) (width height : Option Fact) : State :=
  let size := do state.sizes.lookup (← event.window)
  let (size, sizes) := match event.window with
    | none => (none, state.sizes)
    | some window =>
      -- Such an event tells nothing about the window itself.
      if event.kind == "active_window_changed" then (size, state.sizes)
      else
        let (oldWidth, oldHeight) := size.getD (.lost, .lost)
        let size := (width.getD oldWidth, height.getD oldHeight)
        (some size, (window, size) :: state.sizes.filter (·.1 != window))
  { state with events := { event with size } :: state.events, sizes }

/-- `Engine::walk`, for a block with a single condition and an action. -/
def State.runs (state : State) (block : Block) (event : Event) (previous : Option Nat) :
    Except String (State × Truth × Bool) := do
  let sources ← state.origins.toList.mapM (source event.window previous) |>.run' []
  let lull := state.lull sources.toArray #[]
  let truth := ((lull.situation event.time).scene #[]).eval block.condition
  match truth with
  | .yes =>
    let facts : List Nat := block.condition.tests.flatMap fun
      | .one (.fact left) _ => [left]
      | .two (.fact left) (.fact right) _ => [left, right]
      | _ => []
    let queries := facts.filterMap fun number =>
      match state.origins.getD number .given with
      | .recent _ whose _ last => some (whose.windows event.window previous, last)
      | _ => none
    match (queries.map (·.2)).max? with
    | none => return (state, truth, true)
    | some last =>
      let whose := queries.map (·.1)
      let held := state.held.filterMap fun (other, time) => if other == whose then some time else none
      let state := { state with held := (whose, event.time) :: state.held }
      return (state, truth, isFirst last held event.time)
  | _ => return (state, truth, false)

def look (state : State) (lull : Lull) (now : Time) (ready : Array (Option Time)) (listed : Bool) :
    Array String :=
  let program := { decisions := state.decisions.toList, rules := state.rules.toList }
  let situation := lull.situation now
  let scene := situation.after program
  -- What a clock says and how many events there are.
  let times := state.origins.toList.zipIdx.filterMap fun (_, number) =>
    match lull.sources number with
    | .given _ => none
    | _ => some (" " ++ showFact (lull.fact now number))
  let decisions := program.decisions.zipIdx.map fun (it, id) =>
    let before := situation.before program id
    let shown := if before.poses it then (before.question situation.ledger id it).shown else none
    let line := showStanding (scene.nodes id) shown (it.question.getD [])
    let wakes := showFirst (lull.decisionWakes now before it)
    s!"{line} until {wakes} {showTime (lull.retry now before id it)}"
  let rules := program.rules.map fun it =>
    s!"r {showTruth (scene.weigh it)} until {showFirst (lull.wakesOf now it.condition)}"
  let ruling := scene.judge program.rules listed
  -- New questions wait for a moment.
  let settles := ruling.wants.filterMap fun id => (ready.getD id none).filter (now < ·)
  let wakes := showFirst (lull.alarms program listed now ++ settles)
  -- The proofs about time take this for granted, and the engine never says so.
  let usual := if lull.Usual program now then "" else " unusual"
  (#[s!"look {state.looks}{join times ""}"] ++ decisions ++ rules).push
    s!"{showRuling ruling} until {wakes}{usual}"

def line (state : State) (text : String) : Except String (State × Array String) := do
  let words := (text.splitOn " ").filter (· ≠ "")
  let run {α : Type} (reader : Reader α) (words : List String) : Except String α := do
    let (found, rest) ← reader.run words
    if rest.isEmpty then return found else throw s!"left over: {rest}"
  match words with
  | [] => return (state, #[])
  | "program" :: _ => return ({}, #[text])
  | "fact" :: words =>
    return ({ state with origins := state.origins.push (← run origin words) }, #[])
  | "check" :: words =>
    return ({ state with checks := state.checks.push (← run check words) }, #[])
  | "decision" :: words =>
    let it ← run (decision state.checks) words
    return ({ state with decisions := state.decisions.push it }, #[])
  | "rule" :: words =>
    let it ← run (rule state.checks) words
    return ({ state with rules := state.rules.push it }, #[])
  | "block" :: kind :: words =>
    let condition ← run (condition state.checks) words
    return ({ state with blocks := state.blocks.push { kind, condition } }, #[])
  | "event" :: words =>
    let read := do
      let id ← number
      let time ← number
      let kind ← word
      let window ← orNone toNumber
      let size := do
        match ← word with
        | "=" => return none
        | text => some <$> toFact text
      let width ← size
      let height ← size
      return ({ id, time, kind, window, size := none : Event }, width, height, ← orNone toNumber)
    let (event, width, height, previous) ← run read words
    let mut state := state.happens event width height
    let mut results := #[]
    for block in state.blocks do
      if block.kind == event.kind then
        let (next, truth, acts) ← state.runs block event previous
        state := next
        let word := if acts then "acts" else "rests"
        results := results.push s!"event {event.id} {showTruth truth} {word}"
    return (state, results)
  | "look" :: listed :: words =>
    let read := do
      let now ← number
      let window ← number
      let sources ← state.origins.mapM (source (some window) none)
      return (now, sources, ← times state.decisions.size entry)
    let (now, sources, entries) ← run read words
    let state := { state with looks := state.looks + 1 }
    let lull := state.lull sources (entries.map (·.1)).toArray
    return (state, look state lull now (entries.map (·.2)).toArray (listed == "1"))
  | "turn" :: words =>
    let (now, later, turn) ← run (do return (← number, ← number, ← turn)) words
    let entry := Entry.turn now state.entry turn
    let shown := [now, later].map fun time =>
      let (reply, again) := Entry.state false time entry
      s!" {showReply reply} {showTime again}"
    return ({ state with entry }, #["turn" ++ join shown ""])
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
