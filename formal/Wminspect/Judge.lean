import Wminspect.World
import Wminspect.Answers

/-!
# What becomes of a window

The claims about whole programs: what they do with a window is right, and it stays like that.
-/

namespace Wminspect

/-! ### The parts of a ruling -/

theorem mem_filters {rules : List (Action × Truth)} {number : Nat} {hide : Bool} {truth : Truth} :
    (number, hide, truth) ∈ filters rules ↔ rules[number]? = some (.filter hide, truth) := by
  unfold filters
  rw [List.mem_filterMap]
  constructor
  · rintro ⟨⟨⟨action, truth'⟩, number'⟩, isIn, is⟩
    cases action <;> simp at is
    obtain ⟨rfl, rfl, rfl⟩ := is
    exact List.mem_zipIdx_iff_getElem?.1 isIn
  · intro is
    exact ⟨((.filter hide, truth), number), List.mem_zipIdx_iff_getElem?.2 is, rfl⟩

theorem mem_chosen {kind : Action → Bool} {rules : List (Action × Truth)} {number : Nat} {truth : Truth} :
    (number, truth) ∈ chosen kind rules ↔
      ∃ action, kind action = true ∧ rules[number]? = some (action, truth) := by
  unfold chosen
  rw [List.mem_filterMap]
  constructor
  · rintro ⟨⟨⟨action, truth'⟩, number'⟩, isIn, is⟩
    dsimp only at is
    split at is
    · next chosen =>
      simp only [Option.some.injEq, Prod.mk.injEq] at is
      obtain ⟨rfl, rfl⟩ := is
      exact ⟨action, chosen, List.mem_zipIdx_iff_getElem?.1 isIn⟩
    · exact nomatch is
  · rintro ⟨action, chosen, is⟩
    exact ⟨((action, truth), number), List.mem_zipIdx_iff_getElem?.2 is, by simp [chosen]⟩

theorem holding_some {rules : List (Nat × Truth)} {number : Nat} (is : holding rules = some number) :
    (number, .yes) ∈ rules := by
  unfold holding at is
  obtain ⟨⟨number', truth⟩, found, rfl⟩ := Option.map_eq_some_iff.1 is
  have isIn := List.mem_of_find?_eq_some found
  have yes := List.find?_some found
  cases truth with
  | yes => exact isIn
  | _ => exact nomatch yes

theorem holding_isSome {rules : List (Nat × Truth)} :
    (holding rules).isSome = true ↔ ∃ number, (number, Truth.yes) ∈ rules := by
  unfold holding
  rw [Option.isSome_map, List.find?_isSome]
  constructor
  · rintro ⟨⟨number, truth⟩, isIn, yes⟩
    cases truth with
    | yes => exact ⟨number, isIn⟩
    | _ => exact nomatch yes
  · rintro ⟨number, isIn⟩
    exact ⟨_, isIn, rfl⟩

namespace Truth

/-- It is only said to be known if it is. -/
def Honest (it : Truth) : Prop := (it.prof.hold = .done → it = yes) ∧ (it.prof.fail = .done → it = no)

theorem Good.honest {it : Truth} (good : it.Good) : it.Honest := good.2

theorem Honest.negate {it : Truth} (honest : it.Honest) : it.negate.Honest := by
  refine ⟨fun known => ?_, fun known => ?_⟩
  · rw [honest.2 (by simpa [Prof.negate] using known)]; rfl
  · rw [honest.1 (by simpa [Prof.negate] using known)]; rfl

theorem Honest.and {a b : Truth} (it : a.Honest) (other : b.Honest) : (a.and b).Honest := by
  have both : ∀ a b : Level, a.and b = .done → a = .done ∧ b = .done := by decide
  have either : ∀ a b : Level, a.or b = .done → a = .done ∨ b = .done := by decide
  refine ⟨fun known => ?_, fun known => ?_⟩
  · obtain ⟨first, second⟩ := both _ _ (by simpa [Prof.and] using known)
    rw [it.1 first, other.1 second]; rfl
  · rcases either _ _ (by simpa [Prof.and] using known) with first | second
    · rw [it.2 first]; rfl
    · rw [other.2 second]; cases a <;> rfl

theorem Honest.or {a b : Truth} (it : a.Honest) (other : b.Honest) : (a.or b).Honest :=
  (it.negate.and other.negate).negate

