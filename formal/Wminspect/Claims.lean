import Wminspect.Repeats

/-!
# What is claimed

What the rules do with a window is right in every world that agrees with what the engine knows:
with the facts it has seen, and with the answers it has got. Hiding a window asks for more: only
answers count that a record backs. And once there is nothing left to ask and nothing to wait for,
what becomes of the window stays as it is, whatever is answered later.

Time alone changes something, too: clocks go on, and events do not count any more. The engine has
noted when, so nothing changes while it sleeps. Of a burst of events, one acts, and a question is
only put so many times.
-/

namespace Wminspect

/-- What the rules of a program say about a window. -/
def Situation.ruling (it : Situation) (program : Program) (listed : Bool) : Ruling :=
  (it.after program).judge program.rules listed

variable {it : Situation} {program : Program} {world : World}

/-! ### It is right -/

/-- **A window that a filter hides does not meet it**, whatever is true of what the engine does not
know, and whatever the answers should have been that nothing backs. A filter that hides what is
unknown, too, is another matter, since it is told to. -/
theorem hidden_right (fits : world.Fits it program (·.backed)) {number : Nat}
    (hidden : (it.ruling program true).hiddenBy = some number) :
    ∃ rule hide, program.rules[number]? = some rule ∧ rule.action = .filter hide ∧
      (hide = false → world.meets program rule.condition = some false) := by
  obtain ⟨⟨number, hide, truth⟩, found, rfl⟩ := Option.map_eq_some_iff.1
    (show ((filters ((it.after program).weighed program.rules)).find? _).map (·.1) = _ from hidden)
  have out := List.find?_some found
  obtain ⟨rule, there, is, rfl⟩ := weighed_iff.1 (mem_filters.1 (List.mem_of_find?_eq_some found))
  refine ⟨rule, hide, there, is, fun plain => ?_⟩
  subst plain
  refine World.certain_strictly fits (known := false) (weigh_no is ?_)
  revert out
  cases (it.after program).weigh rule with
  | no => exact fun _ => rfl
  | _ => exact fun out => nomatch out

/-- **A window that is shown without a mark meets every filter.** -/
theorem shown_right (fits : world.Fits it program fun _ => true)
    (shown : (it.ruling program true).hiddenBy = none) (sure : (it.ruling program true).undecided = []) :
    ∀ rule ∈ program.rules, ∀ hide, rule.action = .filter hide →
      world.meets program rule.condition = some true := by
  intro rule isIn hide is
  refine World.certain fits (known := true) (weigh_yes ?_)
  have known := undecided_iff.1 sure rule isIn hide is
  cases weighed : (it.after program).weigh rule with
  | yes => rfl
  | no =>
    have := hidden_iff.2 ⟨rule, isIn, hide, is, by rw [weighed]; rfl⟩
    rw [show ((it.after program).judge program.rules true).hiddenBy = none from shown] at this
    exact nomatch this
  | unknown _ => rw [weighed] at known; exact nomatch known

theorem holds_right (fits : world.Fits it program fun _ => true) {kind : Action → Bool} {number : Nat}
    (is : holding (chosen kind ((it.after program).weighed program.rules)) = some number) :
    ∃ rule, program.rules[number]? = some rule ∧ kind rule.action = true ∧
      world.meets program rule.condition = some true := by
  obtain ⟨action, chosen, among⟩ := mem_chosen.1 (holding_some is)
  obtain ⟨rule, there, rfl, yes⟩ := weighed_iff.1 among
  exact ⟨rule, there, chosen, World.certain fits (known := true) (weigh_yes yes)⟩

/-- **A window is only pinned if the condition for that holds.** -/
theorem pinned_right (fits : world.Fits it program fun _ => true) {number : Nat}
    (pinned : (it.ruling program true).pinnedBy = some number) :
    ∃ rule, program.rules[number]? = some rule ∧ rule.action.isPin = true ∧
      world.meets program rule.condition = some true := holds_right fits pinned

