import Wminspect.Levels

/-!
# Every possible value

A decision keeps every value it can still have. What a condition about it comes to is worked
out for each of them and put together, level by level. This says what that gives, for the
branches of a decision as they are written: the ones that are left out make no difference.
-/

namespace Wminspect

theorem Next.of_ne_done (why : Why) : Next.of why ≠ .done := by cases why <;> simp [Next.of]

/-- How far one is from a value. -/
def Result.level : Result → Level
  | .ok _ => .done
  | .err why => (Next.of why).level

namespace Possible

/-- There is just this one case. -/
def only (it : Result) : Possible := ⟨[], it⟩

/-- The single cases. -/
def outcomes (it : Possible) : List Result := it.branches.map (.ok ·.value) ++ [it.last]

/-- What something comes to that comes to `f` in each single case. -/
def through (it : Possible) (f : Result → Prof) : Prof :=
  it.branches.foldr (fun one rest => one.whenever.prof.mix (f (.ok one.value)) rest) (f it.last)

/-- Every branch that is kept may hold, and none is known to. -/
def Fine (it : Possible) : Prop :=
  ∀ one ∈ it.branches, one.whenever.mayHold = true ∧ (Truth.unknown one.whenever).Good

theorem Fine.tail {one rest last} (fine : Fine ⟨one :: rest, last⟩) : Fine ⟨rest, last⟩ :=
  fun it isIn => fine it (List.mem_cons_of_mem _ isIn)

theorem fine_only (it : Result) : (only it).Fine := fun _ isIn => nomatch isIn

@[simp] theorem outcomes_only (it : Result) : (only it).outcomes = [it] := rfl
@[simp] theorem through_only (it : Result) (f) : (only it).through f = f it := rfl

theorem outcomes_cons (one rest last) :
    outcomes ⟨one :: rest, last⟩ = .ok one.value :: outcomes ⟨rest, last⟩ := rfl

theorem through_cons (one rest last f) :
    through ⟨one :: rest, last⟩ f = one.whenever.prof.mix (f (.ok one.value)) (through ⟨rest, last⟩ f) :=
  rfl

theorem cases_cons (one rest last check) :
    cases ⟨one :: rest, last⟩ check =
      .choose one.whenever (check (.ok one.value)) (cases ⟨rest, last⟩ check) := by
  have same : ∀ list, cases.go ⟨one :: rest, last⟩ check list = cases.go ⟨rest, last⟩ check list := by
    intro list
    induction list with
    | nil => rfl
    | cons _ _ ih => simp [cases.go, ih]
  exact congrArg (Truth.choose _ _) (same rest)

/-- Every case is a value or the reason for not having one. -/
theorem last_mem (it : Possible) : it.last ∈ it.outcomes := by simp [outcomes]

theorem through_congr {it : Possible} {f g : Result → Prof} (same : ∀ one ∈ it.outcomes, f one = g one) :
    it.through f = it.through g := by
  obtain ⟨branches, last⟩ := it
  induction branches with
  | nil => exact same last (by simp [outcomes])
  | cons one rest ih =>
    rw [through_cons, through_cons, same _ (by simp [outcomes_cons]),
      ih fun it isIn => same it (by simp [outcomes_cons, isIn])]

/-- If it is the same in each case, it is that. -/
theorem through_const {it : Possible} {f : Result → Prof} {a : Prof}
    (same : ∀ one ∈ it.outcomes, f one = a) : it.through f = a := by
  obtain ⟨branches, last⟩ := it
  induction branches with
  | nil => exact same last (by simp [outcomes])
  | cons one rest ih =>
    rw [through_cons, same _ (by simp [outcomes_cons]),
      ih fun it isIn => same it (by simp [outcomes_cons, isIn]), Prof.mix_same]

theorem prof_cases {it : Possible} (fine : it.Fine) (check : Result → Truth) :
    (it.cases check).prof = it.through fun one => (check one).prof := by
  obtain ⟨branches, last⟩ := it
  induction branches with
  | nil => rfl
  | cons one rest ih =>
    rw [cases_cons, Truth.prof_choose _ _ (fine one (by simp)).1, through_cons, ih fine.tail]

theorem good_cases {it : Possible} (fine : it.Fine) {check : Result → Truth}
    (good : ∀ one, (check one).Good) : (it.cases check).Good := by
  obtain ⟨branches, last⟩ := it
  induction branches with
  | nil => exact good last
  | cons one rest ih =>
    rw [cases_cons]
    exact (fine one (by simp)).2.choose (fine one (by simp)).1 (good _) (ih fine.tail)

