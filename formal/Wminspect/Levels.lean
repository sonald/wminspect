import Wminspect.Model

/-!
# Levels

What a condition comes to can be put into four numbers: how far one is from knowing that it
holds, that it fails, that it does not hold, and that it does not fail. There are five such
levels, and conditions are combined level by level.
-/

namespace Wminspect

/-- How far one is from finding something out. -/
inductive Level
  /-- It is out of the question. -/
  | never
  /-- It hangs on answers that nothing backs, and it can still turn out to be out of the
  question. -/
  | fading
  /-- It hangs on answers that nothing backs, and that is that. -/
  | doubt
  /-- There is something to do that may tell. -/
  | maybe
  /-- It is known. -/
  | done
  deriving DecidableEq, Repr

instance {p : Level → Prop} [DecidablePred p] : Decidable (∀ level, p level) :=
  decidable_of_iff (p .never ∧ p .fading ∧ p .doubt ∧ p .maybe ∧ p .done)
    ⟨fun ⟨a, b, c, d, e⟩ level => by cases level <;> assumption,
      fun all => ⟨all _, all _, all _, all _, all _⟩⟩

namespace Level

def and : Level → Level → Level
  | never, _ => never
  | _, never => never
  | done, b => b
  | a, done => a
  | maybe, maybe => maybe
  | doubt, doubt => doubt
  | _, _ => fading

def or : Level → Level → Level
  | done, _ => done
  | _, done => done
  | never, b => b
  | a, never => a
  | maybe, _ => maybe
  | _, maybe => maybe
  | fading, fading => fading
  | _, _ => doubt

/-- One line of `Truth::choose`: `p` and `q` are how far one is from knowing that the branch
holds and that it does not, `a` and `b` belong to its value and to the rest. -/
def mix (p q a b : Level) : Level := ((p.and a).or (a.and b)).or (q.and b)

@[simp] theorem mix_same (p q a : Level) : mix p q a a = a := by
  cases p <;> cases q <;> cases a <;> rfl

@[simp] theorem mix_holds (a b : Level) : mix done never a b = a := by
  cases a <;> cases b <;> rfl

@[simp] theorem mix_fails (a b : Level) : mix never done a b = b := by
  cases a <;> cases b <;> rfl

/-- If one is known exactly if the other is out of the question. Of something that can still
be found out, the opposite cannot be in doubt for good. -/
def opposite : Level → Level → Bool
  | done, b => b == never
  | a, done => a == never
  | maybe, doubt => false
  | doubt, maybe => false
  | _, _ => true

/-- To know the first is no less than to know the second. -/
def below : Level → Level → Bool
  | never, _ => true
  | fading, fading | fading, doubt | fading, maybe => true
  | doubt, doubt | maybe, maybe | done, done => true
  | _, _ => false

end Level

def Next.level : Next → Level
  | .done => .done
  | .first _ => .maybe
  | .doubt none => .doubt
  | .doubt (some _) => .fading
  | .stuck => .never

namespace Next

@[simp] theorem level_of_done : Next.done.level = .done := rfl
@[simp] theorem level_of_stuck : Next.stuck.level = .never := rfl

@[simp] theorem level_and (a b : Next) : (a.and b).level = a.level.and b.level := by
  cases a with
  | doubt step => cases step <;> cases b with
    | doubt step => cases step <;> rfl
    | _ => rfl
  | _ => cases b with
    | doubt step => cases step <;> rfl
    | _ => rfl

@[simp] theorem level_or (a b : Next) : (a.or b).level = a.level.or b.level := by
  cases a with
  | doubt step => cases step <;> cases b with
    | doubt step => cases step <;> rfl
    | _ => rfl
  | _ => cases b with
    | doubt step => cases step <;> rfl
    | _ => rfl

@[simp] theorem level_done {a : Next} : a.level = .done ↔ a = .done := by
  cases a with
  | doubt step => cases step <;> simp [level]
  | _ => simp [level]

@[simp] theorem level_never {a : Next} : a.level = .never ↔ a = .stuck := by
  cases a with
  | doubt step => cases step <;> simp [level]
  | _ => simp [level]

/-- A reason says as much as the step it stands for. -/
theorem level_why {a : Next} (known : a ≠ .done) : (Next.of a.why).level = a.level := by
  cases a with
  | first step => cases step <;> rfl
  | done => contradiction
  | _ => rfl

end Next

/-! ### Conditions -/

/-- What is known of a condition, by levels. -/
structure Prof where
  hold : Level
  fail : Level
  notHold : Level
  notFail : Level
  deriving DecidableEq, Repr

namespace Prof

def yes : Prof := ⟨.done, .never, .never, .done⟩
def no : Prof := ⟨.never, .done, .done, .never⟩

