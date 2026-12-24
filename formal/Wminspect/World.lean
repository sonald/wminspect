import Wminspect.Decide

/-!
# What is known is the case

Rules have a plain meaning if everything is known: every field either has a value or is not
there, a decision has the value of its first branch that holds, or else what whoever is asked
says. The engine mostly knows less than that. Whatever it takes for certain nevertheless is so
in every world that agrees with what it knows.
-/

namespace Wminspect

/-- A way things can be. -/
structure World where
  /-- What the window has, and what it does not have. -/
  facts : Nat → Option Value
  /-- What whoever is asked would say about each decision. -/
  says : Nat → Value
  /-- How a comparison turns out where a recording leaves out what would be needed to tell. -/
  guess : Test → Value → Value → Bool

namespace World

def get (w : World) (values : Nat → Value) : Ref → Option Value
  | .fact number => w.facts number
  | .node number => some (values number)

/-- Whether a condition holds. A comparison with something that the window does not have does
not, and neither does its opposite. -/
def holds (w : World) (values : Nat → Value) : Cond → Option Bool
  | .top => some true
  | .test (.one left check) =>
    (w.get values left).map fun a => (check.holds a).getD (w.guess (.one left check) a a)
  | .test (.two left right check) =>
    (w.get values left).bind fun a => (w.get values right).map fun b =>
      (check.holds a b).getD (w.guess (.two left right check) a b)
  | .not it => (w.holds values it).map (!·)
  | .all a b =>
    match w.holds values a, w.holds values b with
    | some false, _ => some false
    | _, some false => some false
    | some true, some true => some true
    | _, _ => none
  | .any a b =>
    match w.holds values a, w.holds values b with
    | some true, _ => some true
    | _, some true => some true
    | some false, some false => some false
    | _, _ => none

/-- The value of a decision, given those of the ones before it. -/
def value (w : World) (values : Nat → Value) (id : Nat) (decision : Decision) : Value :=
  match decision.branches.find? fun it => w.holds values it.whenever == some true with
  | some it => it.value
  | none => w.says id

/-- The values of all decisions. -/
def values (w : World) (decisions : List Decision) : Array Value :=
  fold (fun values decision => w.value (values.getD · default) values.size decision) decisions

/-- Whether a condition holds, given a program. -/
def meets (w : World) (program : Program) (condition : Cond) : Option Bool :=
  w.holds ((w.values program.decisions).getD · default) condition

/-- It agrees with what is known: with every fact, and with the answers that count. -/
structure Fits (w : World) (it : Situation) (program : Program) (counts : Posed → Bool) : Prop where
  facts : ∀ number, match it.facts number with
    | .known value => w.facts number = some value
    | .absent => w.facts number = none
    | .lost => True
  answers : ∀ id decision, program.decisions[id]? = some decision →
    let posed := (it.before program id).question it.ledger id decision
    ∀ value, posed.answer = .ok value → counts posed = true → w.says id = value

/-- There is such a world, whatever the engine has seen. -/
theorem exists_fits (it : Situation) (program : Program) :
    ∃ w : World, w.Fits it program fun _ => true := by
  refine ⟨{
    facts := fun number => match it.facts number with
      | .known value => some value
      | _ => none
    says := fun id => match program.decisions[id]? with
      | some decision => match ((it.before program id).question it.ledger id decision).answer with
        | .ok value => value
        | .err _ => default
      | none => default
    guess := fun _ _ _ => false }, fun number => ?_, fun id decision known value answer _ => ?_⟩
  · cases known : it.facts number <;> simp [known]
  · simp only [known, answer]

theorem Fits.weaker {w : World} {it : Situation} {program : Program} {counts : Posed → Bool}
    (fits : w.Fits it program fun _ => true) : w.Fits it program counts :=
  ⟨fits.facts, fun id decision known value answer _ => fits.answers id decision known value answer rfl⟩

/-! ### The same by levels -/

/-- In the terms of the engine. -/
def truth : Option Bool → Truth
  | some it => .known it
  | none => .absent

theorem good_truth (it : Option Bool) : (truth it).Good := by
  cases it with
  | none => exact Truth.good_absent
  | some it => exact Truth.good_known it