/-- It is known exactly if it is the same in each case. -/
theorem cases_known {it : Possible} (fine : it.Fine) {check : Result → Truth} {known : Truth}
    (is : known = .yes ∨ known = .no) :
    it.cases check = known ↔ ∀ one ∈ it.outcomes, check one = known := by
  obtain ⟨branches, last⟩ := it
  induction branches with
  | nil => simp [cases, cases.go, outcomes]
  | cons one rest ih =>
    rw [cases_cons, Truth.choose_known (fine one (by simp)).1 is, ih fine.tail, outcomes_cons]
    simp

/-- What stands in the way in one case stands in the way altogether. -/
theorem causes_cases {it : Possible} (fine : it.Fine) {check : Result → Truth}
    {whole unknown : Unknown} (all : it.cases check = .unknown whole) {one : Result}
    (isIn : one ∈ it.outcomes) (is : check one = .unknown unknown) {node : Nat}
    (among : node ∈ unknown.causes) : node ∈ whole.causes := by
  obtain ⟨branches, last⟩ := it
  induction branches generalizing whole with
  | nil =>
    cases List.mem_singleton.1 isIn
    cases is.symm.trans all
    exact among
  | cons head rest ih =>
    rw [cases_cons] at all
    have both : whole.causes = (check (.ok head.value)).outlook.causes ++
        (cases ⟨rest, last⟩ check).outlook.causes := by
      revert all
      have may := (fine head (by simp)).1
      cases check (.ok head.value) <;> cases cases ⟨rest, last⟩ check <;>
        simp only [Truth.choose, may, ite_true] <;> intro all <;> cases all <;> rfl
    rw [both, List.mem_append]
    rw [outcomes_cons, List.mem_cons] at isIn
    rcases isIn with rfl | isIn
    · rw [is]; exact .inl among
    · refine .inr ?_
      cases others : cases ⟨rest, last⟩ check with
      | unknown it => exact ih fine.tail others isIn
      | yes => exact nomatch is.symm.trans ((cases_known fine.tail (.inl rfl)).1 others one isIn)
      | no => exact nomatch is.symm.trans ((cases_known fine.tail (.inr rfl)).1 others one isIn)

theorem good_isSame (value : Value) (it : Result) : (isSame value it).Good := by
  cases it with
  | ok other => exact Truth.good_known _
  | err why => exact Truth.good_openTo (Next.of_ne_done why)

theorem isSame_yes {value : Value} {it : Result} : isSame value it = .yes ↔ it = .ok value := by
  cases it with
  | ok other =>
    by_cases h : other = value
    · simp [isSame, Truth.known, h]
    · simp [isSame, Truth.known, beq_eq_false_iff_ne.2 h, h]
  | err why => simp [isSame, Truth.openTo]

/-- How to find out that it has this value, as `toOne` has it. -/
theorem level_same (value : Value) (it : Possible) :
    (match it.cases (isSame value) with
      | .yes => Next.done
      | .no => .stuck
      | .unknown it => it.toHold).level = (it.cases (isSame value)).prof.hold := by
  cases it.cases (isSame value) <;> rfl

theorem toOne_cons (one rest last) : (toOne ⟨one :: rest, last⟩).level =
    (one.whenever.prof.hold.or (cases ⟨rest, last⟩ (isSame one.value)).prof.hold).or
      (one.whenever.prof.notHold.and (toOne ⟨rest, last⟩).level) := by
  rw [← level_same]
  simp only [toOne, toOne.go, Next.level_or, Next.level_and, Unknown.prof]
  rfl

/-- There is one value exactly if each case comes to it. -/
theorem single_iff {it : Possible} (fine : it.Fine) {value : Value} :
    it.single = .ok value ↔ ∀ one ∈ it.outcomes, one = .ok value := by
  have done : ∀ {branches last}, Fine ⟨branches, last⟩ →
      (toOne ⟨branches, last⟩ = .done ↔ ∃ value, ∀ one ∈ outcomes ⟨branches, last⟩, one = .ok value) := by
    intro branches last fine
    induction branches with
    | nil =>
      cases last with
      | ok value => simp [toOne, toOne.go, outcomes]
      | err why => simp [toOne, toOne.go, outcomes, Next.of_ne_done]
    | cons one rest ih =>
      have ⟨may, good⟩ := fine one (by simp)
      have notHold := Unknown.mayHold_iff.1 may
      have notYet : one.whenever.prof.hold ≠ .done := fun known => nomatch good.2.1 known
      have tell : ∀ p q r o : Level, p ≠ .done → q ≠ .done →
          ((p.or r).or (q.and o) = .done ↔ r = .done) := by decide +kernel
      rw [← Next.level_done, toOne_cons, tell _ _ _ _ notYet notHold]
      constructor
      · intro same
        have yes := (good_cases fine.tail (good_isSame one.value)).2.1 same
        have all := (cases_known fine.tail (.inl rfl)).1 yes
        refine ⟨one.value, fun it isIn => ?_⟩
        rw [outcomes_cons, List.mem_cons] at isIn
        rcases isIn with rfl | isIn
        · rfl
        · exact isSame_yes.1 (all it isIn)
      · rintro ⟨value, all⟩
        have first := all (.ok one.value) (by simp [outcomes_cons])
        rw [(cases_known fine.tail (.inl rfl)).2 fun it isIn =>
          isSame_yes.2 ((all it (by simp [outcomes_cons, isIn])).trans first.symm)]
        rfl
  obtain ⟨branches, last⟩ := it
  unfold single
  constructor
  · intro same
    split at same
    · next known =>
      obtain ⟨other, all⟩ := (done fine).1 known
      have known : last = .ok other := all _ (last_mem _)
      cases known.symm.trans same
      exact all
    · exact nomatch same
  · intro all
    rw [(done fine).2 ⟨value, all⟩]
    exact all _ (last_mem _)

