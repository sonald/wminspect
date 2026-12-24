import Wminspect.Decide

/-!
# Questions

What the question of a decision comes to, in the ordinary reading and without the answers that
nothing backs, and when it can be put at all.
-/

namespace Wminspect

/-- A value stays the same value, and the lack of one changes by its level. -/
theorem Change.result_iff (change : Change) {a b : Result} :
    change.result a b ↔ change.may a.level b.level = true ∧ ∀ value, a = .ok value → b = .ok value := by
  cases a with
  | ok a => cases b with
    | ok b =>
      simp only [result, Result.level, change.same, Result.ok.injEq, true_and]
      exact ⟨fun same _ is => same ▸ is, fun all => (all a rfl).symm⟩
    | err b =>
      refine ⟨False.elim, fun ⟨_, all⟩ => ?_⟩
      exact nomatch all a rfl
  | err a => cases b with
    | ok b =>
      refine ⟨fun any => ⟨any _, fun _ is => nomatch is⟩, fun ⟨may, _⟩ => ?_⟩
      exact change.any _ (fun done => Next.of_ne_done a (Next.level_done.1 done)) may
    | err b => exact ⟨fun may => ⟨may, fun _ is => nomatch is⟩, fun ⟨may, _⟩ => may⟩

theorem Result.level_done {it : Result} (done : it.level = .done) : ∃ value, it = .ok value := by
  cases it with
  | ok value => exact ⟨value, rfl⟩
  | err why => exact absurd (Next.level_done.1 done) (Next.of_ne_done why)

theorem Result.level_never {it : Result} (never : it.level = .never) : it = .err .missing := by
  cases it with
  | ok value => exact nomatch never
  | err why =>
    have := Next.level_never.1 never
    cases why <;> first | rfl | exact nomatch this

/-! ### Without the answers that nothing backs -/

/-- How far one is from an answer then. -/
def strictLevel (answer : Level) (backed : Bool) (sure : Level) : Level :=
  if answer = .done ∧ backed = false then .doubt
  else match sure with
    | .never | .fading | .doubt => .doubt
    | .maybe => match answer with
      | .done => .maybe
      | .never => .fading
      | other => other
    | .done => answer

theorem Posed.level_strictAnswer (it : Posed) :
    it.strictAnswer.level = strictLevel it.answer.level it.backed it.sure.level := by
  obtain ⟨answer, backed, sure, shown⟩ := it
  cases answer with
  | ok value =>
    cases backed with
    | false => rfl
    | true => rcases sure with _ | (_ | _) | (_ | _) | _ <;> rfl
  | err why =>
    rcases why with _ | _ | _ | (_ | _) <;> rcases sure with _ | _ | (_ | _) | _ <;> rfl

theorem Posed.strictAnswer_ok {it : Posed} {value : Value} :
    it.strictAnswer = .ok value ↔ it.answer = .ok value ∧ it.backed = true ∧ it.sure = .done := by
  obtain ⟨answer, backed, sure, shown⟩ := it
  cases answer with
  | ok other =>
    cases backed with
    | false => simp [strictAnswer]
    | true => cases sure <;> simp [strictAnswer]
  | err why => cases sure <;> cases why <;> simp [strictAnswer]

/-- `Standing::to_be_sure`, by levels. -/
def surely : Level → Level
  | .never | .done => .done
  | .fading | .maybe => .maybe
  | .doubt => .doubt

theorem Standing.level_toBeSure (it : Standing) :
    it.toBeSure.level = surely it.strictly.toOne.level := by
  unfold Standing.toBeSure Standing.strictly
  cases (it.strict.getD it.possible).toOne with
  | doubt step => cases step <;> rfl
  | _ => rfl

namespace Scene

theorem toBeSure_cons (s : Scene) (node : Nat) (nodes : List Nat) (start : Next) :
    (node :: nodes).foldl (fun all node => all.and (s.nodes node).toBeSure) start =
      nodes.foldl (fun all node => all.and (s.nodes node).toBeSure) (start.and (s.nodes node).toBeSure) :=
  rfl