theorem Honest.all {items : List Truth} (each : ∀ it ∈ items, it.Honest) : (Truth.all items).Honest := by
  have go : ∀ (items : List Truth) (start : Truth), start.Honest → (∀ it ∈ items, it.Honest) →
      (items.foldl Truth.and start).Honest := by
    intro items
    induction items with
    | nil => exact fun _ start _ => start
    | cons it rest ih =>
      exact fun _ start each => ih _ (start.and (each it (by simp)))
        fun other isIn => each other (List.mem_cons_of_mem _ isIn)
  exact go items yes good_yes.honest each

theorem Real.all {out : Prop} {items : List Truth} (each : ∀ it ∈ items, it.Real out) :
    (Truth.all items).Real out := by
  have go : ∀ (items : List Truth) (start : Truth), start.Real out → (∀ it ∈ items, it.Real out) →
      (items.foldl Truth.and start).Real out := by
    intro items
    induction items with
    | nil => exact fun _ start _ => start
    | cons it rest ih =>
      exact fun _ start each => ih _ (start.and (each it (by simp)))
        fun other isIn => each other (List.mem_cons_of_mem _ isIn)
  exact go items yes real_yes each

theorem Real.any {out : Prop} {items : List Truth} (each : ∀ it ∈ items, it.Real out) :
    (Truth.any items).Real out := by
  have go : ∀ (items : List Truth) (start : Truth), start.Real out → (∀ it ∈ items, it.Real out) →
      (items.foldl Truth.or start).Real out := by
    intro items
    induction items with
    | nil => exact fun _ start _ => start
    | cons it rest ih =>
      exact fun _ start each => ih _ (start.or (each it (by simp)))
        fun other isIn => each other (List.mem_cons_of_mem _ isIn)
  exact go items no real_no each

end Truth

/-- It is not known, and nothing can be done about that. -/
def Level.idle (it : Level) : Prop := it ≠ .done ∧ it ≠ .maybe

instance (it : Level) : Decidable it.idle := inferInstanceAs (Decidable (_ ∧ _))

/-- Something fails for certain if one part does, and there is nothing to do about that as soon as
there is nothing to do about any part. For holding, it is the other way round. -/
theorem all_levels (items : List Truth) :
    ((Truth.all items).prof.hold = .done ↔ ∀ it ∈ items, it.prof.hold = .done) ∧
    ((Truth.all items).prof.hold.idle ↔ ∃ it ∈ items, it.prof.hold.idle) ∧
    ((Truth.all items).prof.fail = .done ↔ ∃ it ∈ items, it.prof.fail = .done) ∧
    ((Truth.all items).prof.fail.idle ↔ ∀ it ∈ items, it.prof.fail.idle) := by
  have holds : ∀ a b : Level, (a.and b = .done ↔ a = .done ∧ b = .done) ∧
      ((a.and b).idle ↔ a.idle ∨ b.idle) := by decide
  have fails : ∀ a b : Level, (a.or b = .done ↔ a = .done ∨ b = .done) ∧
      ((a.or b).idle ↔ a.idle ∧ b.idle) := by decide
  have go : ∀ (items : List Truth) (start : Truth),
      ((items.foldl Truth.and start).prof.hold = .done ↔
        start.prof.hold = .done ∧ ∀ it ∈ items, it.prof.hold = .done) ∧
      ((items.foldl Truth.and start).prof.hold.idle ↔
        start.prof.hold.idle ∨ ∃ it ∈ items, it.prof.hold.idle) ∧
      ((items.foldl Truth.and start).prof.fail = .done ↔
        start.prof.fail = .done ∨ ∃ it ∈ items, it.prof.fail = .done) ∧
      ((items.foldl Truth.and start).prof.fail.idle ↔
        start.prof.fail.idle ∧ ∀ it ∈ items, it.prof.fail.idle) := by
    intro items
    induction items with
    | nil => intro start; simp
    | cons it rest ih =>
      intro start
      have ⟨one, two, three, four⟩ := ih (start.and it)
      simp only [List.foldl_cons, one, two, three, four, Truth.prof_and, Prof.and, (holds _ _).1,
        (holds _ _).2, (fails _ _).1, (fails _ _).2, List.mem_cons, forall_eq_or_imp,
        exists_eq_or_imp, and_assoc, or_assoc]
      exact ⟨trivial, trivial, trivial, trivial⟩
  have := go items .yes
  simpa [Truth.all, Prof.yes, Level.idle] using this

