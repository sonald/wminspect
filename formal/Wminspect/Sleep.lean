import Wminspect.Judge
import Wminspect.Time

/-!
# Nothing changes while the engine sleeps

As long as nothing happens, the engine does nothing before the first of the times that it has
noted. Until then everything comes to the same.
-/

namespace Wminspect

/-! ### Events -/

/-- Events are remembered in the order in which they have happened. -/
def Ordered (events : List Event) : Prop :=
  events.Pairwise fun a b => a.time ≤ b.time ∧ a.id < b.id

theorem dropWhile_sorted {α : Type} {p : α → Bool} {items : List α}
    (sorted : items.Pairwise fun a b => p b = true → p a = true) :
    items.dropWhile p = items.filter (!p ·) := by
  induction items with
  | nil => rfl
  | cons one rest ih =>
    obtain ⟨first, others⟩ := List.pairwise_cons.1 sorted
    cases holds : p one with
    | true => simp [holds, ih others]
    | false =>
      have : ∀ other ∈ one :: rest, (!p other) = true := by
        intro other isIn
        cases List.mem_cons.1 isIn with
        | inl is => simp [is, holds]
        | inr isIn =>
          cases known : p other with
          | false => rfl
          | true => rw [first other isIn known] at holds; exact nomatch holds
      rw [List.filter_eq_self.2 this]
      simp [holds]

theorem takeWhile_sorted {α : Type} {p : α → Bool} {items : List α}
    (sorted : items.Pairwise fun a b => p b = true → p a = true) :
    items.takeWhile p = items.filter p := by
  induction items with
  | nil => rfl
  | cons one rest ih =>
    obtain ⟨first, others⟩ := List.pairwise_cons.1 sorted
    cases holds : p one with
    | true => simp [holds, ih others]
    | false =>
      have : ∀ other ∈ rest, ¬ p other = true := fun other isIn known => by
        rw [first other isIn known] at holds; exact nomatch holds
      simp [holds, List.filter_eq_nil_iff.2 this]

theorem select_filter {events : List Event} (ordered : Ordered events) (query : EventQuery)
    (now : Time) (upto : Nat) :
    select events query now upto = events.filter fun it =>
      (query.selects it && decide (it.id ≤ upto)) && !decide (it.time + query.last ≤ now) := by
  unfold select
  rw [dropWhile_sorted (ordered.imp fun ⟨time, _⟩ => by simp; omega),
    takeWhile_sorted ((ordered.filter _).imp fun ⟨_, id⟩ => by simp; omega),
    List.filter_filter, List.filter_filter]

/-- Without new events, a query goes on to select the same ones until the first of them does not
count any more. -/
theorem select_later {events : List Event} (ordered : Ordered events) {query : EventQuery}
    {now later : Time} {upto : Nat} (after : now ≤ later)
    (sleeps : ∀ first ∈ (select events query now upto).head?, later < first.time + query.last) :
    select events query later upto = select events query now upto := by
  have sorted : (select events query now upto).Pairwise fun a b => a.time ≤ b.time := by
    rw [select_filter ordered]
    exact (ordered.filter _).imp And.left
  have all : ∀ one ∈ select events query now upto, later < one.time + query.last := by
    intro one isIn
    cases same : select events query now upto with
    | nil => rw [same] at isIn; exact nomatch isIn
    | cons first rest =>
      rw [same] at isIn sleeps sorted
      have sleeps := sleeps first rfl
      cases List.mem_cons.1 isIn with
      | inl is => rw [is]; exact sleeps
      | inr isIn =>
        have : first.time ≤ one.time := (List.pairwise_cons.1 sorted).1 one isIn
        omega
  rw [select_filter ordered] at all
  rw [select_filter ordered, select_filter ordered]
  refine List.filter_congr fun one isIn => ?_
  cases rest : (query.selects one && decide (one.id ≤ upto)) with
  | false => rfl
  | true =>
    by_cases counts : one.time + query.last ≤ now
    · have : one.time + query.last ≤ later := by omega
      simp [counts, this]
    · have := all one (List.mem_filter.2 ⟨isIn, by simp [rest, counts]⟩)
      have : ¬ one.time + query.last ≤ later := by omega
      simp [counts, this]