/-- One can only be sure of a question if one is of each decision it passes on. -/
theorem sure_nodes {s : Scene} {nodes : List Nat} (sure : s.toBeSure nodes = .done) :
    ∀ node ∈ nodes, (s.nodes node).toBeSure = .done := by
  have both : ∀ a b : Level, a.and b = .done → a = .done ∧ b = .done := by decide
  have all : ∀ (nodes : List Nat) (start : Next),
      nodes.foldl (fun all node => all.and (s.nodes node).toBeSure) start = .done →
      start = .done ∧ ∀ node ∈ nodes, (s.nodes node).toBeSure = .done := by
    intro nodes
    induction nodes with
    | nil => exact fun _ sure => ⟨sure, fun _ isIn => nomatch isIn⟩
    | cons node rest ih =>
      intro start sure
      have ⟨first, others⟩ := ih _ sure
      have ⟨before, this⟩ := both _ _ ((Next.level_and _ _).symm.trans (Next.level_done.2 first))
      refine ⟨Next.level_done.1 before, fun other isIn => ?_⟩
      rcases List.mem_cons.1 isIn with rfl | isIn
      · exact Next.level_done.1 this
      · exact others _ isIn
  exact (all nodes .done sure).2

/-- How sure one is of a question changes with the decisions it passes on. -/
theorem sure_change {change : Change} {s t : Scene} (nodes : List Nat)
    (each : ∀ node ∈ nodes, change.may (s.nodes node).toBeSure.level (t.nodes node).toBeSure.level = true) :
    change.may (s.toBeSure nodes).level (t.toBeSure nodes).level = true := by
  have all : ∀ (nodes : List Nat) (a b : Next), change.may a.level b.level = true →
      (∀ node ∈ nodes, change.may (s.nodes node).toBeSure.level (t.nodes node).toBeSure.level = true) →
      change.may (nodes.foldl (fun all node => all.and (s.nodes node).toBeSure) a).level
        (nodes.foldl (fun all node => all.and (t.nodes node).toBeSure) b).level = true := by
    intro nodes
    induction nodes with
    | nil => exact fun _ _ start _ => start
    | cons node rest ih =>
      intro a b start each
      refine ih _ _ ?_ fun other isIn => each other (List.mem_cons_of_mem _ isIn)
      rw [Next.level_and, Next.level_and]
      exact change.and _ _ start _ _ (each node (by simp))
  exact all nodes _ _ (change.same _) each

/-! ### Whether it can be put -/

theorem level_blocked {read : List Result} {why : Why} (is : blocked read = some why) :
    (Next.of why).level = .maybe := by
  unfold blocked at is
  dsimp only at is
  split at is
  · obtain ⟨request, _, rfl⟩ := Option.map_eq_some_iff.1 is; rfl
  · cases is; rfl

/-- It can be put as soon as nothing that it passes on is open. -/
theorem blocked_none {read : List Result} (real : ∀ one ∈ read, one.Real True) :
    blocked read = none ↔ ∀ one ∈ read, one.level ≠ .maybe := by
  unfold blocked
  dsimp only
  constructor
  · intro none one isIn open'
    split at none
    · next wants =>
      rw [Option.map_eq_none_iff, List.findSome?_eq_none_iff] at none
      rw [List.flatMap_eq_nil_iff] at wants
      have quiet := none one isIn
      have wants := wants one isIn
      have real := real one isIn
      cases one with
      | ok value => exact nomatch open'
      | err why =>
        cases why with
        | missing => exact nomatch open'
        | pending request => exact nomatch quiet
        | idle nodes => exact real wants
        | doubt step => cases step <;> exact nomatch open'
    · exact nomatch none
  · intro quiet
    split
    · rw [Option.map_eq_none_iff, List.findSome?_eq_none_iff]
      intro one isIn
      have quiet := quiet one isIn
      split
      · exact absurd rfl quiet
      · rfl
    · next some =>
      refine (some ?_).elim
      rw [List.flatMap_eq_nil_iff]
      intro one isIn
      have quiet := quiet one isIn
      split
      · exact absurd rfl quiet
      · rfl

/-! ### Steps -/

theorem real_blocked {out : Prop} {read : List Result} (real : ∀ one ∈ read, one.Real out) {why : Why}
    (is : blocked read = some why) : (Next.of why).Real out := by
  unfold blocked at is
  dsimp only at is
  split at is
  · obtain ⟨request, found, rfl⟩ := Option.map_eq_some_iff.1 is
    obtain ⟨one, isIn, is⟩ := List.exists_of_findSome?_eq_some found
    have real := real one isIn
    split at is
    · cases is; exact real
    · exact nomatch is
  · next wants none => cases is; exact fun nil => none nil