theorem any_levels (items : List Truth) :
    ((Truth.any items).prof.hold = .done ↔ ∃ it ∈ items, it.prof.hold = .done) ∧
    ((Truth.any items).prof.hold.idle ↔ ∀ it ∈ items, it.prof.hold.idle) := by
  have holds : ∀ a b : Level, (a.or b = .done ↔ a = .done ∨ b = .done) ∧
      ((a.or b).idle ↔ a.idle ∧ b.idle) := by decide
  have go : ∀ (items : List Truth) (start : Truth),
      ((items.foldl Truth.or start).prof.hold = .done ↔
        start.prof.hold = .done ∨ ∃ it ∈ items, it.prof.hold = .done) ∧
      ((items.foldl Truth.or start).prof.hold.idle ↔
        start.prof.hold.idle ∧ ∀ it ∈ items, it.prof.hold.idle) := by
    intro items
    induction items with
    | nil => intro start; simp
    | cons it rest ih =>
      intro start
      have ⟨one, two⟩ := ih (start.or it)
      simp only [List.foldl_cons, one, two, Truth.prof_or, Prof.or, (holds _ _).1, (holds _ _).2,
        List.mem_cons, forall_eq_or_imp, exists_eq_or_imp, and_assoc, or_assoc]
      exact ⟨trivial, trivial⟩
  have := go items .no
  simpa [Truth.any, Prof.no, Level.idle] using this

/-- If there is nothing to ask for something, and nothing to wait for, it is not open. -/
theorem quiet {it : Next} (real : it.Real False) (none : it.wants = []) : it.level ≠ .maybe := by
  cases it with
  | first step =>
    cases step with
    | wait request => exact real.elim
    | ask nodes => exact absurd none real
  | doubt step => cases step <;> exact fun is => nomatch is
  | _ => exact fun is => nomatch is

/-! ### What a rule makes of a window -/

/-- The rules of a program with what they come to in a scene. -/
def Scene.weighed (s : Scene) (rules : List Rule) : List (Action × Truth) :=
  rules.map fun rule => (rule.action, s.weigh rule)

theorem weighed_iff {s : Scene} {rules : List Rule} {number : Nat} {action : Action} {truth : Truth} :
    (s.weighed rules)[number]? = some (action, truth) ↔
      ∃ rule, rules[number]? = some rule ∧ rule.action = action ∧ s.weigh rule = truth := by
  unfold Scene.weighed
  rw [List.getElem?_map, Option.map_eq_some_iff]
  simp only [Prod.mk.injEq]

theorem weigh_filter {s : Scene} {rule : Rule} {hide : Bool} (is : rule.action = .filter hide) :
    s.weigh rule = (s.eval rule.condition).failingOnlyIf (s.strictly.eval rule.condition) := by
  unfold Scene.weigh; rw [is]

theorem weigh_other {s : Scene} {rule : Rule} (is : ∀ hide, rule.action ≠ .filter hide) :
    s.weigh rule = s.eval rule.condition := by
  unfold Scene.weigh
  split
  · next hide known => exact absurd known (is hide)
  · rfl

theorem failingOnlyIf_yes {it strict : Truth} (yes : it.failingOnlyIf strict = .yes) : it = .yes := by
  cases strict <;> cases it <;> first | rfl | exact nomatch yes

/-- What is said to hold does. -/
theorem weigh_yes {s : Scene} {rule : Rule} (yes : s.weigh rule = .yes) : s.eval rule.condition = .yes := by
  unfold Scene.weigh at yes
  dsimp only at yes
  split at yes
  · exact failingOnlyIf_yes yes
  · exact yes

/-- A filter only fails if it does so without the answers that nothing backs. -/
theorem weigh_no {it : Situation} {program : Program} {rule : Rule} {hide : Bool}
    (is : rule.action = .filter hide) (no : (it.after program).weigh rule = .no) :
    (it.after program).strictly.eval rule.condition = .no := by
  rw [weigh_filter is] at no
  cases strict : (it.after program).strictly.eval rule.condition with
  | no => rfl
  | yes =>
    rw [strict] at no
    have no : (it.after program).eval rule.condition = .known false := no
    have ⟨w, fits⟩ := World.exists_fits it program
    have := (World.certain fits no).symm.trans
      (World.certain_strictly fits.weaker (known := true) strict)
    exact nomatch this
  | unknown strict' =>
    rw [strict] at no
    cases ordinary : (it.after program).eval rule.condition <;> rw [ordinary] at no <;> exact nomatch no