/-! ### What is looked up -/

namespace Lull
variable {it : Lull} {now later : Time}

theorem fact_later (ordered : Ordered it.events) (after : now ≤ later) {number : Nat}
    (still : it.start? (.fact number) = none)
    (sleeps : ∀ wake ∈ it.expires now (.fact number), later < wake) :
    it.fact later number = it.fact now number := by
  unfold fact
  simp only [start?] at still
  simp only [expires] at sleeps
  cases source : it.sources number with
  | given => rfl
  | since start => rw [source] at still; exact nomatch still
  | recent what query =>
    rw [source] at sleeps
    dsimp only at sleeps ⊢
    rw [select_later ordered after fun first isIn => sleeps _ ?_]
    exact List.mem_map.2 ⟨first, by simpa using isIn, rfl⟩

theorem fact_clock {number : Nat} {start : Time} (is : it.start? (.fact number) = some start)
    (time : Time) : it.fact time number = .known (.number (time - start)) := by
  simp only [start?] at is
  unfold fact
  cases source : it.sources number with
  | since other => rw [source] at is; cases is; rfl
  | _ => rw [source] at is; exact nomatch is

/-- A clock compares in the same way until then. -/
theorem watch_later {start limit : Time} (began : start ≤ now) (after : now ≤ later)
    (sleeps : ∀ wake ∈ watch now start limit, later < wake) :
    compare (later - start) limit = compare (now - start) limit := by
  have first := sleeps (start + limit)
  have second := sleeps (start + limit + 1)
  simp only [watch, List.mem_filter, List.mem_cons, List.not_mem_nil, or_false, decide_eq_true_eq,
    true_or, or_true, true_and] at first second
  rcases Nat.lt_trichotomy (now - start) limit with less | same | more
  · rw [Nat.compare_eq_lt.2 less, Nat.compare_eq_lt.2 (by have := first (by omega); omega)]
  · rw [Nat.compare_eq_eq.2 same, Nat.compare_eq_eq.2 (by have := second (by omega); omega)]
  · rw [Nat.compare_eq_gt.2 more, Nat.compare_eq_gt.2 (by omega)]