/-- It is about something that the window does not have. -/
def absent : Prof := ⟨.never, .never, .done, .done⟩

/-- It is as far from holding as from failing. -/
def flat (level : Level) : Prof := ⟨level, level, level, level⟩

def negate (a : Prof) : Prof := ⟨a.fail, a.hold, a.notFail, a.notHold⟩

def and (a b : Prof) : Prof :=
  ⟨a.hold.and b.hold, a.fail.or b.fail, a.notHold.or b.notHold, a.notFail.and b.notFail⟩

def or (a b : Prof) : Prof :=
  ⟨a.hold.or b.hold, a.fail.and b.fail, a.notHold.and b.notHold, a.notFail.or b.notFail⟩

/-- `a` if the condition holds, and otherwise `b`. -/
def mix (whenever a b : Prof) : Prof :=
  let each := Level.mix whenever.hold whenever.notHold
  ⟨each a.hold b.hold, each a.fail b.fail, each a.notHold b.notHold, each a.notFail b.notFail⟩

@[simp] theorem mix_same (w a : Prof) : w.mix a a = a := by simp [mix]
@[simp] theorem mix_yes (a b : Prof) : yes.mix a b = a := by simp [mix, yes]
@[simp] theorem mix_no (a b : Prof) : no.mix a b = b := by simp [mix, no]

/-- A branch that does not hold makes no difference. -/
theorem mix_out {w : Prof} (hold : w.hold = .never) (notHold : w.notHold = .done) (a b : Prof) :
    w.mix a b = b := by simp [mix, hold, notHold]

/-- What can come up together. -/
def Good (a : Prof) : Prop := a.hold.opposite a.notHold = true ∧ a.fail.opposite a.notFail = true

theorem Good.negate {a : Prof} (it : a.Good) : a.negate.Good := ⟨it.2, it.1⟩

theorem Good.and {a b : Prof} (it : a.Good) (other : b.Good) : (a.and b).Good := by
  have both : ∀ p q p' q' : Level, p.opposite q = true → p'.opposite q' = true →
      (p.and p').opposite (q.or q') = true ∧ (p.or p').opposite (q.and q') = true := by
    decide +kernel
  exact ⟨(both _ _ _ _ it.1 other.1).1, (both _ _ _ _ it.2 other.2).2⟩

theorem Good.mix {w a b : Prof} (it : w.Good) (first : a.Good) (rest : b.Good) :
    (w.mix a b).Good := by
  have each : ∀ p q : Level, p.opposite q = true → ∀ a a', a.opposite a' = true →
      ∀ b b', b.opposite b' = true →
      (Level.mix p q a b).opposite (Level.mix p q a' b') = true := by decide +kernel
  exact ⟨each _ _ it.1 _ _ first.1 _ _ rest.1, each _ _ it.1 _ _ first.2 _ _ rest.2⟩

end Prof

def Unknown.prof (it : Unknown) : Prof :=
  ⟨it.toHold.level, it.toFail.level, it.toNotHold.level, it.toNotFail.level⟩

def Truth.prof (it : Truth) : Prof := it.outlook.prof

theorem Unknown.mayHold_iff {it : Unknown} : it.mayHold = true ↔ it.prof.notHold ≠ .done := by
  simp [mayHold, prof]

namespace Truth

@[simp] theorem prof_yes : yes.prof = .yes := rfl
@[simp] theorem prof_no : no.prof = .no := rfl
@[simp] theorem prof_unknown (it : Unknown) : (unknown it).prof = it.prof := rfl
@[simp] theorem prof_known (it : Bool) : (known it).prof = if it then .yes else .no := by
  cases it <;> rfl
@[simp] theorem prof_openTo (next : Next) : (openTo next).prof = .flat next.level := rfl
@[simp] theorem prof_absent : absent.prof = .absent := rfl

@[simp] theorem prof_negate (it : Truth) : it.negate.prof = it.prof.negate := by
  cases it <;> rfl

@[simp] theorem prof_and (a b : Truth) : (a.and b).prof = a.prof.and b.prof := by
  have facts : ∀ x : Level, Level.never.and x = .never ∧ x.and .never = .never ∧
      Level.done.or x = .done ∧ x.or .done = .done ∧ Level.done.and x = x ∧ x.and .done = x ∧
      Level.never.or x = x ∧ x.or .never = x := by decide
  cases a <;> cases b <;>
    simp [and, Prof.and, prof, outlook, Unknown.prof, Unknown.both, facts]

@[simp] theorem prof_or (a b : Truth) : (a.or b).prof = a.prof.or b.prof := by
  simp [or, Prof.and, Prof.or, Prof.negate]