theorem _root_.Wminspect.Standing.Real.toBeSure {out : Prop} {it : Standing} (real : it.Real out) :
    it.toBeSure.Real out := by
  have toOne : (it.strict.getD it.possible).toOne.Real out := by
    cases known : it.strict with
    | none => exact real.possible.toOne
    | some possible => exact (real.strict _ known).toOne
  revert toOne
  unfold Standing.toBeSure
  cases (it.strict.getD it.possible).toOne with
  | doubt step => cases step <;> exact id
  | first step => exact id
  | _ => exact fun _ => trivial

variable {s : Scene} {out : Prop}

theorem real_read (real : ∀ node, (s.nodes node).Real out) (input : Ref) : (s.read input).Real out := by
  cases input with
  | fact number => unfold read; dsimp only; split <;> trivial
  | node number => exact (real number).result

theorem real_sure (real : ∀ node, (s.nodes node).Real out) (nodes : List Nat) :
    (s.toBeSure nodes).Real out := by
  have all : ∀ (nodes : List Nat) (start : Next), start.Real out →
      (nodes.foldl (fun all node => all.and (s.nodes node).toBeSure) start).Real out := by
    intro nodes
    induction nodes with
    | nil => exact fun _ start => start
    | cons node rest ih => exact fun _ start => ih _ (start.and (real node).toBeSure)
  exact all nodes _ trivial

theorem real_question (real : ∀ node, (s.nodes node).Real out) {ledger : Ledger}
    (waits : ∀ id shown request, ledger id shown = .waiting request → out) (id : Nat)
    (decision : Decision) : (s.question ledger id decision).answer.Real out ∧
      (s.question ledger id decision).sure.Real out := by
  unfold question
  split
  · next inputs _ =>
    have sure := real_sure real (inputs.flatMap Ref.nodes)
    unfold pose
    dsimp only
    split
    · next why is =>
      refine ⟨real_blocked (fun one isIn => ?_) is, sure⟩
      obtain ⟨input, _, rfl⟩ := List.mem_map.1 isIn
      exact real_read real input
    · split
      · exact ⟨trivial, sure⟩
      · split
        · exact ⟨trivial, sure⟩
        · exact ⟨trivial, sure⟩
        · next is => exact ⟨waits _ _ _ is, sure⟩
        · exact ⟨List.cons_ne_nil _ _, sure⟩
  · exact ⟨trivial, trivial⟩

theorem real_strictAnswer {it : Posed} (answer : it.answer.Real out) (sure : it.sure.Real out) :
    it.strictAnswer.Real out := by
  obtain ⟨given, backed, same, shown⟩ := it
  unfold Posed.strictAnswer
  dsimp only at answer sure ⊢
  split
  · trivial
  · trivial
  · trivial
  · exact Next.Real.why sure
  · exact sure
  · exact answer

theorem real_decide (fine : s.assumed = []) (real : ∀ node, (s.nodes node).Real out) {ledger : Ledger}
    (waits : ∀ id shown request, ledger id shown = .waiting request → out) (id : Nat)
    (decision : Decision) : (s.decide ledger id decision).Real out := by
  have none : ∀ one ∈ s.assumed, one.2.Real out := by rw [fine]; exact fun _ isIn => nomatch isIn
  have tried (s : Scene) (real : s.Real out) :
      ∀ one ∈ s.try? decision.branches, one.whenever.Real out := by
    intro one isIn
    obtain ⟨branch, _, rfl⟩ := List.mem_map.1 isIn
    exact real.eval _
  have ⟨answer, sure⟩ := real_question real waits id decision
  cases met : s.meets decision.needs with
  | false => rw [decide_unmet met]; exact Standing.real_nothing
  | true =>
    have possible := real_possible answer (tried s ⟨real, none⟩)
    refine ⟨by rw [decide_possible met]; exact possible, fun strict known => ?_, ?_⟩
    · rw [decide_strict met] at known
      dsimp only at known
      split at known
      · exact nomatch known
      · cases known
        exact real_possible (real_strictAnswer answer sure) (tried s.strictly ⟨real, none⟩)
    · have := possible.single
      simpa [decide, met] using this

end Scene

/-- Whatever is open in a situation comes with something to do about it. -/
theorem Situation.real_nodes (it : Situation) (program : Program) {out : Prop}
    (waits : ∀ id shown request, it.ledger id shown = .waiting request → out) :
    (∀ count node, ((it.before program count).nodes node).Real out) ∧
      ∀ node, ((it.after program).nodes node).Real out :=
  it.all_nodes program (holds := fun _ standing => standing.Real out)
    (fun _ => Standing.real_nothing)
    fun node decision _ before => Scene.real_decide rfl before waits node decision

end Wminspect