/-- **It is only highlighted if the condition for that holds.** -/
theorem highlighted_right (fits : world.Fits it program fun _ => true) {number : Nat}
    (highlighted : (it.ruling program true).highlightedBy = some number) :
    ∃ rule, program.rules[number]? = some rule ∧ rule.action.isHighlight = true ∧
      world.meets program rule.condition = some true := holds_right fits highlighted

/-- **Evidence is what it is said to be.** -/
theorem evidence_right (fits : world.Fits it program fun _ => true) {listed : Bool} {number : Nat}
    {known : Bool} (among : (number, some known) ∈ (it.ruling program listed).evidence) :
    ∃ rule, program.rules[number]? = some rule ∧ rule.action.isGather = true ∧
      world.meets program rule.condition = some known := by
  have among : (number, some known) ∈ (chosen Action.isGather ((it.after program).weighed program.rules)).map
      fun (number, truth) => (number, truth.known?) := by cases listed <;> exact among
  obtain ⟨⟨number', truth⟩, isIn, is⟩ := List.mem_map.1 among
  simp only [Prod.mk.injEq] at is
  obtain ⟨rfl, is⟩ := is
  obtain ⟨action, chosen, among⟩ := mem_chosen.1 isIn
  obtain ⟨rule, there, rfl, weighed⟩ := weighed_iff.1 among
  refine ⟨rule, there, chosen, World.certain fits ?_⟩
  rw [← weigh_other fun hide is => by rw [is] at chosen; exact nomatch chosen]
  cases truth <;> cases known <;> first | exact weighed | exact nomatch is

/-- There always is such a world, so none of this is said about nothing. -/
theorem world_exists (it : Situation) (program : Program) :
    ∃ world : World, world.Fits it program fun _ => true := World.exists_fits it program

/-! ### It stays like that -/

/-- What can still become of a level, as far as it matters for a ruling. -/
def Change.settled : Change where
  may
    | .done, b => b == .done
    | .maybe, _ => true
    | _, b => b != .done && b != .maybe
  same := by decide
  done := by decide
  any := by decide
  and := by decide +kernel
  or := by decide +kernel

theorem Change.settled_later {a b : Level} (it : Change.later.may a b = true) :
    Change.settled.may a b = true := by
  revert a b; decide

theorem Change.settled_idle {a b : Level} (it : Change.settled.may a b = true) (idle : a.idle) :
    b.idle := by
  revert a b; decide

variable {a b : Situation}

theorem hold_failingOnlyIf (it strict : Truth) : (it.failingOnlyIf strict).prof.hold = it.prof.hold := by
  cases strict <;> cases it <;> rfl

theorem fail_failingOnlyIf {it strict : Truth} (honest : it.Honest)
    (own : ∀ known, strict = .known known → it = .known known) :
    (it.failingOnlyIf strict).prof.fail = if it.prof.hold = .done then .never else strict.prof.fail := by
  cases strict with
  | yes => rw [own true rfl]; rfl
  | no => rw [own false rfl]; rfl
  | unknown strict =>
    cases it with
    | yes => rfl
    | no => rfl
    | unknown it => rw [ite_eq_right fun known => nomatch honest.1 known]; rfl

