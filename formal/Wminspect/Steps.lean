import Wminspect.Eval

/-!
# Steps that can be taken

Whatever the engine takes for open comes with something to do about it: decisions to ask, at
least one, or an answer to wait for. If no question is out, there is nothing to wait for.
-/

namespace Wminspect

/-- Whether there is something to ask, or, if questions are out, something to wait for. -/
def Step.Real (out : Prop) : Step → Prop
  | .wait _ => out
  | .ask nodes => nodes ≠ []

def Next.Real (out : Prop) : Next → Prop
  | .first step | .doubt (some step) => step.Real out
  | _ => True

def Unknown.Real (out : Prop) (it : Unknown) : Prop :=
  it.toHold.Real out ∧ it.toFail.Real out ∧ it.toNotHold.Real out ∧ it.toNotFail.Real out

def Truth.Real (out : Prop) (it : Truth) : Prop := it.outlook.Real out

def Result.Real (out : Prop) : Result → Prop
  | .ok _ => True
  | .err why => (Next.of why).Real out

def Possible.Real (out : Prop) (it : Possible) : Prop :=
  (∀ one ∈ it.branches, one.whenever.Real out) ∧ it.last.Real out

structure Standing.Real (out : Prop) (it : Standing) : Prop where
  possible : it.possible.Real out
  strict : ∀ possible, it.strict = some possible → possible.Real out
  result : it.result.Real out

variable {out : Prop}

namespace Next

theorem Real.and {a b : Next} (first : a.Real out) (second : b.Real out) : (a.and b).Real out := by
  cases a with
  | doubt step => cases step <;> cases b with
    | doubt step => cases step <;> first | exact first | exact second | trivial
    | _ => first | exact first | exact second | trivial
  | _ => cases b with
    | doubt step => cases step <;> first | exact first | exact second | trivial
    | _ => first | exact first | exact second | trivial

theorem Real.or {a b : Next} (first : a.Real out) (second : b.Real out) : (a.or b).Real out := by
  cases a with
  | doubt step => cases step <;> cases b with
    | doubt step => cases step <;> first | exact first | exact second | trivial
    | _ => first | exact first | exact second | trivial
  | _ => cases b with
    | doubt step => cases step <;> first | exact first | exact second | trivial
    | _ => first | exact first | exact second | trivial

theorem Real.why {it : Next} (real : it.Real out) : (Next.of it.why).Real out := by
  cases it with
  | first step => cases step <;> exact real
  | _ => first | exact real | trivial

end Next

namespace Truth

theorem real_known (it : Bool) : (known it).Real out := by cases it <;> exact ⟨trivial, trivial, trivial, trivial⟩
theorem real_yes : yes.Real out := ⟨trivial, trivial, trivial, trivial⟩
theorem real_no : no.Real out := ⟨trivial, trivial, trivial, trivial⟩
theorem real_absent : absent.Real out := ⟨trivial, trivial, trivial, trivial⟩
theorem real_openTo {next : Next} (it : next.Real out) : (openTo next).Real out := ⟨it, it, it, it⟩

theorem Real.negate {it : Truth} (real : it.Real out) : it.negate.Real out := by
  cases it with
  | unknown it => exact ⟨real.2.1, real.1, real.2.2.2, real.2.2.1⟩
  | _ => exact ⟨trivial, trivial, trivial, trivial⟩

theorem Real.and {a b : Truth} (first : a.Real out) (second : b.Real out) : (a.and b).Real out := by
  cases a with
  | yes => cases b <;> exact second
  | no => cases b <;> exact first
  | unknown a => cases b with
    | yes => exact first
    | no => exact second
    | unknown b =>
      exact ⟨first.1.and second.1, first.2.1.or second.2.1, first.2.2.1.or second.2.2.1,
        first.2.2.2.and second.2.2.2⟩

theorem Real.or {a b : Truth} (first : a.Real out) (second : b.Real out) : (a.or b).Real out :=
  (first.negate.and second.negate).negate

theorem Real.choose {it : Unknown} {first rest : Truth} (real : it.Real out)
    (one : first.Real out) (other : rest.Real out) : (choose it first rest).Real out := by
  have choice {a b : Next} (one : a.Real out) (other : b.Real out) : (choice it a b).Real out := by
    unfold Truth.choice
    split
    · exact one
    · exact ((real.1.and one).or (one.and other)).or (real.2.2.1.and other)
  unfold Truth.choose
  split
  · split
    · exact real_yes
    · exact real_no
    · exact ⟨choice one.1 other.1, choice one.2.1 other.2.1, choice one.2.2.1 other.2.2.1,
        choice one.2.2.2 other.2.2.2⟩
  · exact other

theorem Real.failingOnlyIf {it strict : Truth} (real : it.Real out) (other : strict.Real out) :
    (it.failingOnlyIf strict).Real out := by
  unfold Truth.failingOnlyIf
  split
  · exact real_yes
  · exact ⟨real.1, other.2.1, other.2.2.1, real.2.2.2⟩
  · exact real

theorem Real.orFalse {it : Truth} (real : it.Real out) : it.orFalse.Real out := by
  cases it with
  | unknown it =>
    unfold Truth.orFalse
    dsimp only
    split
    · exact ⟨real.1, real.1, real.1, real.2.2.2⟩
    · exact real_no
  | _ => exact ⟨trivial, trivial, trivial, trivial⟩

end Truth

namespace Possible

theorem Real.cases {it : Possible} (real : it.Real out) {check : Result → Truth}
    (each : ∀ one, one.Real out → (check one).Real out) : (it.cases check).Real out := by
  obtain ⟨branches, last⟩ := it
  induction branches with
  | nil => exact each _ real.2
  | cons one rest ih =>
    rw [cases_cons]
    exact Truth.Real.choose (real.1 one (by simp)) (each _ trivial)
      (ih ⟨fun it isIn => real.1 it (List.mem_cons_of_mem _ isIn), real.2⟩)