/-- Nothing about the fields is unknown. -/
def known (w : World) (number : Nat) : Fact :=
  match w.facts number with
  | some value => .known value
  | none => .absent

/-- Nothing about the decisions is open. -/
def env (values : Nat → Value) : Env := fun node => .only (.ok (values node))

/-- Nothing about the comparisons is left out. -/
def fill (w : World) : Cond → Cond
  | .top => .top
  | .test (.one left check) =>
    .test (.one left (.other fun a => some ((check.holds a).getD (w.guess (.one left check) a a))))
  | .test (.two left right check) =>
    .test (.two left right (.others fun a b =>
      some ((check.holds a b).getD (w.guess (.two left right check) a b))))
  | .not it => .not (w.fill it)
  | .all a b => .all (w.fill a) (w.fill b)
  | .any a b => .any (w.fill a) (w.fill b)

variable {w : World} {values : Nat → Value}

theorem alike_fill (w : World) (condition : Cond) : Change.known.Alike condition (w.fill condition) := by
  have filled (it : Option Bool) (guess : Bool) :
      Change.known.outcome it (some (it.getD guess)) := by
    cases it with
    | some it => exact rfl
    | none => exact fun _ => rfl
  induction condition with
  | top => exact .top
  | test it => cases it with
    | one => exact .one _ fun _ => filled _ _
    | two => exact .two _ _ fun _ _ => filled _ _
  | not _ ih => exact .not ih
  | all _ _ first second => exact .all first second
  | any _ _ first second => exact .any first second

theorem look_fill (condition : Cond) :
    look w.known (env values) (w.fill condition) = (truth (w.holds values condition)).prof := by
  have told (it : Bool) : told (some it) = (truth (some it)).prof := by cases it <;> rfl
  have each (left : Ref) {f : Value → Prof} {g : Value → Option Bool}
      (same : ∀ value, f value = (truth (g value)).prof) :
      lookEach w.known (env values) left f = (truth ((w.get values left).bind g)).prof := by
    cases left with
    | fact number =>
      simp only [lookEach, known, get]
      cases w.facts number with
      | some value => exact same value
      | none => rfl
    | node number => exact same _
  induction condition with
  | top => rfl
  | test it =>
    cases it with
    | one left check =>
      simp only [fill, look, holds, Option.map_eq_bind]
      exact each left fun value => told _
    | two left right check =>
      simp only [fill, look, holds, Option.map_eq_bind]
      exact each left fun a => each right fun b => told _
  | not it ih =>
    simp only [fill, look, holds, ih]
    cases w.holds values it with
    | none => rfl
    | some it => cases it <;> rfl
  | all a b first second =>
    simp only [fill, look, holds, first, second]
    rcases w.holds values a with _ | _ | _ <;> rcases w.holds values b with _ | _ | _ <;> rfl
  | any a b first second =>
    simp only [fill, look, holds, first, second]
    rcases w.holds values a with _ | _ | _ <;> rcases w.holds values b with _ | _ | _ <;> rfl

theorem looks_fill (condition : Cond) (nodes : List Nat) :
    looks w.known (env values) (w.fill condition) nodes =
      (truth (w.holds values condition)).prof := by
  refine Scene.looks_steady (fun narrow narrows => ?_) nodes
  have : narrow = env values := by
    funext node
    rcases narrows node with same | ⟨one, isIn, same⟩
    · exact same
    · rw [same, List.mem_singleton.1 isIn]; rfl
  rw [this, look_fill]

/-! ### What the engine knows -/

/-- What a condition comes to where the engine knows less than there is to know. -/
theorem eval {s : Scene} (fine : s.Fine) (bare : s.assumed = [])
    (between : Change.known.Between s.facts w.known s.view (env values)) (condition : Cond) :
    Change.known.prof (s.eval condition).prof (truth (w.holds values condition)).prof := by
  have ⟨nodes, same⟩ := Scene.prof_eval_some fine bare condition
  rw [same, ← looks_fill condition nodes]
  exact between.looks (alike_fill w condition) nodes

