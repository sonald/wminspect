import Wminspect.Eval

/-!
# Two situations

Every claim about rules compares two situations: before and after more answers, with and without
the answers that nothing backs, or what is known with what is the case. In each of them there is
something that a level can become, and what is put together out of levels then becomes something
of that kind as well.
-/

namespace Wminspect

/-- What a level can be in another situation. -/
structure Change where
  may : Level → Level → Bool
  same : ∀ a, may a a = true
  /-- What is known is known there, too. -/
  done : ∀ a, may .done a = true → a = .done
  /-- What may become known may become anything. -/
  any : ∀ a, a ≠ .done → may a .done = true → ∀ b, may a b = true
  and : ∀ a a', may a a' = true → ∀ b b', may b b' = true → may (a.and b) (a'.and b') = true
  or : ∀ a a', may a a' = true → ∀ b b', may b b' = true → may (a.or b) (a'.or b') = true

namespace Change

/-- More answers have come. What does not wait for any stays as it is, and a doubt for good
stays one. -/
def later : Change where
  may
    | .never, b => b == .never
    | .fading, b => b != .maybe && b != .done
    | .doubt, b => b == .doubt
    | .maybe, _ => true
    | .done, b => b == .done
  same := by decide
  done := by decide
  any := by decide
  and := by decide +kernel
  or := by decide +kernel

/-- Answers that nothing backs count as well. What is out of the question without them still is,
and everything that hangs on them may become anything. -/
def backed : Change where
  may
    | .never, b => b == .never
    | .done, b => b == .done
    | _, _ => true
  same := by decide
  done := by decide
  any := by decide
  and := by decide +kernel
  or := by decide +kernel

/-- Everything is known. All that has to stay is what was known before. -/
def known : Change where
  may
    | .done, b => b == .done
    | _, _ => true
  same := by decide
  done := by decide
  any := by decide
  and := by decide +kernel
  or := by decide +kernel

end Change

variable {change : Change}

/-- The same for all that is known of a condition. -/
def Change.prof (change : Change) (a b : Prof) : Prop :=
  change.may a.hold b.hold = true ∧ change.may a.fail b.fail = true ∧
    change.may a.notHold b.notHold = true ∧ change.may a.notFail b.notFail = true

/-- The same for a value or the lack of one. -/
def Change.result (change : Change) : Result → Result → Prop
  | .ok a, .ok b => a = b
  | .ok _, .err _ => False
  | .err why, .ok _ => ∀ b, change.may (Next.of why).level b = true
  | .err a, .err b => change.may (Next.of a).level (Next.of b).level = true

/-- The same for all that a decision can come to: whatever is said about its value. -/
structure Change.possible (change : Change) (a b : Possible) : Prop where
  through : ∀ f g : Result → Prof, (∀ one other, change.result one other → change.prof (f one) (g other)) →
    change.prof (a.through f) (b.through g)
  toOne : change.may a.toOne.level b.toOne.level = true

namespace Change

theorem prof_same (change : Change) (a : Prof) : change.prof a a :=
  ⟨change.same _, change.same _, change.same _, change.same _⟩

theorem result_same (change : Change) (it : Result) : change.result it it := by
  cases it with
  | ok value => rfl
  | err why => exact change.same _

theorem prof_negate {a b : Prof} (it : change.prof a b) : change.prof a.negate b.negate :=
  ⟨it.2.1, it.1, it.2.2.2, it.2.2.1⟩

theorem prof_and {a a' b b' : Prof} (first : change.prof a a') (second : change.prof b b') :
    change.prof (a.and b) (a'.and b') :=
  ⟨change.and _ _ first.1 _ _ second.1, change.or _ _ first.2.1 _ _ second.2.1,
    change.or _ _ first.2.2.1 _ _ second.2.2.1, change.and _ _ first.2.2.2 _ _ second.2.2.2⟩

theorem prof_or {a a' b b' : Prof} (first : change.prof a a') (second : change.prof b b') :
    change.prof (a.or b) (a'.or b') :=
  ⟨change.or _ _ first.1 _ _ second.1, change.and _ _ first.2.1 _ _ second.2.1,
    change.and _ _ first.2.2.1 _ _ second.2.2.1, change.or _ _ first.2.2.2 _ _ second.2.2.2⟩