/-- The result is as far from a value as there is one to get down to. -/
theorem level_single {it : Possible} (fine : it.Fine) : it.single.level = it.toOne.level := by
  cases same : it.single with
  | ok value =>
    have : it.toOne = .done := by
      unfold single at same
      split at same
      · assumption
      · exact nomatch same
    rw [this]; rfl
  | err why =>
    unfold single at same
    split at same
    · next known =>
      -- With a single value, there is nothing left to say why there is none.
      exfalso
      obtain ⟨branches, last⟩ := it
      induction branches with
      | nil =>
        rw [show last = .err why from same] at known
        exact Next.of_ne_done why known
      | cons one rest ih =>
        have ⟨may, good⟩ := fine one (by simp)
        have notHold := Unknown.mayHold_iff.1 may
        have notYet : one.whenever.prof.hold ≠ .done := fun known => nomatch good.2.1 known
        have tell : ∀ p q r o : Level, p ≠ .done → q ≠ .done →
            ((p.or r).or (q.and o) = .done ↔ r = .done) := by decide +kernel
        rw [← Next.level_done, toOne_cons, tell _ _ _ _ notYet notHold] at known
        have yes := (good_cases fine.tail (good_isSame one.value)).2.1 known
        have all := (cases_known fine.tail (.inl rfl)).1 yes _ (last_mem _)
        have : last = .ok one.value := isSame_yes.1 all
        rw [show last = .err why from same] at this
        exact nomatch this
    · next next known =>
      cases same
      exact Next.level_why known

/-- With a single value, only that matters. -/
theorem through_single {it : Possible} (fine : it.Fine) {value : Value}
    (single : it.single = .ok value) (f) : it.through f = f (.ok value) :=
  through_const fun one isIn => by rw [(single_iff fine).1 single one isIn]

end Possible

/-! ### Branches as they are written -/

/-- What something comes to that comes to `f` in each case, over all branches. -/
def chain (last : Result) (f : Result → Prof) : List Tried → Prof
  | [] => f last
  | one :: rest => one.whenever.prof.mix (f (.ok one.value)) (chain last f rest)

/-- What it comes to that something has this value. -/
def is (value : Value) (it : Result) : Prof := (Possible.isSame value it).prof

/-- How to get down to a single value, over all branches. -/
def toOne (last : Result) : List Tried → Level
  | [] => last.level
  | one :: rest =>
    (one.whenever.prof.hold.or (chain last (is one.value) rest).hold).or
      (one.whenever.prof.notHold.and (toOne last rest))

section
variable {last : Result} {tried : List Tried}

theorem fine_possible (good : ∀ one ∈ tried, one.whenever.Good) :
    (possible last tried).Fine := by
  induction tried with
  | nil => exact Possible.fine_only _
  | cons one rest ih =>
    have ih := ih fun it isIn => good it (List.mem_cons_of_mem _ isIn)
    have good := good one (by simp)
    unfold possible
    split
    · exact Possible.fine_only _
    · exact ih
    · next it known =>
      rw [known] at good
      dsimp only
      split
      · next may =>
        intro other isIn
        rcases List.mem_cons.1 isIn with rfl | isIn
        · exact ⟨may, good⟩
        · exact ih other isIn
      · exact ih

theorem through_possible (good : ∀ one ∈ tried, one.whenever.Good) (f : Result → Prof) :
    (possible last tried).through f = chain last f tried := by
  induction tried with
  | nil => rfl
  | cons one rest ih =>
    have ih := ih fun it isIn => good it (List.mem_cons_of_mem _ isIn)
    have good := good one (by simp)
    unfold possible chain
    split
    · next known => rw [known]; simp [Possible.through]
    · next known => rw [known]; simp [ih]
    · next it known =>
      rw [known] at good ⊢
      dsimp only
      split
      · rw [Possible.through_cons, ih]; rfl
      · next out =>
        have ⟨hold, notHold⟩ := good.out (by simpa using out)
        rw [ih, Truth.prof_unknown, Prof.mix_out hold notHold]