/-- Two clocks go on to differ by the same. -/
theorem clocks_later {one other : Time} (began : one ≤ now) (began' : other ≤ now)
    (after : now ≤ later) :
    compare (later - one) (later - other) = compare (now - one) (now - other) := by
  rcases Nat.lt_trichotomy (now - one) (now - other) with less | same | more
  · rw [Nat.compare_eq_lt.2 less, Nat.compare_eq_lt.2 (by omega)]
  · rw [Nat.compare_eq_eq.2 same, Nat.compare_eq_eq.2 (by omega)]
  · rw [Nat.compare_eq_gt.2 more, Nat.compare_eq_gt.2 (by omega)]

end Lull

/-! ### What the language allows -/

namespace Lull

/-- Whether something stays as it is until something happens. -/
def stands (it : Lull) : Ref → Bool
  | .fact number => (it.sources number matches .given _)
  | .node _ => true

/-- What a comparison may be like. Clocks and numbers of events are numbers, and what a decision
comes to never is, so these are not compared with each other. -/
def allows (it : Lull) : Test → Bool
  | .one left check => (it.start? left).isNone || (check matches .number ..)
  | .two (.node _) right _ => it.stands right
  | .two left (.node _) _ => (it.start? left).isNone
  | .two left right check =>
    ((it.start? left).isNone && (it.start? right).isNone) || (check matches .numbers _)

end Lull

/-- What is compared. -/
def Test.refs : Test → List Ref
  | .one left _ => [left]
  | .two left right _ => [left, right]

/-- What is taken for granted: neither what a decision requires nor what its question passes on
changes by itself, which the checker sees to, events are remembered in their order, and clocks have
started. `Main.lean` makes sure of all this in each case that the engine has written. -/
structure Lull.Usual (it : Lull) (program : Program) (now : Time) : Prop where
  allows : ∀ condition ∈ program.conditions, ∀ test ∈ condition.tests, it.allows test = true
  needs : ∀ decision ∈ program.decisions, ∀ facts ∈ decision.needs, ∀ number ∈ facts,
    it.stands (.fact number) = true
  inputs : ∀ decision ∈ program.decisions, ∀ input ∈ decision.question.getD [], it.stands input = true
  ordered : Ordered it.events
  began : ∀ condition ∈ program.conditions, ∀ test ∈ condition.tests, ∀ what ∈ test.refs,
    ∀ start ∈ it.start? what, start ≤ now

instance (events : List Event) : Decidable (Ordered events) := inferInstanceAs (Decidable (List.Pairwise _ _))

instance (it : Lull) (program : Program) (now : Time) : Decidable (it.Usual program now) :=
  decidable_of_iff (_ ∧ _ ∧ _ ∧ _ ∧ _)
    ⟨fun ⟨allows, needs, inputs, ordered, began⟩ => ⟨allows, needs, inputs, ordered, began⟩,
      fun ⟨allows, needs, inputs, ordered, began⟩ => ⟨allows, needs, inputs, ordered, began⟩⟩

/-! ### What a condition comes to -/

/-- The same scene with other facts. -/
def Scene.at' (s : Scene) (facts : Nat → Fact) : Scene := { s with facts }

namespace Lull
variable {it : Lull} {now later : Time}

theorem stands_later {number : Nat} (stands : it.stands (.fact number) = true) (time : Time) :
    it.fact time number = it.fact now number := by
  simp only [Lull.stands] at stands
  unfold fact
  cases source : it.sources number with
  | given => rfl
  | _ => rw [source] at stands; exact nomatch stands

theorem test_later (ordered : Ordered it.events) (after : now ≤ later) {test : Test}
    (allowed : it.allows test = true) (began : ∀ what ∈ test.refs, ∀ start ∈ it.start? what, start ≤ now)
    (sleeps : ∀ wake ∈ it.wakes now test, later < wake) (s : Scene) :
    (s.at' (it.fact later)).test test = (s.at' (it.fact now)).test test := by
  cases test with
  | one left check =>
    cases left with
    | node => rfl
    | fact number =>
      simp only [wakes, List.mem_append] at sleeps
      cases clock : it.start? (.fact number) with
      | none =>
        have same := fact_later ordered after clock fun wake isIn => sleeps wake (.inl isIn)
        simp only [Scene.test, Scene.each, Scene.at', same]
      | some start =>
        cases check with
        | other => simp [allows, clock] at allowed
        | number op limit =>
          rw [clock] at sleeps
          have same := watch_later (began _ (List.mem_cons_self ..) _ clock) after fun wake isIn =>
            sleeps wake (.inr isIn)
          simp only [Scene.test, Scene.each, Scene.at', fact_clock clock, Check.holds, Compare.holds, same]
  | two left right check =>
    cases left with
    | node =>
      cases right with
      | node => rfl
      | fact number =>
        have same := stands_later (now := now) (number := number) allowed later
        simp only [Scene.test, Scene.each, Scene.at', same]
        rfl
    | fact number =>
      simp only [wakes, List.mem_append] at sleeps
      cases right with
      | node other =>
        have clock : it.start? (.fact number) = none := by simpa [allows] using allowed
        have same := fact_later ordered after clock fun wake isIn => sleeps wake (.inl isIn)
        simp only [Scene.test, Scene.each, Scene.at', same]
        rfl
      | fact other =>
        have ⟨left, right⟩ : (∀ start ∈ it.start? (.fact number), start ≤ now) ∧
            ∀ start ∈ it.start? (.fact other), start ≤ now := by simpa [Test.refs] using began
        cases clock : it.start? (.fact number) with
        | none =>
          have same := fact_later ordered after clock fun wake isIn => sleeps wake (.inl isIn)
          cases known : it.fact now number with
          | known value =>
            rw [known, clock] at sleeps
            dsimp only at sleeps
            cases clock' : it.start? (.fact other) with
            | none =>
              have same' := fact_later ordered after clock' fun wake isIn =>
                sleeps wake (.inr (List.mem_append_left _ isIn))
              simp only [Scene.test, Scene.each, Scene.at', same, same', known]
            | some start =>
              cases check with
              | others => simp [allows, clock, clock'] at allowed
              | numbers op =>
                cases value with
                | other => simp only [Scene.test, Scene.each, Scene.at', same, known, fact_clock clock', Compare.holds]
                | number limit =>
                  rw [clock'] at sleeps
                  have same' := watch_later (right _ clock') after fun wake isIn =>
                    sleeps wake (.inr (List.mem_append_right _ isIn))
                  have same' : compare limit (later - start) = compare limit (now - start) := by
                    rw [← Nat.compare_swap, same', Nat.compare_swap]
                  simp only [Scene.test, Scene.each, Scene.at', same, known, fact_clock clock', Compare.holds, same']
          | _ => simp only [Scene.test, Scene.each, Scene.at', same, known]
        | some start =>
          cases check with
          | others => simp [allows, clock] at allowed
          | numbers op =>
            rw [fact_clock clock, clock] at sleeps
            dsimp only at sleeps
            cases clock' : it.start? (.fact other) with
            | some start' =>
              have same := clocks_later (left _ clock) (right _ clock') after
              simp only [Scene.test, Scene.each, Scene.at', fact_clock clock, fact_clock clock', Compare.holds, same]
            | none =>
              have same' := fact_later ordered after clock' fun wake isIn =>
                sleeps wake (.inr (List.mem_append_left _ isIn))
              cases known : it.fact now other with
              | known value =>
                cases value with
                | other => simp only [Scene.test, Scene.each, Scene.at', same', known, fact_clock clock, Compare.holds]
                | number limit =>
                  rw [clock', known] at sleeps
                  have same := watch_later (left _ clock) after fun wake isIn =>
                    sleeps wake (.inr (List.mem_append_right _ isIn))
                  simp only [Scene.test, Scene.each, Scene.at', same', known, fact_clock clock, Compare.holds, same]
              | _ => simp only [Scene.test, Scene.each, Scene.at', same', known, fact_clock clock]

end Lull

namespace Scene
variable {s : Scene} {one other : Nat → Fact}

theorem combine_at {condition : Cond}
    (same : ∀ test ∈ condition.tests, ∀ s : Scene, (s.at' one).test test = (s.at' other).test test)
    (s : Scene) : (s.at' one).combine condition = (s.at' other).combine condition := by
  induction condition with
  | top => rfl
  | test it => exact same it (List.mem_singleton.2 rfl) s
  | not it ih => unfold combine; rw [ih same]
  | all a b first second =>
    unfold combine
    rw [first fun test isIn => same test (List.mem_append_left _ isIn),
      second fun test isIn => same test (List.mem_append_right _ isIn)]
  | any a b first second =>
    unfold combine
    rw [first fun test isIn => same test (List.mem_append_left _ isIn),
      second fun test isIn => same test (List.mem_append_right _ isIn)]

theorem caseByCase_at {condition : Cond}
    (same : ∀ test ∈ condition.tests, ∀ s : Scene, (s.at' one).test test = (s.at' other).test test)
    (nodes : List Nat) :
    ∀ s : Scene, caseByCase condition (s.at' one) nodes = caseByCase condition (s.at' other) nodes := by
  induction nodes with
  | nil => exact combine_at same
  | cons node rest ih =>
    intro s
    have each := fun it => ih { s with assumed := (node, it) :: s.assumed }
    show (s.at' one).cases node (fun it =>
        caseByCase condition (Scene.at' { s with assumed := (node, it) :: s.assumed } one) rest) =
      (s.at' other).cases node (fun it =>
        caseByCase condition (Scene.at' { s with assumed := (node, it) :: s.assumed } other) rest)
    simp only [each]
    rfl

theorem eval_at {condition : Cond}
    (same : ∀ test ∈ condition.tests, ∀ s : Scene, (s.at' one).test test = (s.at' other).test test)
    (s : Scene) : (s.at' one).eval condition = (s.at' other).eval condition := by
  unfold eval
  rw [combine_at same]
  cases (s.at' other).combine condition with
  | unknown it =>
    show (match (s.at' other).namedTwice condition it.causes with
        | [] => Truth.unknown it
        | nodes => caseByCase condition (s.at' one) nodes) =
      match (s.at' other).namedTwice condition it.causes with
        | [] => Truth.unknown it
        | nodes => caseByCase condition (s.at' other) nodes
    cases (s.at' other).namedTwice condition it.causes with
    | nil => rfl
    | cons => exact caseByCase_at same _ _
  | _ => rfl

/-- Only the branches down to the first that holds make a difference, and what comes after them
only if none of them holds. -/
theorem possible_looked {branches : List Branch} {s s' : Scene} {answer answer' : Result}
    (same : ∀ condition ∈ s.looked branches, s'.eval condition = s.eval condition)
    (last : s.hasBranch branches = false → answer' = answer) :
    Wminspect.possible answer' (s'.try? branches) = Wminspect.possible answer (s.try? branches) := by
  induction branches with
  | nil => simp only [try?, List.map_nil, Wminspect.possible]; rw [last rfl]
  | cons branch rest ih =>
    simp only [looked] at same
    have first := same _ (List.mem_cons_self ..)
    simp only [try?, List.map_cons, Wminspect.possible, first]
    cases truth : s.eval branch.whenever with
    | yes => rfl
    | no =>
      rw [truth] at same
      exact ih (fun condition isIn => same _ (List.mem_cons_of_mem _ isIn)) fun none =>
        last (by simp only [hasBranch, List.any_cons, truth]; exact none)
    | unknown it =>
      rw [truth] at same
      have := ih (fun condition isIn => same _ (List.mem_cons_of_mem _ isIn)) fun none =>
        last (by simp only [hasBranch, List.any_cons, truth]; exact none)
      simp only [try?] at this
      simp only [this]

theorem mem_looked {branches : List Branch} {condition : Cond}
    (isIn : condition ∈ s.looked branches) : ∃ branch ∈ branches, branch.whenever = condition := by
  induction branches with
  | nil => exact nomatch isIn
  | cons branch rest ih =>
    simp only [looked, List.mem_cons] at isIn
    rcases isIn with rfl | isIn
    · exact ⟨branch, List.mem_cons_self .., rfl⟩
    · split at isIn
      · exact nomatch isIn
      · obtain ⟨other, among, is⟩ := ih isIn
        exact ⟨other, List.mem_cons_of_mem _ among, is⟩

end Scene

/-! ### What a decision comes to -/

/-- A question that has failed waits until it can be put again. -/
theorem Entry.state_later {spent : Bool} {entry : Option Entry} {now later : Time} (after : now ≤ later)
    (sleeps : ∀ again, (Entry.state spent now entry).2 = some again → later < again) :
    (Entry.state spent later entry).1 = (Entry.state spent now entry).1 := by
  match entry with
  | none => rfl
  | some (.asked ..) => rfl
  | some (.settled ..) => rfl
  | some (.failed _ none) => rfl
  | some (.failed _ (some again)) =>
    simp only [Entry.state] at sleeps ⊢
    by_cases past : again ≤ now
    · rw [ite_eq_left past, ite_eq_left (Nat.le_trans past after)]
    · rw [ite_eq_right past] at sleeps ⊢
      rw [ite_eq_right (Nat.not_le_of_lt (sleeps again rfl))]

theorem Scene.question_at {s : Scene} {one other : Nat → Fact} {ledger ledger' : Ledger} {id : Nat}
    {decision : Decision}
    (read : ∀ inputs, decision.question = some inputs → ∀ input ∈ inputs,
      (s.at' one).read input = (s.at' other).read input)
    (same : ∀ shown, ((s.at' other).question ledger id decision).shown = some shown →
      ledger' id shown = ledger id shown) :
    (s.at' one).question ledger' id decision = (s.at' other).question ledger id decision := by
  unfold question at same ⊢
  cases asks : decision.question with
  | none => rfl
  | some inputs =>
    rw [asks] at same
    dsimp only at same ⊢
    unfold pose at same ⊢
    rw [List.map_congr_left (read inputs asks)]
    dsimp only at same ⊢
    split
    · rfl
    · next none =>
      rw [none] at same
      dsimp only at same
      split
      · rfl
      · next some =>
        rw [ite_eq_right some] at same
        rw [same _ (by split <;> rfl)]
        rfl

namespace Lull
variable {it : Lull} {now later : Time} {program : Program}

theorem eval_later (usual : it.Usual program now) (after : now ≤ later) {condition : Cond}
    (isIn : condition ∈ program.conditions) (sleeps : ∀ wake ∈ it.wakesOf now condition, later < wake)
    (s : Scene) : (s.at' (it.fact later)).eval condition = (s.at' (it.fact now)).eval condition :=
  Scene.eval_at (fun test among => test_later usual.ordered after (usual.allows _ isIn _ among)
    (usual.began _ isIn _ among) fun wake one =>
      sleeps wake (List.mem_flatMap.2 ⟨test, among, one⟩)) s

theorem decide_later (usual : it.Usual program now) (after : now ≤ later) {decision : Decision}
    (isIn : decision ∈ program.decisions) {id : Nat} (s : Scene)
    (sleeps : ∀ wake ∈ it.decisionWakes now (s.at' (it.fact now)) decision, later < wake)
    (retry : ∀ again, it.retry now (s.at' (it.fact now)) id decision = some again → later < again) :
    (s.at' (it.fact later)).decide (it.situation later).ledger id decision =
      (s.at' (it.fact now)).decide (it.situation now).ledger id decision := by
  have meets : (s.at' (it.fact later)).meets decision.needs = (s.at' (it.fact now)).meets decision.needs := by
    rw [Bool.eq_iff_iff]
    simp only [Scene.meets, List.all_eq_true, List.any_eq_true]
    have same {facts : List Nat} (among : facts ∈ decision.needs) {number : Nat} (one : number ∈ facts) :
        (s.at' (it.fact later)).isKnown number = (s.at' (it.fact now)).isKnown number := by
      simp only [Scene.isKnown, Scene.at',
        stands_later (now := now) (usual.needs _ isIn _ among _ one) later]
    constructor
    · exact fun all facts among => (all facts among).imp fun _ ⟨one, known⟩ => ⟨one, same among one ▸ known⟩
    · exact fun all facts among => (all facts among).imp fun _ ⟨one, known⟩ => ⟨one, same among one ▸ known⟩
  cases met : (s.at' (it.fact now)).meets decision.needs with
  | false => rw [Scene.decide_unmet met, Scene.decide_unmet (meets.trans met)]
  | true =>
    simp only [decisionWakes, met, ite_true, List.flatMap_append, List.mem_append] at sleeps
    -- Everything that is looked at comes to the same.
    have looks {condition : Cond} (among : condition ∈ (s.at' (it.fact now)).looked decision.branches ∨
        condition ∈ (s.at' (it.fact now)).strictly.looked decision.branches) (s' : Scene) :
        (s'.at' (it.fact later)).eval condition = (s'.at' (it.fact now)).eval condition := by
      have part : condition ∈ program.conditions := by
        have ⟨branch, one, is⟩ := among.elim Scene.mem_looked Scene.mem_looked
        exact List.mem_append_left _ (List.mem_flatMap.2 ⟨decision, isIn, List.mem_map.2 ⟨branch, one, is⟩⟩)
      refine eval_later usual after part (fun wake one => sleeps wake ?_) s'
      exact among.imp (fun among => List.mem_flatMap.2 ⟨_, among, one⟩)
        fun among => List.mem_flatMap.2 ⟨_, among, one⟩
    -- So does the question, if it matters.
    have asks (matters : (s.at' (it.fact now)).hasBranch decision.branches = false ∨
        (s.at' (it.fact now)).strictly.hasBranch decision.branches = false) :
        (s.at' (it.fact later)).question (it.situation later).ledger id decision =
          (s.at' (it.fact now)).question (it.situation now).ledger id decision := by
      have poses : (s.at' (it.fact now)).poses decision = true := by
        simp only [Scene.poses, met, Bool.true_and]
        rcases matters with none | none <;> rw [none] <;> simp
      refine Scene.question_at (fun inputs asks input among => ?_) fun shown is => ?_
      · have stands := usual.inputs _ isIn _ (by rw [asks]; exact among)
        cases input with
        | node => rfl
        | fact number =>
          simp only [Scene.read, Scene.at', stands_later (now := now) stands later]
      · refine Entry.state_later after fun again fails => retry again ?_
        simp only [Lull.retry, poses, ite_true, is, Option.bind_some]
        exact fails
    have ordinary := Scene.possible_looked (branches := decision.branches)
      (fun condition among => looks (.inl among) s)
      (fun none => congrArg Posed.answer (asks (.inl none)))
    have strict := Scene.possible_looked (branches := decision.branches)
      (fun condition among => looks (.inr among) s.strictly)
      (fun none => congrArg Posed.strictAnswer (asks (.inr none)))
    unfold Scene.decide
    rw [meets, met, ite_eq_left rfl, ite_eq_left rfl]
    dsimp only
    rw [ordinary, show (s.at' (it.fact later)).strictly = s.strictly.at' (it.fact later) from rfl, strict]

/-- Every decision stays as it is. -/
theorem nodes_later (usual : it.Usual program now) (after : now ≤ later) {listed : Bool}
    (sleeps : ∀ wake ∈ it.alarms program listed now, later < wake) :
    (it.situation later).after program = ((it.situation now).after program).at' (it.fact later) := by
  have same := (it.situation later).both_nodes (it.situation now) program (holds := fun _ a b => a = b)
    (fun _ => rfl) fun node decision known before => by
      have scene : (it.situation later).before program node =
          ((it.situation now).before program node).at' (it.fact later) := by
        unfold Situation.before Situation.scene Scene.at'
        simp only [Scene.mk.injEq, and_true]
        exact ⟨rfl, funext before, rfl⟩
      rw [scene]
      have among : ∀ wake ∈ it.decisionWakes now ((it.situation now).before program node) decision ++
          (it.retry now ((it.situation now).before program node) node decision).toList, later < wake :=
        fun wake one => sleeps wake (List.mem_append_left _ (List.mem_flatMap.2
          ⟨(decision, node), List.mem_zipIdx_iff_getElem?.2 known, one⟩))
      exact decide_later usual after (List.mem_of_getElem? known) ((it.situation now).before program node)
        (fun wake one => among wake (List.mem_append_left _ one))
        fun again is => among again (List.mem_append_right _ (by rw [Option.mem_toList]; exact is))
  unfold Situation.after Situation.scene Scene.at'
  simp only [Scene.mk.injEq, and_true]
  exact ⟨rfl, funext same, rfl⟩

theorem weigh_later (usual : it.Usual program now) (after : now ≤ later) {listed : Bool}
    (sleeps : ∀ wake ∈ it.alarms program listed now, later < wake) {rule : Rule}
    (isIn : rule ∈ program.rules) (matters : listed = true ∨ rule.action.isGather = true) :
    ((it.situation later).after program).weigh rule = ((it.situation now).after program).weigh rule := by
  have eval := eval_later usual after (List.mem_append_right _ (List.mem_map.2 ⟨rule, isIn, rfl⟩))
    fun wake one => sleeps wake (List.mem_append_right _ (List.mem_flatMap.2
      ⟨rule, List.mem_filter.2 ⟨isIn, by simpa using matters⟩, one⟩))
  have same : ((it.situation now).after program).at' (it.fact now) = (it.situation now).after program := rfl
  rw [nodes_later usual after sleeps]
  generalize (it.situation now).after program = s at same ⊢
  rw [← same]
  unfold Scene.weigh
  have strict (facts : Nat → Fact) : (s.at' facts).strictly = s.strictly.at' facts := rfl
  have twice (facts facts' : Nat → Fact) : (s.at' facts).at' facts' = s.at' facts' := rfl
  rw [twice, strict, strict, eval s, eval s.strictly]

/-! ### The noted times are still to come -/

theorem expires_ahead (ordered : Ordered it.events) {what : Ref} {wake : Time}
    (isIn : wake ∈ it.expires now what) : now < wake := by
  unfold expires at isIn
  split at isIn
  · split at isIn
    · next query _ =>
      obtain ⟨first, one, rfl⟩ := List.mem_map.1 isIn
      have : first ∈ select it.events query now it.upto :=
        List.mem_of_mem_head? (by simpa using one)
      rw [select_filter ordered, List.mem_filter] at this
      simp only [Bool.and_eq_true, Bool.not_eq_true', decide_eq_false_iff_not, Nat.not_le] at this
      exact this.2.2
    · exact nomatch isIn
  · exact nomatch isIn

theorem watch_ahead {start limit wake : Time} (isIn : wake ∈ watch now start limit) : now < wake := by
  simpa using (List.mem_filter.1 isIn).2

theorem wakes_ahead (ordered : Ordered it.events) {test : Test} {wake : Time}
    (isIn : wake ∈ it.wakes now test) : now < wake := by
  unfold wakes at isIn
  split at isIn
  · rcases List.mem_append.1 isIn with isIn | isIn
    · exact expires_ahead ordered isIn
    · split at isIn
      · exact watch_ahead isIn
      · exact nomatch isIn
  · exact nomatch isIn
  · rcases List.mem_append.1 isIn with isIn | isIn
    · exact expires_ahead ordered isIn
    · split at isIn
      · rcases List.mem_append.1 isIn with isIn | isIn
        · exact expires_ahead ordered isIn
        · repeat' split at isIn
          all_goals first | exact watch_ahead isIn | exact nomatch isIn
      · exact nomatch isIn

theorem alarms_ahead (ordered : Ordered it.events) {listed : Bool} {wake : Time}
    (isIn : wake ∈ it.alarms program listed now) : now < wake := by
  have wakesOf {condition : Cond} (isIn : wake ∈ it.wakesOf now condition) : now < wake := by
    have ⟨_, _, one⟩ := List.mem_flatMap.1 isIn
    exact wakes_ahead ordered one
  rcases List.mem_append.1 isIn with isIn | isIn
  · obtain ⟨⟨decision, id⟩, _, isIn⟩ := List.mem_flatMap.1 isIn
    rcases List.mem_append.1 isIn with isIn | isIn
    · unfold decisionWakes at isIn
      split at isIn
      · have ⟨_, _, one⟩ := List.mem_flatMap.1 isIn
        exact wakesOf one
      · exact nomatch isIn
    · have isIn := Option.mem_toList.1 isIn
      unfold retry at isIn
      split at isIn
      · obtain ⟨shown, _, again⟩ := Option.bind_eq_some_iff.1 isIn
        unfold Entry.state at again
        repeat' split at again
        all_goals cases again
        next far => omega
      · exact nomatch isIn
  · have ⟨_, _, one⟩ := List.mem_flatMap.1 isIn
    exact wakesOf one

end Lull

theorem filterMap_congr {α β : Type} {f g : α → Option β} {items : List α}
    (same : ∀ it ∈ items, f it = g it) : items.filterMap f = items.filterMap g := by
  induction items with
  | nil => rfl
  | cons one rest ih =>
    simp only [List.filterMap_cons, same one (List.mem_cons_self ..),
      ih fun it isIn => same it (List.mem_cons_of_mem _ isIn)]

/-- Only rules with this action matter. -/
theorem chosen_congr {kind : Action → Bool} {rules : List Rule} {f g : Rule → Truth}
    (same : ∀ rule ∈ rules, kind rule.action = true → f rule = g rule) :
    chosen kind (rules.map fun rule => (rule.action, f rule)) =
      chosen kind (rules.map fun rule => (rule.action, g rule)) := by
  unfold chosen
  rw [List.zipIdx_map, List.zipIdx_map, List.filterMap_map, List.filterMap_map]
  refine filterMap_congr fun ⟨rule, number⟩ isIn => ?_
  have := same rule (List.mem_of_getElem? (List.mem_zipIdx_iff_getElem?.1 isIn))
  simp only [Function.comp, Prod.map]
  split
  · next is => rw [this is]
  · rfl

/-- Evidence is all there is to say about a window that is not listed. -/
theorem judge_unlisted (rules : List (Action × Truth)) :
    judge rules false = {
      evidence := (chosen Action.isGather rules).map fun (number, truth) => (number, truth.known?)
      wants := (chosen Action.isGather rules).flatMap fun (_, truth) => truth.wantsToHold } := rfl

end Wminspect