theorem mix {p p' q q' a a' b b' : Level} (hold : change.may p p' = true)
    (notHold : change.may q q' = true) (first : change.may a a' = true)
    (rest : change.may b b' = true) : change.may (.mix p q a b) (.mix p' q' a' b') = true :=
  change.or _ _ (change.or _ _ (change.and _ _ hold _ _ first) _ _ (change.and _ _ first _ _ rest))
    _ _ (change.and _ _ notHold _ _ rest)

theorem prof_mix {w w' a a' b b' : Prof} (whenever : change.prof w w') (first : change.prof a a')
    (rest : change.prof b b') : change.prof (w.mix a b) (w'.mix a' b') :=
  ⟨mix whenever.1 whenever.2.2.1 first.1 rest.1, mix whenever.1 whenever.2.2.1 first.2.1 rest.2.1,
    mix whenever.1 whenever.2.2.1 first.2.2.1 rest.2.2.1,
    mix whenever.1 whenever.2.2.1 first.2.2.2 rest.2.2.2⟩

/-- What may become known may become anything, whatever it is about. -/
theorem prof_any {level : Level} (any : ∀ b, change.may level b = true) (b : Prof) :
    change.prof (.flat level) b := ⟨any _, any _, any _, any _⟩

theorem possible_only {a b : Result} (it : change.result a b) :
    change.possible (.only a) (.only b) where
  through := fun _ _ goOn => goOn a b it
  toOne := by
    cases a with
    | ok a => cases b with
      | ok b => exact change.same _
      | err b => exact it.elim
    | err a => cases b with
      | ok b => exact it _
      | err b => exact it

theorem possible_same (change : Change) (it : Possible) : change.possible it it where
  through := by
    intro f g goOn
    obtain ⟨branches, last⟩ := it
    induction branches with
    | nil => exact goOn _ _ (change.result_same _)
    | cons one rest ih =>
      exact prof_mix (change.prof_same _) (goOn _ _ (change.result_same _)) ih
  toOne := change.same _

/-! ### Conditions -/

/-- What is known about a field. -/
def fact (change : Change) : Fact → Fact → Prop
  | .known a, .known b => a = b
  | .absent, .absent => True
  | .lost, .lost => True
  | .lost, _ => ∀ b, change.may .never b = true
  | _, _ => False

theorem fact_same (change : Change) (it : Fact) : change.fact it it := by
  cases it <;> simp [fact]

/-- What a comparison gives. -/
def outcome (change : Change) : Option Bool → Option Bool → Prop
  | some a, some b => a = b
  | none, none => True
  | none, some _ => ∀ b, change.may .never b = true
  | some _, none => False

theorem outcome_same (change : Change) (it : Option Bool) : change.outcome it it := by
  cases it <;> simp [outcome]

/-- The same condition, except that there may be more to tell about a comparison. -/
inductive Alike (change : Change) : Cond → Cond → Prop
  | top : Alike change .top .top
  | one (left : Ref) {a b : Value → Option Bool} (same : ∀ value, change.outcome (a value) (b value)) :
    Alike change (.test (.one left a)) (.test (.one left b))
  | two (left right : Ref) {a b : Value → Value → Option Bool}
    (same : ∀ one other, change.outcome (a one other) (b one other)) :
    Alike change (.test (.two left right a)) (.test (.two left right b))
  | not {a b : Cond} (it : Alike change a b) : Alike change (.not a) (.not b)
  | all {a a' b b' : Cond} (first : Alike change a a') (second : Alike change b b') :
    Alike change (.all a b) (.all a' b')
  | any {a a' b b' : Cond} (first : Alike change a a') (second : Alike change b b') :
    Alike change (.any a b) (.any a' b')

theorem alike_same (change : Change) (it : Cond) : change.Alike it it := by
  induction it with
  | top => exact .top
  | test it => cases it with
    | one => exact .one _ fun _ => change.outcome_same _
    | two => exact .two _ _ fun _ _ => change.outcome_same _
  | not _ ih => exact .not ih
  | all _ _ first second => exact .all first second
  | any _ _ first second => exact .any first second

theorem told {a b : Option Bool} (it : change.outcome a b) :
    change.prof (Wminspect.told a) (Wminspect.told b) := by
  cases a with
  | some a => cases b with
    | some b => cases it; exact change.prof_same _
    | none => exact it.elim
  | none => cases b with
    | some b => exact prof_any it _
    | none => exact change.prof_same _

theorem lookAt {f g : Value → Prof} (same : ∀ value, change.prof (f value) (g value))
    {a b : Result} (it : change.result a b) :
    change.prof (Wminspect.lookAt f a) (Wminspect.lookAt g b) := by
  cases a with
  | ok a => cases b with
    | ok b => cases it; exact same _
    | err b => exact it.elim
  | err a => cases b with
    | ok b => exact prof_any it _
    | err b => exact ⟨it, it, it, it⟩

/-- Two situations in which everything there is to know has changed like this. -/
structure Between (change : Change) (facts facts' : Nat → Fact) (env env' : Env) : Prop where
  facts : ∀ number, change.fact (facts number) (facts' number)
  nodes : ∀ node, change.possible (env node) (env' node)

variable {facts facts' : Nat → Fact} {env env' : Env}

theorem Between.set (it : change.Between facts facts' env env') (node : Nat) {a b : Result}
    (same : change.result a b) : change.Between facts facts' (env.set node a) (env'.set node b) where
  facts := it.facts
  nodes := by
    intro other
    unfold Env.set
    split
    · exact possible_only same
    · exact it.nodes other

theorem Between.each (it : change.Between facts facts' env env') (what : Ref) {f g : Value → Prof}
    (same : ∀ value, change.prof (f value) (g value)) :
    change.prof (lookEach facts env what f) (lookEach facts' env' what g) := by
  cases what with
  | fact number =>
    have it := it.facts number
    simp only [lookEach]
    cases a : facts number <;> cases b : facts' number <;> rw [a, b] at it <;> simp only
    all_goals first
      | exact it.elim
      | exact change.prof_same _
      | exact prof_any it _
      | (cases it; exact same _)
  | node number => exact (it.nodes number).through _ _ fun _ _ => lookAt same

theorem Between.look (it : change.Between facts facts' env env') {a b : Cond}
    (alike : change.Alike a b) : change.prof (look facts env a) (look facts' env' b) := by
  induction alike with
  | top => exact change.prof_same _
  | one left same => exact it.each _ fun _ => told (same _)
  | two left right same => exact it.each _ fun _ => it.each _ fun _ => told (same _ _)
  | not _ ih => exact prof_negate ih
  | all _ _ first second => exact prof_and first second
  | any _ _ first second => exact prof_or first second

/-- What a condition comes to changes in the same way. -/
theorem Between.looks (it : change.Between facts facts' env env') {a b : Cond}
    (alike : change.Alike a b) (nodes : List Nat) :
    change.prof (looks facts env a nodes) (looks facts' env' b nodes) := by
  induction nodes generalizing env env' with
  | nil => exact it.look alike
  | cons node rest ih => exact (it.nodes node).through _ _ fun _ _ same => ih (it.set node same)

/-! ### Decisions -/

/-- The same branches, with conditions that have changed like this. -/
inductive Branches (change : Change) : List Tried → List Tried → Prop
  | nil : Branches change [] []
  | cons {a b : Truth} {value : Value} {rest rest' : List Tried}
    (whenever : change.prof a.prof b.prof) (others : Branches change rest rest') :
    Branches change (⟨a, value⟩ :: rest) (⟨b, value⟩ :: rest')

theorem chain {last last' : Result} (answer : change.result last last') {tried tried' : List Tried}
    (it : change.Branches tried tried') {f g : Result → Prof}
    (goOn : ∀ one other, change.result one other → change.prof (f one) (g other)) :
    change.prof (Wminspect.chain last f tried) (Wminspect.chain last' g tried') := by
  induction it with
  | nil => exact goOn _ _ answer
  | cons whenever _ ih => exact prof_mix whenever (goOn _ _ rfl) ih

theorem is (value : Value) {one other : Result} (it : change.result one other) :
    change.prof (Wminspect.is value one) (Wminspect.is value other) := by
  cases one with
  | ok a => cases other with
    | ok b => cases it; exact change.prof_same _
    | err b => exact it.elim
  | err a => cases other with
    | ok b => exact prof_any it _
    | err b => exact ⟨it, it, it, it⟩

theorem toOne {last last' : Result} (answer : change.result last last') {tried tried' : List Tried}
    (it : change.Branches tried tried') :
    change.may (Wminspect.toOne last tried) (Wminspect.toOne last' tried') = true := by
  induction it with
  | nil =>
    cases last with
    | ok a => cases last' with
      | ok b => exact change.same _
      | err b => exact answer.elim
    | err a => cases last' with
      | ok b => exact answer _
      | err b => exact answer
  | cons whenever others ih =>
    exact change.or _ _ (change.or _ _ whenever.1 _ _ (chain answer others fun _ _ => is _).1) _ _
      (change.and _ _ whenever.2.2.1 _ _ ih)

/-- If its conditions and the answer to its question have changed like this, so has what a
decision can come to. -/
theorem possible_put {last last' : Result} (answer : change.result last last')
    {tried tried' : List Tried} (it : change.Branches tried tried')
    (good : ∀ one ∈ tried, one.whenever.Good) (good' : ∀ one ∈ tried', one.whenever.Good) :
    change.possible (Wminspect.possible last tried) (Wminspect.possible last' tried') where
  through := fun f g goOn => by
    rw [through_possible good, through_possible good']; exact chain answer it goOn
  toOne := by rw [level_toOne good, level_toOne good']; exact toOne answer it

/-- And so has its value. -/
theorem single {a b : Possible} (it : change.possible a b) (fine : a.Fine) (fine' : b.Fine) :
    change.result a.single b.single := by
  have level := it.toOne
  rw [← Possible.level_single fine, ← Possible.level_single fine'] at level
  cases one : a.single with
  | ok value =>
    have hold := (it.through (Wminspect.is value) (Wminspect.is value) fun _ _ => is value).1
    have yes : (Wminspect.is value (.ok value)).hold = .done := by
      simp [Wminspect.is, Possible.isSame, Prof.yes]
    rw [Possible.through_single fine one, yes] at hold
    have known := (Possible.good_cases fine' (Possible.good_isSame value)).2.1
      (by rw [Possible.prof_cases fine']; exact change.done _ hold)
    have all := (Possible.cases_known fine' (.inl rfl)).1 known
    have : b.single = .ok value := (Possible.single_iff fine').2 fun other isIn =>
      Possible.isSame_yes.1 (all other isIn)
    rw [this]
    rfl
  | err why =>
    rw [one] at level
    cases other : b.single with
    | ok value =>
      rw [other] at level
      refine change.any _ (fun known => ?_) level
      exact Next.of_ne_done why (Next.level_done.1 known)
    | err why' => rw [other] at level; exact level

end Change

end Wminspect