/-- A decision has the value of the first branch that holds, or else of the answer. -/
theorem possible_value (w : World) (values : Nat → Value) (id : Nat) (decision : Decision) :
    possible (.ok (w.says id))
      (decision.branches.map fun it => ⟨truth (w.holds values it.whenever), it.value⟩) =
      .only (.ok (w.value values id decision)) := by
  unfold value
  induction decision.branches with
  | nil => rfl
  | cons one rest ih =>
    rw [List.map_cons, possible, List.find?_cons]
    rcases holding : w.holds values one.whenever with _ | _ | _
    · simpa [truth, Truth.absent, Unknown.mayHold] using ih
    · simpa [truth, Truth.known] using ih
    · simp [truth, Truth.known, Possible.only]

/-- One decision. -/
theorem put {s : Scene} (fine : s.Fine) (bare : s.assumed = [])
    (between : Change.known.Between s.facts w.known s.view (env values)) (id : Nat)
    (decision : Decision) {answer : Result} (said : ∀ value, answer = .ok value → w.says id = value) :
    Change.known.possible (possible answer (s.try? decision.branches))
      (.only (.ok (w.value values id decision))) := by
  rw [← possible_value]
  refine Change.possible_put ?_ ?_ (Scene.good_try fine _) ?_
  · cases answer with
    | ok value => exact (said value rfl).symm
    | err why =>
      have any : ∀ a : Level, a ≠ .done → ∀ b, Change.known.may a b = true := by decide
      exact any _ fun done => Next.of_ne_done why (Next.level_done.1 done)
  · unfold Scene.try?
    induction decision.branches with
    | nil => exact .nil
    | cons one rest ih => exact .cons (eval fine bare between _) ih
  · intro one isIn
    obtain ⟨branch, _, rfl⟩ := List.mem_map.1 isIn
    exact good_truth _