theorem Truth.Honest.failingOnlyIf {it strict : Truth} (honest : it.Honest) (other : strict.Honest) :
    (it.failingOnlyIf strict).Honest := by
  cases strict with
  | unknown strict =>
    cases it with
    | yes => exact Truth.good_yes.honest
    | no => exact ⟨fun known => (nomatch known), fun known => (nomatch other.2 known)⟩
    | unknown it => exact ⟨fun known => (nomatch honest.1 known), fun known => (nomatch other.2 known)⟩
  | _ => exact honest

theorem Truth.Honest.orFalse {it : Truth} (honest : it.Honest) : it.orFalse.Honest := by
  cases it with
  | unknown it =>
    unfold Truth.orFalse
    dsimp only
    split
    · exact ⟨fun known => (nomatch honest.1 known), fun known => (nomatch honest.1 known)⟩
    · exact Truth.good_no.honest
  | yes => exact honest
  | no => exact honest

theorem honest_weigh {s : Scene} (fine : s.Fine) (rule : Rule) : (s.weigh rule).Honest := by
  have ordinary := (Scene.good_eval fine rule.condition).honest
  have strict := (Scene.good_eval fine.strictly rule.condition).honest
  unfold Scene.weigh
  dsimp only
  split
  · exact ordinary.failingOnlyIf strict
  · exact ordinary

theorem real_weigh {s : Scene} {out : Prop} (real : s.Real out) (rule : Rule) :
    (s.weigh rule).Real out := by
  unfold Scene.weigh
  dsimp only
  split
  · exact (real.eval _).failingOnlyIf (Scene.Real.eval (s := s.strictly) real _)
  · exact real.eval _

/-! ### Parts of a ruling, by rules -/

theorem hidden_iff {s : Scene} {rules : List Rule} :
    (s.judge rules true).hiddenBy.isSome = true ↔
      ∃ rule ∈ rules, ∃ hide, rule.action = .filter hide ∧ (s.weigh rule).isOut hide = true := by
  show (((filters (s.weighed rules)).find? fun (_, hide, truth) => truth.isOut hide).map (·.1)).isSome =
    true ↔ _
  rw [Option.isSome_map, List.find?_isSome]
  constructor
  · rintro ⟨⟨number, hide, truth⟩, isIn, out⟩
    obtain ⟨rule, there, is, rfl⟩ := weighed_iff.1 (mem_filters.1 isIn)
    exact ⟨rule, List.mem_of_getElem? there, hide, is, out⟩
  · rintro ⟨rule, isIn, hide, is, out⟩
    obtain ⟨number, there⟩ := List.mem_iff_getElem?.1 isIn
    exact ⟨(number, hide, s.weigh rule), mem_filters.2 (weighed_iff.2 ⟨rule, there, is, rfl⟩), out⟩

theorem undecided_iff {s : Scene} {rules : List Rule} :
    (s.judge rules true).undecided = [] ↔
      ∀ rule ∈ rules, ∀ hide, rule.action = .filter hide → (s.weigh rule).open? = none := by
  show (filters (s.weighed rules)).filterMap (fun (number, _, truth) => truth.open?.map (number, ·)) =
    [] ↔ _
  rw [List.filterMap_eq_nil_iff]
  constructor
  · intro none rule isIn hide is
    obtain ⟨number, there⟩ := List.mem_iff_getElem?.1 isIn
    simpa using none (number, hide, s.weigh rule) (mem_filters.2 (weighed_iff.2 ⟨rule, there, is, rfl⟩))
  · rintro none ⟨number, hide, truth⟩ isIn
    obtain ⟨rule, there, is, rfl⟩ := weighed_iff.1 (mem_filters.1 isIn)
    simpa using none rule (List.mem_of_getElem? there) hide is

theorem holding_iff {s : Scene} {rules : List Rule} {kind : Action → Bool} :
    (holding (chosen kind (s.weighed rules))).isSome = true ↔
      ∃ rule ∈ rules, kind rule.action = true ∧ s.weigh rule = .yes := by
  rw [holding_isSome]
  constructor
  · rintro ⟨number, isIn⟩
    obtain ⟨action, is, among⟩ := mem_chosen.1 isIn
    obtain ⟨rule, there, rfl, yes⟩ := weighed_iff.1 among
    exact ⟨rule, List.mem_of_getElem? there, is, yes⟩
  · rintro ⟨rule, isIn, is, yes⟩
    obtain ⟨number, there⟩ := List.mem_iff_getElem?.1 isIn
    exact ⟨number, mem_chosen.2 ⟨_, is, weighed_iff.2 ⟨rule, there, rfl, yes⟩⟩⟩

end Wminspect
