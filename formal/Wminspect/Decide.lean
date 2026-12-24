import Wminspect.Relate
import Wminspect.Steps

/-!
# Decisions

They are worked out one after the other, each from the ones before it. Whatever holds of all of
them can be shown in the same order. This has what holds in every situation.
-/

namespace Wminspect

/-! ### One after the other -/

def fold {α δ : Type} (next : Array α → δ → α) (items : List δ) : Array α :=
  items.foldl (init := #[]) fun done item => done.push (next done item)

theorem fold_snoc {α δ : Type} (next : Array α → δ → α) (items : List δ) (item : δ) :
    fold next (items ++ [item]) = (fold next items).push (next (fold next items) item) := by
  simp [fold, List.foldl_append]

theorem size_fold {α δ : Type} (next : Array α → δ → α) (items : List δ) :
    (fold next items).size = items.length := by
  have all : ∀ (items : List δ) (start : Array α), (items.foldl (init := start) fun done item =>
      done.push (next done item)).size = start.size + items.length := by
    intro items
    induction items with
    | nil => intro start; rfl
    | cons item rest ih => intro start; rw [List.foldl_cons, ih]; simp; omega
  simpa [fold] using all items #[]

theorem getD_push {α : Type} (items : Array α) (item none : α) (node : Nat) :
    (items.push item).getD node none = if node = items.size then item else items.getD node none := by
  rw [Array.getD_eq_getD_getElem?, Array.getD_eq_getD_getElem?, Array.getElem?_push]
  split <;> rfl

/-- What holds of nothing, and of each decision if it holds of the ones before it, holds of
all of them. Here for two ways to work them out. -/
theorem fold_both {α β δ : Type} {holds : Nat → α → β → Prop} {none : α} {none' : β}
    {next : Array α → δ → α} {next' : Array β → δ → β} {items : List δ}
    (nothing : ∀ node, holds node none none')
    (put : ∀ node item, items[node]? = some item →
      (∀ other, holds other ((fold next (items.take node)).getD other none)
        ((fold next' (items.take node)).getD other none')) →
      holds node (next (fold next (items.take node)) item) (next' (fold next' (items.take node)) item))
    (count : Nat) : ∀ node, holds node ((fold next (items.take count)).getD node none)
      ((fold next' (items.take count)).getD node none') := by
  induction count with
  | zero => intro node; simpa [fold] using nothing node
  | succ count ih =>
    cases known : items[count]? with
    | none =>
      have : items.length ≤ count := List.getElem?_eq_none_iff.1 known
      rw [List.take_of_length_le (by omega)]
      rwa [List.take_of_length_le this] at ih
    | some item =>
      have ⟨isIn, is⟩ := List.getElem?_eq_some_iff.1 known
      have size {γ : Type} (next : Array γ → δ → γ) : (fold next (items.take count)).size = count := by
        rw [size_fold, List.length_take]; omega
      intro node
      rw [List.take_succ_eq_append_getElem isIn, is, fold_snoc, fold_snoc, getD_push, getD_push, size, size]
      split
      · next same => subst same; exact put _ _ known ih
      · exact ih node

theorem fold_all {α δ : Type} {holds : Nat → α → Prop} {none : α} {next : Array α → δ → α}
    {items : List δ} (nothing : ∀ node, holds node none)
    (put : ∀ node item, items[node]? = some item →
      (∀ other, holds other ((fold next (items.take node)).getD other none)) →
      holds node (next (fold next (items.take node)) item))
    (count : Nat) (node : Nat) : holds node ((fold next (items.take count)).getD node none) :=
  fold_both (holds := fun node it (_ : α) => holds node it) (next' := next) (none' := none) nothing put
    count node

/-! ### A single decision -/

/-- What it can come to as long as answers that nothing backs do not count. -/
def Standing.strictly (it : Standing) : Possible := it.strict.getD it.possible

/-- There is the same to go through. -/
structure Possible.Same (a b : Possible) : Prop where
  through : ∀ f, a.through f = b.through f
  toOne : a.toOne.level = b.toOne.level

theorem Possible.Same.refl (it : Possible) : it.Same it := ⟨fun _ => rfl, rfl⟩

theorem Change.possible_congr {change : Change} {a a' b b' : Possible} (first : a.Same a')
    (second : b.Same b') (it : change.possible a' b') : change.possible a b where
  through := fun f g goOn => by rw [first.through, second.through]; exact it.through f g goOn
  toOne := by rw [first.toOne, second.toOne]; exact it.toOne

namespace Scene
variable {s : Scene} {ledger : Ledger} {id : Nat} {decision : Decision}

theorem decide_unmet (unmet : s.meets decision.needs = false) :
    s.decide ledger id decision = .nothing := by simp [decide, unmet]

theorem decide_possible (met : s.meets decision.needs = true) :
    (s.decide ledger id decision).possible =
      Wminspect.possible (s.question ledger id decision).answer (s.try? decision.branches) := by
  simp [decide, met]

theorem good_try (fine : s.Fine) (branches : List Branch) :
    ∀ one ∈ s.try? branches, one.whenever.Good := by
  intro one isIn
  obtain ⟨branch, _, rfl⟩ := List.mem_map.1 isIn
  exact good_eval fine _

theorem Fine.strictly (fine : s.Fine) : s.strictly.Fine := fine

theorem decide_strict (met : s.meets decision.needs = true) :
    (s.decide ledger id decision).strict =
      let whole := Wminspect.possible (s.question ledger id decision).answer (s.try? decision.branches)
      let strict := Wminspect.possible (s.question ledger id decision).strictAnswer
        (s.strictly.try? decision.branches)
      if value? whole.single != none && strict.single == whole.single then none else some strict := by
  simp [decide, met]

/-- The strict reading is only left out where there is no difference. -/
theorem decide_strictly (fine : s.Fine) (met : s.meets decision.needs = true) :
    (s.decide ledger id decision).strictly.Same
      (Wminspect.possible (s.question ledger id decision).strictAnswer
        (s.strictly.try? decision.branches)) := by
  unfold Standing.strictly
  rw [decide_strict met, decide_possible met]
  dsimp only
  split
  · next same =>
    simp only [Bool.and_eq_true, bne_iff_ne, ne_eq, beq_iff_eq] at same
    obtain ⟨known, same⟩ := same
    have fine' := fine_possible (last := (s.question ledger id decision).answer)
      (good_try fine decision.branches)
    have strict := fine_possible (last := (s.question ledger id decision).strictAnswer)
      (good_try fine.strictly decision.branches)
    cases one : (Wminspect.possible (s.question ledger id decision).answer
        (s.try? decision.branches)).single with
    | err why => rw [one] at known; exact absurd rfl known
    | ok value =>
      rw [one] at same
      refine ⟨fun f => ?_, ?_⟩
      · rw [Option.getD_none, Possible.through_single fine' one, Possible.through_single strict same]
      · rw [Option.getD_none, ← Possible.level_single fine', ← Possible.level_single strict, one, same]
  · exact .refl _

theorem fine_decide (fine : s.Fine) : (s.decide ledger id decision).Fine := by
  cases met : s.meets decision.needs with
  | false => rw [decide_unmet met]; exact Standing.fine_nothing
  | true =>
    refine ⟨?_, fun possible known => ?_, ?_⟩
    · rw [decide_possible met]; exact fine_possible (good_try fine _)
    · rw [decide_strict met] at known
      dsimp only at known
      split at known
      · exact nomatch known
      · cases known; exact fine_possible (good_try fine.strictly _)
    · simp [decide, met]

/-- Of several values, at most this many. -/
def _root_.Wminspect.Standing.Within (most : Nat) (it : Standing) : Prop :=
  it.possible.branches.length < most ∧ it.strictly.branches.length < most

theorem _root_.Wminspect.length_possible (answer : Result) (tried : List Tried) :
    (possible answer tried).branches.length ≤ tried.length := by
  induction tried with
  | nil => exact Nat.le_refl _
  | cons one rest ih =>
    unfold possible
    split
    · exact Nat.zero_le _
    · exact Nat.le_succ_of_le ih
    · dsimp only
      split
      · exact Nat.succ_le_succ ih
      · exact Nat.le_succ_of_le ih

theorem within_decide : (s.decide ledger id decision).Within (decision.branches.length + 1) := by
  cases met : s.meets decision.needs with
  | false => rw [decide_unmet met]; exact ⟨Nat.succ_pos _, Nat.succ_pos _⟩
  | true =>
    have all (s : Scene) (answer : Result) :
        (Wminspect.possible answer (s.try? decision.branches)).branches.length <
          decision.branches.length + 1 :=
      Nat.lt_succ_of_le (by simpa [try?] using length_possible answer (s.try? decision.branches))
    refine ⟨by rw [decide_possible met]; exact all _ _, ?_⟩
    unfold Standing.strictly
    rw [decide_strict met]
    dsimp only
    split
    · rw [Option.getD_none, decide_possible met]; exact all _ _
    · exact all _ _

end Scene

/-! ### All of them -/

/-- How many values there are to go through for a decision, at most. -/
def Program.most (program : Program) (node : Nat) : Nat :=
  match program.decisions[node]? with
  | some it => it.branches.length + 1
  | none => 1

/-- Every condition in it. -/
def Program.conditions (program : Program) : List Cond :=
  program.decisions.flatMap (·.branches.map (·.whenever)) ++ program.rules.map (·.condition)

/-- No condition names so many decisions twice that the engine would not go through all of their
values. -/
def Program.Small (program : Program) (limit : Option Nat) : Prop :=
  ∀ condition ∈ program.conditions, ∀ most, limit = some most →
    ((Scene.again condition.nodes).map program.most).foldl (· * ·) 1 ≤ most

/-- What holds of the scene of every situation. -/
structure Scene.Sound (s : Scene) (program : Program) : Prop where
  fine : s.Fine
  bare : s.assumed = []
  plain : s.strict = false
  within : ∀ node, (s.nodes node).Within (program.most node)

namespace Scene.Sound
variable {s : Scene} {program : Program}

theorem view (sound : s.Sound program) : s.view = fun node => (s.nodes node).possible := by
  funext node; simp [Scene.view, strictly?, sound.plain]

theorem view_strictly (_ : s.Sound program) :
    s.strictly.view = fun node => (s.nodes node).strictly := by
  funext node; simp [Scene.view, strictly?, Scene.strictly, Standing.strictly]

theorem small (sound : s.Sound program) (it : program.Small s.limit) {condition : Cond}
    (isIn : condition ∈ program.conditions) : s.Small condition ∧ s.strictly.Small condition := by
  have less {f g : Nat → Nat} (all : ∀ node, f node ≤ g node) (nodes : List Nat) :
      ∀ a b, a ≤ b → (nodes.map f).foldl (· * ·) a ≤ (nodes.map g).foldl (· * ·) b := by
    induction nodes with
    | nil => exact fun _ _ it => it
    | cons node rest ih => exact fun _ _ it => ih _ _ (Nat.mul_le_mul it (all node))
  refine ⟨fun most known => ?_, fun most known => ?_⟩
  · refine Nat.le_trans (less (fun node => ?_) _ _ _ (Nat.le_refl _)) (it _ isIn _ known)
    rw [Scene.width_view, sound.view]
    exact (sound.within node).1
  · refine Nat.le_trans (less (fun node => ?_) _ _ _ (Nat.le_refl _)) (it _ isIn _ known)
    rw [Scene.width_view, sound.view_strictly]
    exact (sound.within node).2

end Scene.Sound

namespace Situation

/-- The scene in which a decision is worked out: with the ones before it. -/
def before (it : Situation) (program : Program) (node : Nat) : Scene :=
  it.scene (it.standings (program.decisions.take node))

theorem standings_fold (it : Situation) (decisions : List Decision) : it.standings decisions =
    fold (fun nodes decision => (it.scene nodes).decide it.ledger nodes.size decision) decisions := rfl

theorem size_before (it : Situation) {program : Program} {node : Nat} {decision : Decision}
    (known : program.decisions[node]? = some decision) :
    (it.standings (program.decisions.take node)).size = node := by
  have ⟨isIn, _⟩ := List.getElem?_eq_some_iff.1 known
  rw [standings_fold, size_fold, List.length_take]
  omega

/-- What holds of nothing, and of each decision if it holds of the ones before it, holds of all of
them, and of those that some decision comes after. -/
theorem all_nodes (it : Situation) (program : Program) {holds : Nat → Standing → Prop}
    (nothing : ∀ node, holds node .nothing)
    (put : ∀ node decision, program.decisions[node]? = some decision →
      (∀ other, holds other ((it.before program node).nodes other)) →
      holds node ((it.before program node).decide it.ledger node decision)) :
    (∀ count node, holds node ((it.before program count).nodes node)) ∧
      ∀ node, holds node ((it.after program).nodes node) := by
  have all := fold_all (items := program.decisions) (none := Standing.nothing) (holds := holds)
    (next := fun nodes decision => (it.scene nodes).decide it.ledger nodes.size decision) nothing
    (fun node decision known before => by
      show holds node ((it.before program node).decide it.ledger
        (it.standings (program.decisions.take node)).size decision)
      rw [it.size_before known]
      exact put node decision known before)
  refine ⟨all, ?_⟩
  have := all program.decisions.length
  rwa [List.take_length] at this

/-- The same for two situations. -/
theorem both_nodes (a b : Situation) (program : Program) {holds : Nat → Standing → Standing → Prop}
    (nothing : ∀ node, holds node .nothing .nothing)
    (put : ∀ node decision, program.decisions[node]? = some decision →
      (∀ other, holds other ((a.before program node).nodes other) ((b.before program node).nodes other)) →
      holds node ((a.before program node).decide a.ledger node decision)
        ((b.before program node).decide b.ledger node decision)) :
    ∀ node, holds node ((a.after program).nodes node) ((b.after program).nodes node) := by
  have := fold_both (items := program.decisions) (none := Standing.nothing) (none' := Standing.nothing)
    (holds := holds)
    (next := fun nodes decision => (a.scene nodes).decide a.ledger nodes.size decision)
    (next' := fun nodes decision => (b.scene nodes).decide b.ledger nodes.size decision) nothing
    (fun node decision known before => by
      show holds node ((a.before program node).decide a.ledger
        (a.standings (program.decisions.take node)).size decision)
        ((b.before program node).decide b.ledger
          (b.standings (program.decisions.take node)).size decision)
      rw [a.size_before known, b.size_before known]
      exact put node decision known before)
    program.decisions.length
  rwa [List.take_length] at this

theorem sound_nodes (it : Situation) (program : Program) :
    (∀ node, (it.before program node).Sound program) ∧ (it.after program).Sound program := by
  have ⟨before, after⟩ := it.all_nodes program (holds := fun node standing =>
      standing.Fine ∧ standing.Within (program.most node))
    (fun node => ⟨Standing.fine_nothing, by
      unfold Program.most
      split <;> exact ⟨Nat.succ_pos _, Nat.succ_pos _⟩⟩)
    (fun node decision known before => ⟨Scene.fine_decide fun other => (before other).1, by
      unfold Program.most; rw [known]; exact Scene.within_decide⟩)
  exact ⟨fun node => ⟨fun other => (before node other).1, rfl, rfl, fun other => (before node other).2⟩,
    ⟨fun other => (after other).1, rfl, rfl, fun other => (after other).2⟩⟩

end Situation

end Wminspect
