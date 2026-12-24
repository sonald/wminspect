import Wminspect.Question

/-!
# Answers that count, and answers that come later

Two claims about what answers can do. What holds without the answers that nothing backs is no
different with them, whatever they are. And what is settled while there is nothing left to wait
for stays as it is, whatever else comes.
-/

namespace Wminspect

/-- Answers that something backs are the same in both, and so is that there is none. The others
may be anything. -/
def Ledger.Backed (a b : Ledger) : Prop := ∀ id shown,
  match a id shown with
  | .answered value true => ∃ backed, b id shown = .answered value backed
  | .nothing => b id shown = .nothing
  | _ => True

/-- What has been answered is still answered like that, and what will not be, is not. -/
def Ledger.Later (a b : Ledger) : Prop := ∀ id shown,
  match a id shown with
  | .waiting _ | .unasked => True
  | settled => b id shown = settled

theorem Ledger.backed_same (ledger : Ledger) : ledger.Backed ledger := by
  intro id shown
  split
  · next is => exact ⟨_, is⟩
  · next is => exact is
  · trivial

/-- Another situation, in which the same is known about the window. -/
structure Situation.Same (a b : Situation) (program : Program) : Prop where
  facts : a.facts = b.facts
  small : program.Small a.limit
  small' : program.Small b.limit

theorem Standing.Fine.strictly {it : Standing} (fine : it.Fine) : it.strictly.Fine := by
  unfold Standing.strictly
  cases known : it.strict with
  | none => exact fine.possible
  | some possible => exact fine.strict _ known

/-! ### Conditions in two situations -/