/-- Where the branch may hold, `choose` works level by level. -/
theorem prof_choose {it : Unknown} (first rest : Truth) (may : it.mayHold = true) :
    (choose it first rest).prof = it.prof.mix first.prof rest.prof := by
  have each (a b : Next) :
      (choice it a b).level = Level.mix it.toHold.level it.toNotHold.level a.level b.level := by
    unfold choice
    split
    · next same => rw [same, Level.mix_same]
    · simp [Level.mix]
  cases first <;> cases rest <;>
    simp [choose, may, Prof.mix, Unknown.prof, each, Prof.yes, Prof.no, outlook]

/-- With a branch that may hold and may not, something is only known if it is the same with and
without it. -/
theorem choose_known {it : Unknown} {first rest known : Truth} (may : it.mayHold = true)
    (is : known = yes ∨ known = no) :
    choose it first rest = known ↔ first = known ∧ rest = known := by
  rcases is with rfl | rfl <;> cases first <;> cases rest <;> simp [choose, may]

/-- What can come up: in particular, an unknown is not known to hold or to fail. -/
def Good (it : Truth) : Prop :=
  it.prof.Good ∧ (it.prof.hold = .done → it = yes) ∧ (it.prof.fail = .done → it = no)

theorem good_yes : yes.Good := by simp [Good, Prof.Good, Prof.yes, Level.opposite]
theorem good_no : no.Good := by simp [Good, Prof.Good, Prof.no, Level.opposite]
theorem good_absent : absent.Good := by
  simp [Good, Prof.Good, Prof.absent, Level.opposite]

theorem good_known (it : Bool) : (known it).Good := by
  cases it
  · exact good_no
  · exact good_yes

theorem good_openTo {next : Next} (it : next ≠ .done) : (openTo next).Good := by
  have same : ∀ level : Level, level ≠ .done → level.opposite level = true := by decide
  have not : next.level ≠ .done := by simpa using it
  simp [Good, Prof.Good, Prof.flat, it, same _ not]

/-- What certainly does not hold cannot hold. -/
theorem Good.out {it : Unknown} (good : (unknown it).Good) (out : it.mayHold = false) :
    it.prof.hold = .never ∧ it.prof.notHold = .done := by
  have never : ∀ p : Level, p.opposite .done = true → p ≠ .done → p = .never := by decide
  have notHold : it.prof.notHold = .done := by simpa [Unknown.mayHold, Unknown.prof] using out
  exact ⟨never _ (notHold ▸ good.1.1) (fun known => nomatch good.2.1 known), notHold⟩

theorem Good.negate {it : Truth} (good : it.Good) : it.negate.Good := by
  refine ⟨by simpa using good.1.negate, fun known => ?_, fun known => ?_⟩
  · rw [good.2.2 (by simpa [Prof.negate] using known)]; rfl
  · rw [good.2.1 (by simpa [Prof.negate] using known)]; rfl

theorem Good.and {a b : Truth} (it : a.Good) (other : b.Good) : (a.and b).Good := by
  have both : ∀ a b : Level, a.and b = .done → a = .done ∧ b = .done := by decide
  have either : ∀ a b : Level, a.or b = .done → a = .done ∨ b = .done := by decide
  refine ⟨by simpa using it.1.and other.1, fun known => ?_, fun known => ?_⟩
  · obtain ⟨first, second⟩ := both _ _ (by simpa [Prof.and] using known)
    rw [it.2.1 first, other.2.1 second]; rfl
  · rcases either _ _ (by simpa [Prof.and] using known) with first | second
    · rw [it.2.2 first]; rfl
    · rw [other.2.2 second]; cases a <;> rfl

theorem Good.or {a b : Truth} (it : a.Good) (other : b.Good) : (a.or b).Good :=
  (it.negate.and other.negate).negate

theorem Good.choose {it : Unknown} {first rest : Truth} (good : (unknown it).Good)
    (may : it.mayHold = true) (one : first.Good) (other : rest.Good) :
    (choose it first rest).Good := by
  have both : ∀ p q a b : Level, p ≠ .done → q ≠ .done → Level.mix p q a b = .done →
      a = .done ∧ b = .done := by decide
  have p : it.prof.hold ≠ .done := fun known => nomatch good.2.1 known
  have q : it.prof.notHold ≠ .done := Unknown.mayHold_iff.1 may
  rw [Good, prof_choose _ _ may]
  refine ⟨good.1.mix one.1 other.1, fun known => ?_, fun known => ?_⟩
  · obtain ⟨a, b⟩ := both _ _ _ _ p q known
    simp [one.2.1 a, other.2.1 b, Truth.choose, may]
  · obtain ⟨a, b⟩ := both _ _ _ _ p q known
    simp [one.2.2 a, other.2.2 b, Truth.choose, may]

end Truth

end Wminspect