/-- To know that something has a certain value is no less than to know that it has just one. -/
theorem below_toOne (good : ∀ one ∈ tried, one.whenever.Good) :
    (∀ v, (chain last (is v) tried).hold.below (toOne last tried) = true) ∧
      ∀ v w, v ≠ w → (chain last (is v) tried).hold = .done →
        (chain last (is w) tried).hold = .never := by
  have same (v : Value) : (is v (.ok v)).hold = .done := by simp [is, Possible.isSame, Prof.yes]
  have other {v w : Value} (not : w ≠ v) : (is v (.ok w)).hold = .never := by
    simp [is, Possible.isSame, beq_eq_false_iff_ne.2 not, Prof.no]
  induction tried with
  | nil =>
    cases last with
    | ok value =>
      refine ⟨fun v => ?_, fun v w not known => ?_⟩
      · by_cases eq : value = v
        · subst eq; simp [chain, toOne, same, Result.level, Level.below]
        · simp [chain, other eq, Level.below]
      · by_cases eq : value = v
        · subst eq; exact other not
        · simp [chain, other eq] at known
    | err why =>
      have equal : ∀ level : Level, level.below level = true := by decide
      refine ⟨fun v => equal _, fun v w _ known => ?_⟩
      exact absurd (Next.level_done.1 known) (Next.of_ne_done why)
  | cons one rest ih =>
    have ⟨below, apart⟩ := ih fun it isIn => good it (List.mem_cons_of_mem _ isIn)
    have opposite := (good one (by simp)).1.1
    -- What the line about this branch gives for its own value, and for others.
    have own : ∀ p q r o : Level, p.opposite q = true → r.below o = true →
        (Level.mix p q .done r).below ((p.or r).or (q.and o)) = true := by decide +kernel
    have others : ∀ p q r s o : Level, p.opposite q = true → r.below o = true →
        s.below o = true → (r = .done → s = .never) → (s = .done → r = .never) →
        (Level.mix p q .never r).below ((p.or s).or (q.and o)) = true := by decide +kernel
    have left : ∀ p q r s : Level, p.opposite q = true → (r = .done → s = .never) →
        Level.mix p q .done r = .done → Level.mix p q .never s = .never := by decide +kernel
    have right : ∀ p q r s : Level, p.opposite q = true → (r = .done → s = .never) →
        Level.mix p q .never r = .done →
        Level.mix p q .done s = .never ∧ Level.mix p q .never s = .never := by decide +kernel
    refine ⟨fun v => ?_, fun v w not known => ?_⟩
    · by_cases eq : one.value = v
      · subst eq
        simpa only [chain, toOne, Prof.mix, same] using own _ _ _ _ opposite (below _)
      · simpa only [chain, toOne, Prof.mix, other eq] using
          others _ _ _ _ _ opposite (below v) (below one.value) (apart _ _ (Ne.symm eq)) (apart _ _ eq)
    · by_cases eq : one.value = v
      · subst eq
        simp only [chain, Prof.mix, same, other not] at known ⊢
        exact left _ _ _ _ opposite (apart _ _ not) known
      · simp only [chain, Prof.mix, other eq] at known ⊢
        by_cases eq : one.value = w
        · subst eq
          rw [same]
          exact (right _ _ _ _ opposite (apart _ _ not) known).1
        · rw [other eq]
          exact (right _ _ _ _ opposite (apart _ _ not) known).2

theorem level_toOne (good : ∀ one ∈ tried, one.whenever.Good) :
    (possible last tried).toOne.level = toOne last tried := by
  induction tried with
  | nil => cases last <;> rfl
  | cons one rest ih =>
    have after : ∀ it ∈ rest, it.whenever.Good := fun it isIn => good it (List.mem_cons_of_mem _ isIn)
    have ih := ih after
    have good := good one (by simp)
    -- A branch that does not hold makes no difference here either.
    have out : ∀ r o : Level, r.below o = true →
        (Level.never.or r).or (Level.done.and o) = o := by decide
    have below := (below_toOne (last := last) after).1 one.value
    unfold possible toOne
    split
    · next known =>
      have holds : ∀ r o : Level, (Level.done.or r).or (Level.never.and o) = .done := by decide
      rw [known]
      simpa [Possible.toOne, Possible.toOne.go, Prof.yes] using (holds _ _).symm
    · next known => rw [known, ih]; exact (out _ _ below).symm
    · next it known =>
      rw [known] at good ⊢
      dsimp only
      split
      · rw [Possible.toOne_cons, Possible.prof_cases (fine_possible after), through_possible after, ih]
        rfl
      · next no =>
        have ⟨hold, notHold⟩ := good.out (by simpa using no)
        rw [ih, Truth.prof_unknown, hold, notHold]
        exact (out _ _ below).symm

end

end Wminspect