theorem eval_change {change : Change} {s t : Scene} (fine : s.Fine) (fine' : t.Fine)
    (bare : s.assumed = []) (bare' : t.assumed = [])
    (between : change.Between s.facts t.facts s.view t.view) {condition : Cond}
    (small : s.Small condition) (small' : t.Small condition) :
    change.prof (s.eval condition).prof (t.eval condition).prof := by
  rw [Scene.prof_eval fine bare small, Scene.prof_eval fine' bare' small']
  exact between.looks (change.alike_same _) _

theorem try_change {change : Change} {s t : Scene} (fine : s.Fine) (fine' : t.Fine)
    (bare : s.assumed = []) (bare' : t.assumed = [])
    (between : change.Between s.facts t.facts s.view t.view) {branches : List Branch}
    (small : ∀ one ∈ branches, s.Small one.whenever ∧ t.Small one.whenever) :
    change.Branches (s.try? branches) (t.try? branches) := by
  unfold Scene.try?
  induction branches with
  | nil => exact .nil
  | cons one rest ih =>
    have here := small one (by simp)
    exact .cons (eval_change fine fine' bare bare' between here.1 here.2)
      (ih fun other isIn => small other (List.mem_cons_of_mem _ isIn))

theorem mem_conditions {program : Program} {node : Nat} {decision : Decision}
    (known : program.decisions[node]? = some decision) :
    ∀ one ∈ decision.branches, one.whenever ∈ program.conditions := by
  intro one isIn
  refine List.mem_append_left _ (List.mem_flatMap.2 ⟨decision, List.mem_of_getElem? known, ?_⟩)
  exact List.mem_map.2 ⟨one, isIn, rfl⟩

theorem meets_same {s t : Scene} (facts : s.facts = t.facts) (needs : List (List Nat)) :
    s.meets needs = t.meets needs := by
  have : s.isKnown = t.isKnown := by funext number; unfold Scene.isKnown; rw [facts]
  unfold Scene.meets
  rw [this]

/-! ### Without the answers that nothing backs -/

namespace Backed

/-- What is settled without them is the same with them. -/
theorem settled {a b : Possible} (it : Change.backed.possible a b) (fine : a.Fine) (fine' : b.Fine)
    (sure : surely a.toOne.level = .done) : b.single = a.single := by
  have either : ∀ level : Level, surely level = .done → level = .done ∨ level = .never := by decide
  have only : ∀ level : Level, Change.backed.may .never level = true → level = .never := by decide
  have same := Change.result_iff _ |>.1 (Change.single it fine fine')
  rw [← Possible.level_single fine] at sure
  rcases either _ sure with done | never
  · obtain ⟨value, is⟩ := Result.level_done done
    rw [is, same.2 _ is]
  · rw [never] at same
    rw [Result.level_never never, Result.level_never (only _ same.1)]

/-- The answer to a question that is the same either way. -/
theorem pose {s t : Scene} {a b : Ledger} (agree : a.Backed b) (id : Nat) (inputs : List Ref)
    (same : inputs.map s.read = inputs.map t.read)
    (sure : s.toBeSure (inputs.flatMap Ref.nodes) = .done) :
    Change.backed.result (s.pose a id inputs).strictAnswer (t.pose b id inputs).answer := by
  have doubt (other : Result) : Change.backed.result (.err (.doubt none)) other :=
    (Change.result_iff _).2 ⟨by simp [Result.level, Next.of, Next.level, Change.backed],
      fun _ is => nomatch is⟩
  have open' {why : Why} (is : (Next.of why).level = .maybe) (other : Result) :
      Change.backed.result (.err why) other :=
    (Change.result_iff _).2 ⟨by simp [Result.level, is, Change.backed], fun _ is => nomatch is⟩
  unfold Scene.pose
  rw [same, sure]
  dsimp only
  split
  · next why is =>
    have level := Scene.level_blocked is
    have : (Posed.strictAnswer { answer := .err why, sure := .done }) = .err why := by
      cases why <;> rfl
    rw [this]
    exact open' level _
  · split
    · exact Change.result_same _ _
    · have agree := agree id ((inputs.map t.read).map Scene.value?)
      cases is : a id ((inputs.map t.read).map Scene.value?) with
      | answered value backed =>
        cases backed with
        | false => exact doubt _
        | true =>
          rw [is] at agree
          obtain ⟨_, is⟩ := agree
          rw [is]
          exact rfl
      | nothing =>
        rw [is] at agree
        simp only at agree
        rw [agree]
        exact Change.result_same _ _
      | waiting request => exact open' rfl _
      | unasked => exact open' rfl _

/-- What all decisions come to without the answers that nothing backs, and with them, and with
any others in their place. -/
theorem nodes {a b : Situation} {program : Program} (same : a.Same b program)
    (agree : a.ledger.Backed b.ledger) (node : Nat) :
    Change.backed.possible ((a.after program).nodes node).strictly
      ((b.after program).nodes node).possible := by
  have ⟨beforeA, _⟩ := a.sound_nodes program
  have ⟨beforeB, _⟩ := b.sound_nodes program
  have unmet : Change.backed.possible Standing.nothing.strictly Standing.nothing.possible :=
    Change.possible_same _ _
  -- One decision, for whatever other situation there is.
  have put {c : Situation} (same : a.Same c program) (agree : a.ledger.Backed c.ledger)
      (before : ∀ node, (c.before program node).Sound program)
      {node : Nat} {decision : Decision} (known : program.decisions[node]? = some decision)
      (own : ∀ other, Change.backed.possible ((a.before program node).nodes other).strictly
        ((a.before program node).nodes other).possible)
      (others : ∀ other, Change.backed.possible ((a.before program node).nodes other).strictly
        ((c.before program node).nodes other).possible) :
      Change.backed.possible ((a.before program node).decide a.ledger node decision).strictly
        ((c.before program node).decide c.ledger node decision).possible := by
    have sound := beforeA node
    have sound' := before node
    have facts : (a.before program node).facts = (c.before program node).facts := same.facts
    cases met : (a.before program node).meets decision.needs with
    | false =>
      rw [Scene.decide_unmet met, Scene.decide_unmet ((meets_same facts _).symm.trans met)]
      exact unmet
    | true =>
      have met' := (meets_same facts _).symm.trans met
      refine Change.possible_congr (Scene.decide_strictly sound.fine met) (.refl _) ?_
      rw [Scene.decide_possible met']
      refine Change.possible_put ?_ (try_change sound.fine.strictly sound'.fine sound.bare sound'.bare
        ⟨fun number => ?_, ?_⟩ fun one isIn => ?_) (Scene.good_try sound.fine.strictly _)
        (Scene.good_try sound'.fine _)
      · -- The question is the same if one can be sure of it. Otherwise anything may come of it.
        unfold Scene.question
        cases decision.question with
        | none => exact Change.result_same _ _
        | some inputs =>
          dsimp only
          by_cases sure : (a.before program node).toBeSure (inputs.flatMap Ref.nodes) = .done
          · refine pose agree node inputs (List.map_congr_left fun input isIn => ?_) sure
            cases input with
            | fact number => unfold Scene.read; rw [facts]
            | node number =>
              have sure := Scene.sure_nodes sure number
                (List.mem_flatMap.2 ⟨_, isIn, by simp [Ref.nodes]⟩)
              have sure := (Standing.level_toBeSure _).symm.trans (Next.level_done.2 sure)
              have fine := (sound.fine number)
              have fine' := (sound'.fine number)
              show ((a.before program node).nodes number).result =
                ((c.before program node).nodes number).result
              rw [fine.result, fine'.result, settled (own number) fine.strictly fine.possible sure,
                settled (others number) fine.strictly fine'.possible sure]
          · have any : ∀ answer backed sure, sure ≠ Level.done →
                ∀ other, Change.backed.may (strictLevel answer backed sure) other = true := by
              decide +kernel
            have same : ((a.before program node).pose a.ledger node inputs).sure =
                (a.before program node).toBeSure (inputs.flatMap Ref.nodes) := by
              unfold Scene.pose
              dsimp only
              split
              · rfl
              · split
                · rfl
                · split <;> rfl
            refine (Change.result_iff _).2 ⟨?_, fun value is => ?_⟩
            · rw [Posed.level_strictAnswer]
              exact any _ _ _ (fun done => sure (same ▸ Next.level_done.1 done)) _
            · exact absurd (same ▸ (Posed.strictAnswer_ok.1 is).2.2) sure
      · rw [show (a.before program node).strictly.facts = (c.before program node).facts from facts]
        exact Change.fact_same _ _
      · intro other
        rw [sound.view_strictly, sound'.view]
        exact others other
      · have isIn := mem_conditions known one isIn
        exact ⟨(sound.small same.small isIn).2, (sound'.small same.small' isIn).1⟩
  have own := (a.all_nodes program (holds := fun _ it => Change.backed.possible it.strictly it.possible)
    (fun _ => unmet) fun node decision known before =>
      put ⟨rfl, same.small, same.small⟩ a.ledger.backed_same beforeA known before before).1
  exact a.both_nodes b program
    (holds := fun _ one other => Change.backed.possible one.strictly other.possible)
    (fun _ => unmet) (fun node decision known before => put same agree beforeB known (own node) before)
    node

/-- **Only answers that something backs can hide a window**: what a condition comes to without
the others, it comes to with any others as well. -/
theorem certain {a b : Situation} {program : Program} (same : a.Same b program)
    (agree : a.ledger.Backed b.ledger) {condition : Cond} (isIn : condition ∈ program.conditions)
    {known : Bool} (is : (a.after program).strictly.eval condition = .known known) :
    (b.after program).eval condition = .known known := by
  have ⟨_, sound⟩ := a.sound_nodes program
  have ⟨_, sound'⟩ := b.sound_nodes program
  have changed := eval_change sound.fine.strictly sound'.fine sound.bare sound'.bare
    (change := Change.backed)
    ⟨fun number => by
      rw [show (a.after program).strictly.facts = (b.after program).facts from same.facts]
      exact Change.fact_same _ _,
      by rw [sound.view_strictly, sound'.view]; exact nodes same agree⟩
    (sound.small same.small isIn).2 (sound'.small same.small' isIn).1
  have good := Scene.good_eval sound'.fine condition
  rw [is] at changed
  cases known with
  | true => exact good.2.1 (Change.backed.done _ changed.1)
  | false => exact good.2.2 (Change.backed.done _ changed.2.1)

end Backed

/-! ### When more answers come -/

namespace Later

/-- As long as nothing that a question passes on is open, it stays the same question, and an
answer to it stays its answer. -/
theorem pose {s t : Scene} {a b : Ledger} (agree : a.Later b) (id : Nat) (inputs : List Ref)
    (real : ∀ input, (s.read input).Real True) (real' : ∀ input, (t.read input).Real True)
    (reads : ∀ input ∈ inputs, Change.later.result (s.read input) (t.read input)) :
    Change.later.result (s.pose a id inputs).answer (t.pose b id inputs).answer ∧
      ∀ value, (s.pose a id inputs).answer = .ok value →
        (t.pose b id inputs).backed = (s.pose a id inputs).backed := by
  have open' {why : Why} (is : (Next.of why).level = .maybe) (other : Result) :
      Change.later.result (.err why) other :=
    (Change.result_iff _).2 ⟨by simp [Result.level, is, Change.later], fun _ is => nomatch is⟩
  cases waits : Scene.blocked (inputs.map s.read) with
  | some why =>
    have : s.pose a id inputs = { answer := .err why, sure := s.toBeSure (inputs.flatMap Ref.nodes) } := by
      unfold Scene.pose; dsimp only; rw [waits]
    rw [this]
    exact ⟨open' (Scene.level_blocked waits) _, fun _ is => nomatch is⟩
  | none =>
    have real {s : Scene} (real : ∀ input, (s.read input).Real True) :
        ∀ one ∈ inputs.map s.read, one.Real True := by
      intro one isIn
      obtain ⟨input, _, rfl⟩ := List.mem_map.1 isIn
      exact real input
    have quiet := (Scene.blocked_none (real ‹_›)).1 waits
    have stays : ∀ level other : Level, Change.later.may level other = true → level ≠ .maybe →
        other ≠ .maybe ∧ (other = .done → level = .done) := by decide
    have each : ∀ input ∈ inputs, (t.read input).level ≠ .maybe ∧
        Scene.value? (s.read input) = Scene.value? (t.read input) := by
      intro input isIn
      have same := (Change.result_iff _).1 (reads input isIn)
      have stays := stays _ _ same.1 (quiet _ (List.mem_map.2 ⟨input, isIn, rfl⟩))
      refine ⟨stays.1, ?_⟩
      cases one : s.read input with
      | ok value => rw [same.2 _ one]
      | err why =>
        cases other : t.read input with
        | err _ => rfl
        | ok value =>
          rw [one, other] at stays
          exact absurd (Next.level_done.1 (stays.2 rfl)) (Next.of_ne_done why)
    have waits' : Scene.blocked (inputs.map t.read) = none := by
      refine (Scene.blocked_none (real real')).2 fun one isIn => ?_
      obtain ⟨input, there, rfl⟩ := List.mem_map.1 isIn
      exact (each input there).1
    have shown : (inputs.map s.read).map Scene.value? = (inputs.map t.read).map Scene.value? := by
      rw [List.map_map, List.map_map]
      exact List.map_congr_left fun input isIn => (each input isIn).2
    have agree := agree id ((inputs.map t.read).map Scene.value?)
    unfold Scene.pose
    dsimp only
    rw [waits, waits', shown]
    dsimp only
    split
    · exact ⟨Change.result_same _ _, fun _ is => nomatch is⟩
    · cases is : a id ((inputs.map t.read).map Scene.value?) with
      | answered value backed =>
        rw [is] at agree
        simp only at agree
        rw [agree]
        exact ⟨Change.result_same _ _, fun _ _ => rfl⟩
      | nothing =>
        rw [is] at agree
        simp only at agree
        rw [agree]
        exact ⟨Change.result_same _ _, fun _ _ => rfl⟩
      | waiting request => exact ⟨open' rfl _, fun _ is => nomatch is⟩
      | unasked => exact ⟨open' rfl _, fun _ is => nomatch is⟩

/-- The same without the answers that nothing backs. -/
theorem strictAnswer {a b : Posed} (answer : Change.later.result a.answer b.answer)
    (backed : ∀ value, a.answer = .ok value → b.backed = a.backed)
    (sure : Change.later.may a.sure.level b.sure.level = true) :
    Change.later.result a.strictAnswer b.strictAnswer := by
  have ⟨level, same⟩ := (Change.result_iff _).1 answer
  have all : ∀ (answer answer' : Level), Change.later.may answer answer' = true →
      ∀ (sure sure' : Level), Change.later.may sure sure' = true →
      ∀ backed backed' : Bool, (answer = .done → backed' = backed) →
      Change.later.may (strictLevel answer backed sure) (strictLevel answer' backed' sure') = true := by
    decide +kernel
  refine (Change.result_iff _).2 ⟨?_, fun value is => ?_⟩
  · rw [Posed.level_strictAnswer, Posed.level_strictAnswer]
    refine all _ _ level _ _ sure _ _ fun done => ?_
    obtain ⟨value, is⟩ := Result.level_done done
    exact backed value is
  · have ⟨is, counts, done⟩ := Posed.strictAnswer_ok.1 is
    have stays : ∀ level : Level, Change.later.may .done level = true → level = .done := by decide
    refine Posed.strictAnswer_ok.2 ⟨same _ is, (backed _ is).trans counts, ?_⟩
    rw [done] at sure
    exact Next.level_done.1 (stays _ sure)

theorem sure_pose (s : Scene) (ledger : Ledger) (id : Nat) (inputs : List Ref) :
    (s.pose ledger id inputs).sure = s.toBeSure (inputs.flatMap Ref.nodes) := by
  unfold Scene.pose
  dsimp only
  split
  · rfl
  · split
    · rfl
    · split <;> rfl

/-- How all decisions change when more answers come, with and without the answers that nothing
backs. -/
theorem nodes {a b : Situation} {program : Program} (same : a.Same b program)
    (agree : a.ledger.Later b.ledger) (node : Nat) :
    Change.later.possible ((a.after program).nodes node).possible
        ((b.after program).nodes node).possible ∧
      Change.later.possible ((a.after program).nodes node).strictly
        ((b.after program).nodes node).strictly := by
  have ⟨beforeA, _⟩ := a.sound_nodes program
  have ⟨beforeB, _⟩ := b.sound_nodes program
  have ⟨realA, _⟩ := a.real_nodes program (out := True) fun _ _ _ _ => trivial
  have ⟨realB, _⟩ := b.real_nodes program (out := True) fun _ _ _ _ => trivial
  refine a.both_nodes b program (holds := fun _ one other =>
    Change.later.possible one.possible other.possible ∧
      Change.later.possible one.strictly other.strictly)
    (fun _ => ⟨Change.possible_same _ _, Change.possible_same _ _⟩)
    (fun node decision known before => ?_) node
  have sound := beforeA node
  have sound' := beforeB node
  have facts : (a.before program node).facts = (b.before program node).facts := same.facts
  cases met : (a.before program node).meets decision.needs with
  | false =>
    rw [Scene.decide_unmet met, Scene.decide_unmet ((meets_same facts _).symm.trans met)]
    exact ⟨Change.possible_same _ _, Change.possible_same _ _⟩
  | true =>
    have met' := (meets_same facts _).symm.trans met
    have small : ∀ one ∈ decision.branches, _ := fun one isIn =>
      And.intro (sound.small same.small (mem_conditions known one isIn))
        (sound'.small same.small' (mem_conditions known one isIn))
    have known (number : Nat) : Change.later.fact ((a.before program node).facts number)
        ((b.before program node).facts number) := by rw [facts]; exact Change.fact_same _ _
    -- Its question first.
    have ⟨answer, backed, sure⟩ :
        Change.later.result ((a.before program node).question a.ledger node decision).answer
          ((b.before program node).question b.ledger node decision).answer ∧
        (∀ value, ((a.before program node).question a.ledger node decision).answer = .ok value →
          ((b.before program node).question b.ledger node decision).backed =
            ((a.before program node).question a.ledger node decision).backed) ∧
        Change.later.may ((a.before program node).question a.ledger node decision).sure.level
          ((b.before program node).question b.ledger node decision).sure.level = true := by
      unfold Scene.question
      cases decision.question with
      | none => exact ⟨Change.result_same _ _, fun _ _ => rfl, Change.later.same _⟩
      | some inputs =>
        dsimp only
        have ⟨answer, backed⟩ := pose agree node inputs (Scene.real_read (realA node))
          (Scene.real_read (realB node)) fun input _ => by
            cases input with
            | fact number => unfold Scene.read; rw [facts]; exact Change.result_same _ _
            | node number =>
              show Change.later.result ((a.before program node).nodes number).result
                ((b.before program node).nodes number).result
              rw [(sound.fine number).result, (sound'.fine number).result]
              exact Change.single (before number).1 (sound.fine number).possible
                (sound'.fine number).possible
        refine ⟨answer, backed, ?_⟩
        rw [sure_pose, sure_pose]
        refine Scene.sure_change _ fun number _ => ?_
        have keeps : ∀ a b : Level, Change.later.may a b = true →
            Change.later.may (surely a) (surely b) = true := by decide
        rw [Standing.level_toBeSure, Standing.level_toBeSure]
        exact keeps _ _ (before number).2.toOne
    constructor
    · rw [Scene.decide_possible met, Scene.decide_possible met']
      refine Change.possible_put answer (try_change sound.fine sound'.fine sound.bare sound'.bare
        ⟨known, ?_⟩ fun one isIn => ⟨(small one isIn).1.1, (small one isIn).2.1⟩)
        (Scene.good_try sound.fine _) (Scene.good_try sound'.fine _)
      rw [sound.view, sound'.view]
      exact fun other => (before other).1
    · refine Change.possible_congr (Scene.decide_strictly sound.fine met)
        (Scene.decide_strictly sound'.fine met') ?_
      refine Change.possible_put (strictAnswer answer backed sure)
        (try_change sound.fine.strictly sound'.fine.strictly sound.bare sound'.bare
          ⟨known, ?_⟩ fun one isIn => ⟨(small one isIn).1.2, (small one isIn).2.2⟩)
        (Scene.good_try sound.fine.strictly _) (Scene.good_try sound'.fine.strictly _)
      rw [sound.view_strictly, sound'.view_strictly]
      exact fun other => (before other).2

/-- How conditions change when more answers come, in both readings. -/
theorem eval {a b : Situation} {program : Program} (same : a.Same b program)
    (agree : a.ledger.Later b.ledger) {condition : Cond} (isIn : condition ∈ program.conditions) :
    Change.later.prof ((a.after program).eval condition).prof ((b.after program).eval condition).prof ∧
      Change.later.prof ((a.after program).strictly.eval condition).prof
        ((b.after program).strictly.eval condition).prof := by
  have ⟨_, sound⟩ := a.sound_nodes program
  have ⟨_, sound'⟩ := b.sound_nodes program
  have facts (number : Nat) : Change.later.fact ((a.after program).facts number)
      ((b.after program).facts number) := by
    rw [show (a.after program).facts = (b.after program).facts from same.facts]
    exact Change.fact_same _ _
  have small := sound.small same.small isIn
  have small' := sound'.small same.small' isIn
  constructor
  · refine eval_change sound.fine sound'.fine sound.bare sound'.bare ⟨facts, ?_⟩ small.1 small'.1
    rw [sound.view, sound'.view]
    exact fun node => (nodes same agree node).1
  · refine eval_change sound.fine.strictly sound'.fine.strictly sound.bare sound'.bare ⟨facts, ?_⟩
      small.2 small'.2
    rw [sound.view_strictly, sound'.view_strictly]
    exact fun node => (nodes same agree node).2

end Later

end Wminspect