/-- In the ordinary reading, every answer counts. In the strict one, only those do that something
backs. -/
theorem between {it : Situation} {program : Program} :
    (w.Fits it program (fun _ => true) → Change.known.Between it.facts w.known
      (it.after program).view (env ((w.values program.decisions).getD · default))) ∧
    (w.Fits it program (·.backed) → Change.known.Between it.facts w.known
      (it.after program).strictly.view (env ((w.values program.decisions).getD · default))) := by
  have ⟨before, after⟩ := it.sound_nodes program
  have facts {counts : Posed → Bool} (fits : w.Fits it program counts) (number : Nat) :
      Change.known.fact (it.facts number) (w.known number) := by
    have fits := fits.facts number
    revert fits
    unfold known
    cases it.facts number with
    | known value => intro fits; simp only at fits; simp [fits, Change.fact]
    | absent => intro fits; simp only at fits; simp [fits, Change.fact]
    | lost =>
      have any : ∀ b, Change.known.may .never b = true := by decide
      intro _
      cases w.facts number <;> exact any
  have unknown (value : Value) : Change.known.possible Standing.nothing.possible (.only (.ok value)) :=
    Change.possible_only fun _ => by revert ‹Level›; decide
  -- Both ways to work the decisions out, one after the other.
  have all {reading : Standing → Possible} (nothing : reading .nothing = Standing.nothing.possible)
      (put : ∀ node decision, program.decisions[node]? = some decision →
        (∀ other, Change.known.possible (reading ((it.before program node).nodes other))
          (env ((w.values (program.decisions.take node)).getD · default) other)) →
        Change.known.possible
          (reading ((it.before program node).decide it.ledger node decision))
          (.only (.ok (w.value ((w.values (program.decisions.take node)).getD · default) node decision)))) :
      ∀ node, Change.known.possible (reading ((it.after program).nodes node))
        (env ((w.values program.decisions).getD · default) node) := by
    have := fold_both (items := program.decisions) (none := Standing.nothing) (none' := (default : Value))
      (holds := fun _ standing value => Change.known.possible (reading standing) (.only (.ok value)))
      (next := fun nodes decision => (it.scene nodes).decide it.ledger nodes.size decision)
      (next' := fun values decision => w.value (values.getD · default) values.size decision)
      (fun _ => nothing ▸ unknown default)
      (fun node decision known before => by
        have ⟨isIn, _⟩ := List.getElem?_eq_some_iff.1 known
        have size {γ : Type} (next : Array γ → Decision → γ) :
            (fold next (program.decisions.take node)).size = node := by
          rw [size_fold, List.length_take]; omega
        rw [size, size]
        exact put node decision known before)
      program.decisions.length
    rwa [List.take_length] at this
  constructor
  · intro fits
    refine ⟨facts fits, ?_⟩
    rw [after.view]
    refine all rfl fun node decision known others => ?_
    have sound := before node
    cases met : (it.before program node).meets decision.needs with
    | false => rw [Scene.decide_unmet met]; exact unknown _
    | true =>
      rw [Scene.decide_possible met]
      exact put sound.fine sound.bare ⟨facts fits, by rw [sound.view]; exact others⟩ node decision
        fun value answer => fits.answers node decision known value answer rfl
  · intro fits
    refine ⟨facts fits, ?_⟩
    rw [after.view_strictly]
    refine all rfl fun node decision known others => ?_
    have sound := before node
    cases met : (it.before program node).meets decision.needs with
    | false => rw [Scene.decide_unmet met]; exact unknown _
    | true =>
      refine Change.possible_congr (Scene.decide_strictly sound.fine met) (.refl _) ?_
      refine put sound.fine.strictly sound.bare ⟨facts fits, by rw [sound.view_strictly]; exact others⟩
        node decision fun value answer => ?_
      unfold Posed.strictAnswer at answer
      split at answer
      · exact nomatch answer
      · exact nomatch answer
      · exact nomatch answer
      · exact nomatch answer
      · exact nomatch answer
      · next plain _ _ _ _ =>
        refine fits.answers node decision known value answer ?_
        cases backed : ((it.before program node).question it.ledger node decision).backed with
        | true => rfl
        | false => exact (plain value answer backed).elim

/-- **What the engine takes for certain is so**, in every world that agrees with what it has seen
and with the answers it has got. -/
theorem certain {it : Situation} {program : Program} (fits : w.Fits it program fun _ => true)
    {condition : Cond} {known : Bool}
    (eval : (it.after program).eval condition = .known known) : w.meets program condition = some known := by
  have ⟨_, sound⟩ := it.sound_nodes program
  have right := World.eval sound.fine sound.bare (between.1 fits) condition
  have done : ∀ b : Level, Change.known.may .done b = true → b = .done := by decide
  rw [eval] at right
  unfold meets
  cases known with
  | true =>
    have := (good_truth _).2.1 (done _ right.1)
    revert this
    cases w.holds _ condition with
    | none => intro this; exact nomatch this
    | some it => cases it <;> intro this <;> first | rfl | exact nomatch this
  | false =>
    have := (good_truth _).2.2 (done _ right.2.1)
    revert this
    cases w.holds _ condition with
    | none => intro this; exact nomatch this
    | some it => cases it <;> intro this <;> first | rfl | exact nomatch this

/-- The same for the strict reading, for which the world only has to agree with the answers that
something backs. The others may be anything. -/
theorem certain_strictly {it : Situation} {program : Program} (fits : w.Fits it program (·.backed))
    {condition : Cond} {known : Bool}
    (eval : (it.after program).strictly.eval condition = .known known) :
    w.meets program condition = some known := by
  have ⟨_, sound⟩ := it.sound_nodes program
  have right := World.eval sound.fine.strictly sound.bare (between.2 fits) condition
  have done : ∀ b : Level, Change.known.may .done b = true → b = .done := by decide
  rw [eval] at right
  unfold meets
  cases known with
  | true =>
    have := (good_truth _).2.1 (done _ right.1)
    revert this
    cases w.holds _ condition with
    | none => intro this; exact nomatch this
    | some it => cases it <;> intro this <;> first | rfl | exact nomatch this
  | false =>
    have := (good_truth _).2.2 (done _ right.2.1)
    revert this
    cases w.holds _ condition with
    | none => intro this; exact nomatch this
    | some it => cases it <;> intro this <;> first | rfl | exact nomatch this

end World

end Wminspect