theorem Real.toOne {it : Possible} (real : it.Real out) : it.toOne.Real out := by
  obtain ⟨branches, last⟩ := it
  induction branches with
  | nil =>
    cases last with
    | ok value => trivial
    | err why => exact real.2
  | cons one rest ih =>
    have tail : Possible.Real out ⟨rest, last⟩ :=
      ⟨fun it isIn => real.1 it (List.mem_cons_of_mem _ isIn), real.2⟩
    have whenever := real.1 one (by simp)
    have same : (Possible.cases ⟨rest, last⟩ (isSame one.value)).Real out := by
      refine tail.cases fun one real => ?_
      cases one with
      | ok value => exact Truth.real_known _
      | err why => exact Truth.real_openTo real
    unfold Possible.toOne Possible.toOne.go
    refine (whenever.1.or ?_).or (whenever.2.2.1.and (ih tail))
    revert same
    cases Possible.cases ⟨rest, last⟩ (isSame one.value) <;> intro same
    · trivial
    · trivial
    · exact same.1

theorem Real.single {it : Possible} (real : it.Real out) : it.single.Real out := by
  unfold Possible.single
  split
  · exact real.2
  · exact real.toOne.why

end Possible

theorem Standing.real_nothing : Standing.nothing.Real out where
  possible := ⟨(fun _ isIn => nomatch isIn), trivial⟩
  strict := fun _ known => nomatch known
  result := trivial

theorem real_possible {answer : Result} (last : answer.Real out) {tried : List Tried}
    (real : ∀ one ∈ tried, one.whenever.Real out) : (possible answer tried).Real out := by
  induction tried with
  | nil => exact ⟨(fun _ isIn => nomatch isIn), last⟩
  | cons one rest ih =>
    have ih := ih fun it isIn => real it (List.mem_cons_of_mem _ isIn)
    have real := real one (by simp)
    unfold possible
    split
    · exact ⟨(fun _ isIn => nomatch isIn), trivial⟩
    · exact ih
    · next it known =>
      rw [known] at real
      dsimp only
      split
      · refine ⟨fun other isIn => ?_, ih.2⟩
        rcases List.mem_cons.1 isIn with rfl | isIn
        · exact real
        · exact ih.1 other isIn
      · exact ih

namespace Scene
variable {s : Scene}

def Real (out : Prop) (s : Scene) : Prop :=
  (∀ node, (s.nodes node).Real out) ∧ ∀ one ∈ s.assumed, one.2.Real out

theorem Real.view (real : s.Real out) (node : Nat) : (s.view node).Real out := by
  unfold Scene.view strictly?
  split
  · cases known : (s.nodes node).strict with
    | none => exact (real.1 node).possible
    | some it => exact (real.1 node).strict _ known
  · exact (real.1 node).possible

theorem Real.cases (real : s.Real out) (node : Nat) {check : Result → Truth}
    (each : ∀ one, one.Real out → (check one).Real out) : (s.cases node check).Real out := by
  rcases s.cases_view node check with ⟨value, _, _, same⟩ | same
  · rw [same]; exact each _ trivial
  · rw [same]
    have := (real.view node).cases each
    revert this
    cases (s.view node).cases check <;> exact id

theorem Real.each (real : s.Real out) (what : Ref) {check : Value → Truth}
    (goOn : ∀ value, (check value).Real out) : (s.each what check).Real out := by
  have case (it : Result) (real : it.Real out) : (each.case check it).Real out := by
    cases it with
    | ok value => exact goOn value
    | err why => exact Truth.real_openTo real
  cases what with
  | fact number =>
    simp only [Scene.each]
    cases s.facts number with
    | known value => exact goOn value
    | absent => exact Truth.real_absent
    | lost => exact Truth.real_openTo trivial
  | node number =>
    simp only [Scene.each]
    cases taken : s.assumed.lookup number with
    | none => exact real.cases _ case
    | some it =>
      obtain ⟨before, after, all, _⟩ := List.lookup_eq_some_iff.1 taken
      exact case it (real.2 (number, it) (by simp [all]))

theorem real_decided (left : Ref) (it : Option Bool) : (decided left it).Real out := by
  cases it with
  | none => exact ⟨trivial, trivial, trivial, trivial⟩
  | some it => exact Truth.real_known it

theorem Real.combine (real : s.Real out) (condition : Cond) : (s.combine condition).Real out := by
  induction condition with
  | top => exact Truth.real_yes
  | test it =>
    cases it with
    | one left check => exact real.each _ fun _ => real_decided _ _
    | two left right check => exact real.each _ fun _ => real.each _ fun _ => real_decided _ _
  | not it ih => exact ih.negate
  | all a b first second => exact first.and second
  | any a b first second => exact first.or second

theorem Real.caseByCase (real : s.Real out) (condition : Cond) (nodes : List Nat) :
    (s.caseByCase condition nodes).Real out := by
  induction nodes generalizing s with
  | nil => exact real.combine condition
  | cons node rest ih =>
    refine real.cases _ fun it isReal => ih ⟨real.1, fun one isIn => ?_⟩
    rcases List.mem_cons.1 isIn with rfl | isIn
    · exact isReal
    · exact real.2 one isIn

theorem Real.eval (real : s.Real out) (condition : Cond) : (s.eval condition).Real out := by
  unfold Scene.eval
  cases all : s.combine condition with
  | yes => exact Truth.real_yes
  | no => exact Truth.real_no
  | unknown it =>
    dsimp only
    split
    · exact all ▸ real.combine condition
    · exact real.caseByCase condition _

end Scene

end Wminspect