/-- What later answers make of a rule. -/
theorem weigh_later (same : a.Same b program) (agree : a.ledger.Later b.ledger) {rule : Rule}
    (isIn : rule ∈ program.rules) :
    Change.settled.may ((a.after program).weigh rule).prof.hold ((b.after program).weigh rule).prof.hold =
        true ∧
      Change.settled.may ((a.after program).weigh rule).prof.fail
        ((b.after program).weigh rule).prof.fail = true := by
  have among : rule.condition ∈ program.conditions :=
    List.mem_append_right _ (List.mem_map.2 ⟨rule, isIn, rfl⟩)
  have ⟨ordinary, strict⟩ := Later.eval same agree among
  have good := (Scene.good_eval (a.sound_nodes program).2.fine rule.condition).honest
  have good' := (Scene.good_eval (b.sound_nodes program).2.fine rule.condition).honest
  have strictGood := (Scene.good_eval (a.sound_nodes program).2.fine.strictly rule.condition).honest
  have strictGood' := (Scene.good_eval (b.sound_nodes program).2.fine.strictly rule.condition).honest
  by_cases filter : ∃ hide, rule.action = .filter hide
  · obtain ⟨hide, is⟩ := filter
    -- What is known without the answers that nothing backs is known with them.
    have own {it : Situation} (small : program.Small it.limit) (known : Bool)
        (is : (it.after program).strictly.eval rule.condition = .known known) :
        (it.after program).eval rule.condition = .known known :=
      Backed.certain ⟨rfl, small, small⟩ it.ledger.backed_same among is
    have keeps : ∀ a b : Level, Change.later.may a b = true → a = .done → b = .done := by decide
    have open' : ∀ a : Level, a ≠ .done → Change.settled.may a .never = true := by decide
    rw [weigh_filter is, weigh_filter is, hold_failingOnlyIf, hold_failingOnlyIf,
      fail_failingOnlyIf good (own same.small), fail_failingOnlyIf good' (own (it := b) same.small')]
    refine ⟨Change.settled_later ordinary.1, ?_⟩
    split
    · next holds => rw [ite_eq_left (keeps _ _ ordinary.1 holds)]; rfl
    · next not =>
      split
      · next holds =>
        refine open' _ fun fails => ?_
        have no := own same.small false (strictGood.2 fails)
        have fails := keeps _ _ ordinary.2.1 (by rw [no]; rfl)
        rw [good'.2 fails] at holds
        exact nomatch holds
      · exact Change.settled_later strict.2.1
  · have other : ∀ hide, rule.action ≠ .filter hide := fun hide is => filter ⟨hide, is⟩
    rw [weigh_other other, weigh_other other]
    exact ⟨Change.settled_later ordinary.1, Change.settled_later ordinary.2.1⟩

theorem Next.isOpen_iff {it : Next} : it.isOpen = true ↔ it.level = .maybe := by
  cases it with
  | doubt step => cases step <;> simp [Next.isOpen, Next.level]
  | _ => simp [Next.isOpen, Next.level]

/-- What a filter counts for: where it hides what is unknown, that counts as failing. -/
def counted (hide : Bool) (truth : Truth) : Truth := if hide then truth.orFalse else truth

/-- When it holds, when it certainly fails, and when it can be told that it does not fail. -/
theorem counted_levels {truth : Truth} (honest : truth.Honest) (hide : Bool) :
    ((counted hide truth).prof.hold = .done → truth = .yes) ∧
    ((counted hide truth).prof.fail = .done →
      if hide then truth.prof.hold.idle else truth.prof.fail = .done) ∧
    ((counted hide truth).prof.fail.idle → if hide then truth = .yes else truth.prof.fail.idle) := by
  cases hide with
  | false => exact ⟨honest.1, id, id⟩
  | true =>
    cases truth with
    | yes => exact ⟨fun _ => rfl, fun is => (nomatch is), fun _ => rfl⟩
    | no => exact ⟨fun is => (nomatch is), fun _ => by decide, fun idle => (idle.1 rfl).elim⟩
    | unknown it =>
      have hold : it.toHold.level ≠ .done := fun is => nomatch honest.1 is
      by_cases step : it.toHold.isOpen = true
      · have level := Next.isOpen_iff.1 step
        have is : (counted true (.unknown it)).prof.hold = .maybe ∧
            (counted true (.unknown it)).prof.fail = .maybe := by
          simp [counted, Truth.orFalse, step, Unknown.prof, level]
        rw [is.1, is.2]
        exact ⟨fun is => (nomatch is), fun is => (nomatch is), fun idle => (idle.2 rfl).elim⟩
      · have is : counted true (.unknown it) = .no := by simp [counted, Truth.orFalse, step]
        rw [is]
        exact ⟨fun is => (nomatch is), fun _ => ⟨hold, fun is => step (Next.isOpen_iff.2 is)⟩,
          fun idle => (idle.1 rfl).elim⟩

/-- What the filters of a program come to together. -/
theorem mem_together {s : Scene} {rules : List Rule} {truth : Truth} :
    truth ∈ (filters (s.weighed rules)).map (fun (_, hide, truth) => if hide then truth.orFalse else truth) ↔
      ∃ rule ∈ rules, ∃ hide, rule.action = .filter hide ∧ counted hide (s.weigh rule) = truth := by
  constructor
  · intro isIn
    obtain ⟨⟨number, hide, truth⟩, filter, rfl⟩ := List.mem_map.1 isIn
    obtain ⟨rule, there, is, rfl⟩ := weighed_iff.1 (mem_filters.1 filter)
    exact ⟨rule, List.mem_of_getElem? there, hide, is, rfl⟩
  · rintro ⟨rule, isIn, hide, is, rfl⟩
    obtain ⟨number, there⟩ := List.mem_iff_getElem?.1 isIn
    exact List.mem_map.2 ⟨(number, hide, s.weigh rule),
      mem_filters.2 (weighed_iff.2 ⟨rule, there, is, rfl⟩), rfl⟩

/-- **What a rule comes to for certain is never taken back**, whatever is still open. -/
theorem certain_stays (same : a.Same b program) (agree : a.ledger.Later b.ledger) {rule : Rule}
    (isIn : rule ∈ program.rules) {known : Bool}
    (is : (a.after program).weigh rule = .known known) : (b.after program).weigh rule = .known known := by
  have honest := honest_weigh (b.sound_nodes program).2.fine rule
  have later := weigh_later same agree isIn
  rw [is] at later
  cases known with
  | true => exact honest.1 (Change.settled.done _ later.1)
  | false => exact honest.2 (Change.settled.done _ later.2)

/-- If nothing is asked for them, whether one of these rules holds is settled. -/
theorem holding_stays (same : a.Same b program) (agree : a.ledger.Later b.ledger)
    (real : (a.after program).Real False) {kind : Action → Bool}
    (none : wantsOne (chosen kind ((a.after program).weighed program.rules)) = []) :
    (holding (chosen kind ((b.after program).weighed program.rules))).isSome =
      (holding (chosen kind ((a.after program).weighed program.rules))).isSome := by
  have ⟨_, sound⟩ := a.sound_nodes program
  have ⟨_, sound'⟩ := b.sound_nodes program
  have mem {truth : Truth} : truth ∈ (chosen kind ((a.after program).weighed program.rules)).map (·.2) ↔
      ∃ rule ∈ program.rules, kind rule.action = true ∧ (a.after program).weigh rule = truth := by
    constructor
    · intro isIn
      obtain ⟨⟨number, truth⟩, one, rfl⟩ := List.mem_map.1 isIn
      obtain ⟨action, is, among⟩ := mem_chosen.1 one
      obtain ⟨rule, there, rfl, weighed⟩ := weighed_iff.1 among
      exact ⟨rule, List.mem_of_getElem? there, is, weighed⟩
    · rintro ⟨rule, isIn, is, rfl⟩
      obtain ⟨number, there⟩ := List.mem_iff_getElem?.1 isIn
      exact List.mem_map.2 ⟨(number, _), mem_chosen.2 ⟨_, is, weighed_iff.2 ⟨rule, there, rfl, rfl⟩⟩, rfl⟩
  have quiet : (Truth.any ((chosen kind ((a.after program).weighed program.rules)).map (·.2))).prof.hold ≠
      .maybe := by
    have real : (Truth.any ((chosen kind ((a.after program).weighed program.rules)).map (·.2))).Real
        False := .any fun truth isIn => by
      obtain ⟨rule, _, _, rfl⟩ := mem.1 isIn
      exact real_weigh real rule
    unfold wantsOne at none
    revert none real
    cases Truth.any ((chosen kind ((a.after program).weighed program.rules)).map (·.2)) with
    | yes => exact fun _ _ => by decide
    | no => exact fun _ _ => by decide
    | unknown it => exact fun none real => Wminspect.quiet real.1 none
  have ⟨done, idle⟩ := any_levels ((chosen kind ((a.after program).weighed program.rules)).map (·.2))
  rw [Bool.eq_iff_iff, holding_iff, holding_iff]
  constructor
  · rintro ⟨rule, isIn, is, yes⟩
    refine Classical.byContradiction fun not => ?_
    have all : ∀ rule ∈ program.rules, kind rule.action = true → ((a.after program).weigh rule).prof.hold ≠
        .done := fun rule isIn is known =>
      not ⟨rule, isIn, is, (honest_weigh sound.fine rule).1 known⟩
    have := idle.1 ⟨fun known => by
      obtain ⟨truth, one, known⟩ := done.1 known
      obtain ⟨rule, there, is, rfl⟩ := mem.1 one
      exact all rule there is known, quiet⟩ _ (mem.2 ⟨rule, isIn, is, rfl⟩)
    have := Change.settled_idle (weigh_later same agree isIn).1 this
    rw [yes] at this
    exact this.1 rfl
  · rintro ⟨rule, isIn, is, yes⟩
    refine ⟨rule, isIn, is, (honest_weigh sound'.fine rule).1 ?_⟩
    have := (weigh_later same agree isIn).1
    rw [yes] at this
    exact Change.settled.done _ this

/-- **Once there is nothing left to ask, and nothing to wait for, later answers change nothing**:
whether the window is hidden, whether it is marked as undecided, pinned and highlighted. (It may
turn out that another rule would do the same.) -/
theorem settled_stays (same : a.Same b program) (agree : a.ledger.Later b.ledger)
    (asked : (a.ruling program true).wants = [])
    (waits : ∀ id shown request, a.ledger id shown ≠ .waiting request) :
    (b.ruling program true).hiddenBy.isSome = (a.ruling program true).hiddenBy.isSome ∧
      ((a.ruling program true).hiddenBy = none →
        ((b.ruling program true).undecided = [] ↔ (a.ruling program true).undecided = []) ∧
        (b.ruling program true).pinnedBy.isSome = (a.ruling program true).pinnedBy.isSome ∧
        (b.ruling program true).highlightedBy.isSome = (a.ruling program true).highlightedBy.isSome) := by
  have ⟨_, sound⟩ := a.sound_nodes program
  have ⟨_, sound'⟩ := b.sound_nodes program
  have real : (a.after program).Real False :=
    ⟨(a.real_nodes program fun id shown request is => (waits id shown request is).elim).2,
      fun _ isIn => nomatch isIn⟩
  have honest := honest_weigh sound.fine
  have honest' := honest_weigh sound'.fine
  have later (rule : Rule) (isIn : rule ∈ program.rules) := weigh_later same agree isIn
  -- What is asked, apart from evidence.
  obtain ⟨_, asked⟩ := List.append_eq_nil_iff.1 asked
  have asked : (match together (filters ((a.after program).weighed program.rules)) with
    | .no => []
    | .yes => wantsOne (chosen Action.isPin ((a.after program).weighed program.rules)) ++
        wantsOne (chosen Action.isHighlight ((a.after program).weighed program.rules))
    | .unknown it => if it.canChange then it.toTell.wants else
        wantsOne (chosen Action.isPin ((a.after program).weighed program.rules)) ++
          wantsOne (chosen Action.isHighlight ((a.after program).weighed program.rules))) = [] := asked
  have levels := all_levels ((filters ((a.after program).weighed program.rules)).map
    fun (_, hide, truth) => if hide then truth.orFalse else truth)
  have whole : (together (filters ((a.after program).weighed program.rules))).Honest := .all fun truth isIn => by
    obtain ⟨rule, _, hide, _, rfl⟩ := mem_together.1 isIn
    cases hide with
    | true => exact (honest rule).orFalse
    | false => exact honest rule
  have steps : (together (filters ((a.after program).weighed program.rules))).Real False :=
    .all fun truth isIn => by
      obtain ⟨rule, _, hide, _, rfl⟩ := mem_together.1 isIn
      cases hide with
      | true => exact (real_weigh real rule).orFalse
      | false => exact real_weigh real rule
  have hiddenA := hidden_iff (s := a.after program) (rules := program.rules)
  have hiddenB := hidden_iff (s := b.after program) (rules := program.rules)
  have decidedA := undecided_iff (s := a.after program) (rules := program.rules)
  have decidedB := undecided_iff (s := b.after program) (rules := program.rules)
  -- If the filters are settled, what remains are pins and highlights.
  have marks (none : wantsOne (chosen Action.isPin ((a.after program).weighed program.rules)) ++
      wantsOne (chosen Action.isHighlight ((a.after program).weighed program.rules)) = []) :
      (b.ruling program true).pinnedBy.isSome = (a.ruling program true).pinnedBy.isSome ∧
        (b.ruling program true).highlightedBy.isSome = (a.ruling program true).highlightedBy.isSome := by
    have ⟨pins, highlights⟩ := List.append_eq_nil_iff.1 none
    exact ⟨holding_stays same agree real pins, holding_stays same agree real highlights⟩
  -- Neither hidden before nor afterwards.
  have shown (all : ∀ rule ∈ program.rules, ∀ hide, rule.action = .filter hide →
      ((a.after program).weigh rule).isOut hide = false ∧ ((b.after program).weigh rule).isOut hide = false) :
      (a.ruling program true).hiddenBy.isSome = false ∧ (b.ruling program true).hiddenBy.isSome = false := by
    constructor
    · refine Bool.eq_false_iff.2 fun hidden => ?_
      obtain ⟨rule, isIn, hide, is, out⟩ := hiddenA.1 hidden
      rw [(all rule isIn hide is).1] at out
      exact nomatch out
    · refine Bool.eq_false_iff.2 fun hidden => ?_
      obtain ⟨rule, isIn, hide, is, out⟩ := hiddenB.1 hidden
      rw [(all rule isIn hide is).2] at out
      exact nomatch out
  cases all : together (filters ((a.after program).weighed program.rules)) with
  | no =>
    -- Some filter leaves it out, and goes on to do so.
    obtain ⟨truth, isIn, fails⟩ := levels.2.2.1.1 (by
      rw [show Truth.all _ = together (filters ((a.after program).weighed program.rules)) from rfl, all]
      rfl)
    obtain ⟨rule, there, hide, is, rfl⟩ := mem_together.1 isIn
    have out : ((a.after program).weigh rule).isOut hide = true ∧
        ((b.after program).weigh rule).isOut hide = true := by
      have how := (counted_levels (honest rule) hide).2.1 fails
      have later := later rule there
      cases hide with
      | false =>
        rw [(honest rule).2 how, (honest' rule).2 (Change.settled.done _ (how ▸ later.2))]
        exact ⟨rfl, rfl⟩
      | true =>
        have out {truth : Truth} (idle : truth.prof.hold.idle) : truth.isOut true = true := by
          cases truth with
          | yes => exact (idle.1 rfl).elim
          | _ => rfl
        exact ⟨out how, out (Change.settled_idle later.1 how)⟩
    have before : (a.ruling program true).hiddenBy.isSome = true := hiddenA.2 ⟨rule, there, hide, is, out.1⟩
    have after : (b.ruling program true).hiddenBy.isSome = true := hiddenB.2 ⟨rule, there, hide, is, out.2⟩
    refine ⟨after.trans before.symm, fun none => ?_⟩
    rw [none] at before
    exact nomatch before
  | yes =>
    -- It meets all filters, and goes on to do so.
    have holds := levels.1.1 (by
      rw [show Truth.all _ = together (filters ((a.after program).weighed program.rules)) from rfl, all]
      rfl)
    have each : ∀ rule ∈ program.rules, ∀ hide, rule.action = .filter hide →
        (a.after program).weigh rule = .yes ∧ (b.after program).weigh rule = .yes := by
      intro rule isIn hide is
      have yes := (counted_levels (honest rule) hide).1 (holds _ (mem_together.2 ⟨rule, isIn, hide, is, rfl⟩))
      have later := (later rule isIn).1
      rw [yes] at later
      exact ⟨yes, (honest' rule).1 (Change.settled.done _ later)⟩
    have shown := shown fun rule isIn hide is => by
      have ⟨one, other⟩ := each rule isIn hide is
      rw [one, other]; exact ⟨rfl, rfl⟩
    refine ⟨shown.2.trans shown.1.symm, fun _ => ⟨?_, marks (by rw [all] at asked; exact asked)⟩⟩
    refine ⟨fun _ => decidedA.2 fun rule isIn hide is => ?_, fun _ => decidedB.2 fun rule isIn hide is => ?_⟩
    · rw [(each rule isIn hide is).1]; rfl
    · rw [(each rule isIn hide is).2]; rfl
  | unknown it =>
    rw [all] at asked whole steps
    -- Nothing can be done to tell more.
    have quiet : it.toTell.level ≠ .maybe := by
      dsimp only at asked
      split at asked
      · exact Wminspect.quiet (steps.1.or steps.2.1) asked
      · next closed => exact fun is => closed (Next.isOpen_iff.2 is)
    have asked : wantsOne (chosen Action.isPin ((a.after program).weighed program.rules)) ++
        wantsOne (chosen Action.isHighlight ((a.after program).weighed program.rules)) = [] := by
      dsimp only at asked
      split at asked
      · next step => exact absurd (Next.isOpen_iff.1 step) quiet
      · exact asked
    have both : ∀ a b : Level, a.or b ≠ .maybe → a ≠ .done → b ≠ .done → a.idle ∧ b.idle := by decide
    have ⟨hold, fail⟩ := both it.toHold.level it.toFail.level
      (by rw [← Next.level_or]; exact quiet)
      (fun is => nomatch whole.1 is) (fun is => nomatch whole.2 is)
    have fails := levels.2.2.2.1 (by
      rw [show Truth.all _ = together (filters ((a.after program).weighed program.rules)) from rfl, all]
      exact fail)
    obtain ⟨truth, isIn, left⟩ := levels.2.1.1 (by
      rw [show Truth.all _ = together (filters ((a.after program).weighed program.rules)) from rfl, all]
      exact hold)
    -- Each filter that hides what is unknown is met, and no other one is known to fail.
    have each (rule : Rule) (isIn : rule ∈ program.rules) (hide : Bool) (is : rule.action = .filter hide) :=
      (counted_levels (honest rule) hide).2.2 (fails _ (mem_together.2 ⟨rule, isIn, hide, is, rfl⟩))
    have stays {rule : Rule} (isIn : rule ∈ program.rules)
        (yes : (a.after program).weigh rule = .yes) : (b.after program).weigh rule = .yes := by
      have later := (later rule isIn).1
      rw [yes] at later
      exact (honest' rule).1 (Change.settled.done _ later)
    have shown := shown fun rule isIn hide is => by
      have each := each rule isIn hide is
      cases hide with
      | true => rw [stays isIn each, show (a.after program).weigh rule = .yes from each]; exact ⟨rfl, rfl⟩
      | false =>
        have not {truth : Truth} (idle : truth.prof.fail.idle) : truth.isOut false = false := by
          cases truth with
          | no => exact (idle.1 rfl).elim
          | _ => rfl
        exact ⟨not each, not (Change.settled_idle (later rule isIn).2 each)⟩
    refine ⟨shown.2.trans shown.1.symm, fun _ => ⟨?_, marks asked⟩⟩
    -- One of them is unknown, and stays so.
    obtain ⟨rule, there, hide, is, rfl⟩ := mem_together.1 isIn
    have how := each rule there hide is
    cases hide with
    | true =>
      rw [show (a.after program).weigh rule = .yes from how] at left
      exact (left.1 rfl).elim
    | false =>
      have open' {truth : Truth} (hold : truth.prof.hold.idle) (fail : truth.prof.fail.idle) :
          truth.open? ≠ none := by
        cases truth with
        | yes => exact (hold.1 rfl).elim
        | no => exact (fail.1 rfl).elim
        | unknown it => exact fun none => nomatch none
      have later := later rule there
      refine ⟨fun none => ?_, fun none => ?_⟩
      · exact (open' (Change.settled_idle later.1 left) (Change.settled_idle later.2 how)
          (decidedB.1 none rule there false is)).elim
      · exact (open' left how (decidedA.1 none rule there false is)).elim

/-! ### Nor does it change by itself -/

/-- **Nothing changes while the engine sleeps.** Times go by, and events do not count any more, but
as long as nothing happens and none of the times has come that the engine has noted, the rules say
the same about a window. -/
theorem asleep {lull : Lull} {now later : Nat} (usual : lull.Usual program now) (after : now ≤ later)
    {listed : Bool} (sleeps : ∀ wake ∈ lull.alarms program listed now, later < wake) :
    (lull.situation later).ruling program listed = (lull.situation now).ruling program listed := by
  have weigh {rule : Rule} := Lull.weigh_later usual after sleeps (rule := rule)
  show judge (((lull.situation later).after program).weighed program.rules) listed =
    judge (((lull.situation now).after program).weighed program.rules) listed
  unfold Scene.weighed
  cases listed with
  | true => rw [List.map_congr_left fun rule isIn => congrArg (rule.action, ·) (weigh isIn (.inl rfl))]
  | false =>
    rw [judge_unlisted, judge_unlisted, chosen_congr fun rule isIn is => weigh isIn (.inr is)]

/-- **These times are still to come**, so there is nothing to look at again for now. -/
theorem ahead {lull : Lull} {now : Nat} (ordered : Ordered lull.events) {listed : Bool} :
    ∀ wake ∈ lull.alarms program listed now, now < wake := fun _ => Lull.alarms_ahead ordered

/-- **What has been forgotten is not missed**: events and times that are so far back that nothing
which is still to be judged looks at them. -/
theorem forgotten {keep now : Nat} {events : List Event} (ordered : Ordered events) (query : EventQuery)
    (upto : Nat) (held : List Nat) (far : keep + query.last ≤ now) :
    select (events.dropWhile (·.time < keep)) query now upto = select events query now upto ∧
      isFirst query.last (held.filter (keep ≤ ·)) now = isFirst query.last held now :=
  ⟨select_forget ordered far, isFirst_forget far⟩

/-! ### It is not repeated -/

/-- **A rule about recent events never acts twice in a burst.** `times` are those at which its
condition holds, in the order in which that is found out. -/
theorem burst_once (last : Nat) (times : List Nat) :
    (acting last [] times).Pairwise fun a b => last ≤ apart a b := acting_apart

/-- **It acts for every burst**: from each of these times one gets to one that acts, in steps of
less than `last`. -/
theorem burst_acts (last : Nat) (times : List Nat) :
    ∀ time ∈ times, ∃ first ∈ acting last [] times, Linked last times time first := by
  simpa using acting_linked (last := last) (held := []) (times := times) (acted := [])
    fun _ isIn => nomatch isIn

/-- **A question that somebody goes on to want is put four times at most**, however it fails, and
never again once there is an answer. -/
theorem put_four_times {turns : List (Nat × Turn)} (wanted : ∀ turn ∈ turns, turn.2.isWanted = true) :
    puts none turns ≤ 4 := puts_most wanted rfl

/-! ### Nothing is left out

The proofs rest on the usual axioms alone. A step that is skipped would show up here. -/

/-- info: 'Wminspect.hidden_right' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms hidden_right

/-- info: 'Wminspect.shown_right' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms shown_right

/-- info: 'Wminspect.pinned_right' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms pinned_right

/-- info: 'Wminspect.highlighted_right' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms highlighted_right

/-- info: 'Wminspect.evidence_right' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms evidence_right

/-- info: 'Wminspect.world_exists' depends on axioms: [propext, Classical.choice] -/
#guard_msgs in #print axioms world_exists

/-- info: 'Wminspect.certain_stays' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms certain_stays

/-- info: 'Wminspect.settled_stays' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms settled_stays

/-- info: 'Wminspect.asleep' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms asleep

/-- info: 'Wminspect.ahead' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms ahead

/-- info: 'Wminspect.forgotten' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms forgotten

/-- info: 'Wminspect.burst_once' depends on axioms: [propext, Quot.sound] -/
#guard_msgs in #print axioms burst_once

/-- info: 'Wminspect.burst_acts' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms burst_acts

/-- info: 'Wminspect.put_four_times' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms put_four_times

/-- info: 'Wminspect.Backed.certain' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in #print axioms Backed.certain

end Wminspect
