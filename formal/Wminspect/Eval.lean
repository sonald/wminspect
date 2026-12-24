import Wminspect.Cases

/-!
# Conditions

`Scene.eval` looks at a condition as a whole first, and only goes through the values of
decisions one by one if that can make a difference. Here is what it comes to: the same as if
it went through the values of every decision that the condition names twice, whatever is known
about them. So two situations can be compared even if the engine takes different ways.
-/

namespace Wminspect

/-- What each decision can come to. -/
abbrev Env := Nat → Possible

/-- The same with one decision settled. -/
def Env.set (env : Env) (node : Nat) (it : Result) : Env :=
  fun other => if other = node then .only it else env other

/-- What a comparison comes to that comes to `check` for each value. -/
def lookAt (check : Value → Prof) : Result → Prof
  | .ok value => check value
  | .err why => .flat (Next.of why).level

/-- `Scene::each`, by levels. -/
def lookEach (facts : Nat → Fact) (env : Env) (what : Ref) (check : Value → Prof) : Prof :=
  match what with
  | .fact number =>
    match facts number with
    | .known value => check value
    | .absent => .absent
    | .lost => .flat .never
  | .node number => (env number).through (lookAt check)

/-- What a comparison gives, if that can be told. -/
def told : Option Bool → Prof
  | some true => .yes
  | some false => .no
  | none => .flat .never

/-- `Scene::combine`, by levels. -/
def look (facts : Nat → Fact) (env : Env) : Cond → Prof
  | .top => .yes
  | .test (.one left check) => lookEach facts env left fun a => told (check.holds a)
  | .test (.two left right check) =>
    lookEach facts env left fun a => lookEach facts env right fun b => told (check.holds a b)
  | .not it => (look facts env it).negate
  | .all a b => (look facts env a).and (look facts env b)
  | .any a b => (look facts env a).or (look facts env b)

/-- `Scene::case_by_case`, by levels. -/
def looks (facts : Nat → Fact) (env : Env) (condition : Cond) : List Nat → Prof
  | [] => look facts env condition
  | node :: rest => (env node).through fun it => looks facts (env.set node it) condition rest

/-- As a decision is put together: it can only be known to have a value if that is the only
one it can have. -/
structure Standing.Fine (it : Standing) : Prop where
  possible : it.possible.Fine
  strict : ∀ possible, it.strict = some possible → possible.Fine
  result : it.result = it.possible.single

theorem Standing.fine_nothing : Standing.nothing.Fine where
  possible := Possible.fine_only _
  strict := fun _ known => nomatch known
  result := rfl

namespace Scene
variable {s : Scene}

/-- What a decision can come to in the reading at hand. -/
def view (s : Scene) (node : Nat) : Possible :=
  (s.strictly? node).getD (s.nodes node).possible

/-- The same, or what it is taken to be. -/
def sees (s : Scene) (node : Nat) : Possible :=
  match s.assumed.lookup node with
  | some it => .only it
  | none => s.view node

def Fine (s : Scene) : Prop := ∀ node, (s.nodes node).Fine

theorem Fine.view (fine : s.Fine) (node : Nat) : (s.view node).Fine := by
  unfold Scene.view strictly?
  split
  · cases known : (s.nodes node).strict with
    | none => exact (fine node).possible
    | some it => exact (fine node).strict _ known
  · exact (fine node).possible

theorem Fine.sees (fine : s.Fine) (node : Nat) : (s.sees node).Fine := by
  unfold Scene.sees
  split
  · exact Possible.fine_only _
  · exact fine.view node

/-- Where the engine takes the value as it is, there is only this one. -/
theorem view_single (fine : s.Fine) {node : Nat} {value : Value}
    (known : (s.nodes node).result = .ok value) (plain : s.strictly? node = none) :
    ∀ one ∈ (s.view node).outcomes, one = .ok value := by
  have : (s.view node) = (s.nodes node).possible := by simp [Scene.view, plain]
  rw [this]
  exact (Possible.single_iff (fine node).possible).1 ((fine node).result ▸ known)

/-- Name a decision that stands in the way. That does not change what is known. -/
def blame (node : Nat) : Truth → Truth
  | .unknown it => .unknown { it with causes := node :: it.causes }
  | known => known

theorem prof_blame (node : Nat) (it : Truth) : (blame node it).prof = it.prof := by
  cases it <;> rfl

theorem good_blame (node : Nat) {it : Truth} (good : it.Good) : (blame node it).Good := by
  cases it with
  | unknown it => exact ⟨good.1, fun known => (nomatch good.2.1 known), fun known => (nomatch good.2.2 known)⟩
  | _ => exact good

/-- The engine takes a value as it is, or goes through all there are. -/
theorem cases_view (s : Scene) (node : Nat) (check : Result → Truth) :
    (∃ value, (s.nodes node).result = .ok value ∧ s.strictly? node = none ∧
      s.cases node check = check (.ok value)) ∨
    s.cases node check = blame node ((s.view node).cases check) := by
  unfold Scene.cases
  split
  · next value known plain => exact .inl ⟨value, known, plain, rfl⟩
  · exact .inr rfl

theorem prof_scene_cases (fine : s.Fine) (node : Nat) (check : Result → Truth) :
    (s.cases node check).prof = (s.view node).through fun one => (check one).prof := by
  rcases s.cases_view node check with ⟨value, known, plain, same⟩ | same
  · rw [same]
    exact (Possible.through_const fun one isIn => by rw [view_single fine known plain one isIn]).symm
  · rw [same, prof_blame, Possible.prof_cases (fine.view node)]

theorem good_scene_cases (fine : s.Fine) (node : Nat) {check : Result → Truth}
    (good : ∀ one, (check one).Good) : (s.cases node check).Good := by
  rcases s.cases_view node check with ⟨value, _, _, same⟩ | same
  · rw [same]; exact good _
  · rw [same]; exact good_blame node (Possible.good_cases (fine.view node) good)

theorem prof_each (fine : s.Fine) (what : Ref) (check : Value → Truth) :
    (s.each what check).prof = lookEach s.facts s.sees what fun it => (check it).prof := by
  have case (it : Result) :
      (each.case check it).prof = lookAt (fun it => (check it).prof) it := by cases it <;> rfl
  cases what with
  | fact number => simp only [each, lookEach]; cases s.facts number <;> rfl
  | node number =>
    simp only [each, lookEach, sees]
    cases s.assumed.lookup number with
    | some it => exact case it
    | none => rw [prof_scene_cases fine]; exact Possible.through_congr fun one _ => case one

theorem good_each (fine : s.Fine) (what : Ref) {check : Value → Truth}
    (good : ∀ value, (check value).Good) : (s.each what check).Good := by
  have case (it : Result) : (each.case check it).Good := by
    cases it with
    | ok value => exact good value
    | err why => exact Truth.good_openTo (Next.of_ne_done why)
  cases what with
  | fact number =>
    simp only [each]
    cases s.facts number with
    | known value => exact good value
    | absent => exact Truth.good_absent
    | lost => exact Truth.good_openTo (fun known => nomatch known)
  | node number =>
    simp only [each]
    cases s.assumed.lookup number with
    | some it => exact case it
    | none => exact good_scene_cases fine _ case

theorem prof_decided (left : Ref) (it : Option Bool) : (decided left it).prof = told it := by
  cases it with
  | none => rfl
  | some it => cases it <;> rfl

theorem good_decided (left : Ref) (it : Option Bool) : (decided left it).Good := by
  cases it with
  | none =>
    refine ⟨by simp [decided, Prof.Good, Unknown.prof, Unknown.openTo, Level.opposite], ?_, ?_⟩ <;>
      simp [decided, Unknown.prof, Unknown.openTo]
  | some it => exact Truth.good_known it

theorem prof_combine (fine : s.Fine) (condition : Cond) :
    (s.combine condition).prof = look s.facts s.sees condition := by
  induction condition with
  | top => rfl
  | test it =>
    cases it with
    | one left check => simp only [combine, test, prof_each fine, prof_decided, look]
    | two left right check => simp only [combine, test, prof_each fine, prof_decided, look]
  | not it ih => simp only [combine, Truth.prof_negate, ih, look]
  | all a b first second => simp only [combine, Truth.prof_and, first, second, look]
  | any a b first second => simp only [combine, Truth.prof_or, first, second, look]

theorem good_combine (fine : s.Fine) (condition : Cond) : (s.combine condition).Good := by
  induction condition with
  | top => exact Truth.good_yes
  | test it =>
    cases it with
    | one left check => exact good_each fine _ fun _ => good_decided _ _
    | two left right check =>
      exact good_each fine _ fun _ => good_each fine _ fun _ => good_decided _ _
  | not it ih => exact ih.negate
  | all a b first second => exact first.and second
  | any a b first second => exact first.or second

/-- Going through the values of decisions that nothing is taken for. -/
theorem prof_caseByCase (fine : s.Fine) (condition : Cond) {nodes : List Nat}
    (once : nodes.Nodup) (fresh : ∀ node ∈ nodes, s.assumed.lookup node = none) :
    (s.caseByCase condition nodes).prof = looks s.facts s.sees condition nodes := by
  induction nodes generalizing s with
  | nil => exact prof_combine fine condition
  | cons node rest ih =>
    have ⟨notIn, once⟩ := List.nodup_cons.1 once
    unfold caseByCase looks
    rw [prof_scene_cases fine, show s.sees node = s.view node by simp [sees, fresh node (by simp)]]
    refine Possible.through_congr fun it _ => ?_
    rw [ih (s := { s with assumed := (node, it) :: s.assumed }) fine once fun other isIn => ?_]
    · congr 1
      funext other
      by_cases same : other = node
      · simp [sees, Env.set, same]
      · simp [sees, Env.set, same, List.lookup_cons, beq_eq_false_iff_ne.2 same]; rfl
    · have : other ≠ node := fun same => notIn (same ▸ isIn)
      rw [List.lookup_cons, beq_eq_false_iff_ne.2 this]
      exact fresh other (by simp [isIn])

theorem good_caseByCase (fine : s.Fine) (condition : Cond) (nodes : List Nat) :
    (s.caseByCase condition nodes).Good := by
  induction nodes generalizing s with
  | nil => exact good_combine fine condition
  | cons node rest ih => exact good_scene_cases fine _ fun it => ih fine

end Scene

/-! ### Where looking at single values makes no difference -/

/-- Some decisions are settled, each to one of the values it can have. -/
def Env.Narrows (narrow env : Env) : Prop :=
  ∀ node, narrow node = env node ∨ ∃ one ∈ (env node).outcomes, narrow node = .only one

namespace Env.Narrows
variable {narrow env : Env}

theorem refl (env : Env) : env.Narrows env := fun _ => .inl rfl

theorem mem (it : narrow.Narrows env) {node : Nat} {one : Result}
    (isIn : one ∈ (narrow node).outcomes) : one ∈ (env node).outcomes := by
  rcases it node with same | ⟨other, otherIn, same⟩
  · exact same ▸ isIn
  · rw [same] at isIn
    simp only [Possible.outcomes_only, List.mem_singleton] at isIn
    exact isIn ▸ otherIn

theorem set (it : narrow.Narrows env) {node : Nat} {one : Result}
    (isIn : one ∈ (narrow node).outcomes) : (narrow.set node one).Narrows env := by
  intro other
  by_cases same : other = node
  · subst same; exact .inr ⟨one, it.mem isIn, by simp [Env.set]⟩
  · simpa [Env.set, same] using it other

end Env.Narrows

namespace Scene
variable {s : Scene}

theorem width_view (s : Scene) (node : Nat) : s.width node = (s.view node).branches.length + 1 := rfl

theorem not_several {node : Nat} (not : s.several node = false) : (s.view node).branches = [] := by
  simpa [several, width_view] using not

/-- However much is settled, it comes to the same, provided that none of the decisions that
stand in its way has several values. In particular, what is known stays known. -/
def Steady (s : Scene) (it : Truth) (look : Env → Prof) : Prop :=
  (∀ unknown, it = .unknown unknown → unknown.causes.any s.several = false) →
    ∀ env, Env.Narrows env s.view → look env = it.prof

theorem Steady.each (fine : s.Fine) (bare : s.assumed = []) (what : Ref) {check : Value → Truth}
    {look : Env → Value → Prof} (steady : ∀ value, s.Steady (check value) (look · value)) :
    s.Steady (s.each what check) fun env => lookEach s.facts env what (look env) := by
  cases what with
  | fact number =>
    simp only [Scene.each, lookEach]
    cases s.facts number with
    | known value => exact steady value
    | absent => exact fun _ _ _ => rfl
    | lost => exact fun _ _ _ => rfl
  | node number =>
    intro quiet env narrows
    have case (one : Result) (quiet : ∀ unknown, each.case check one = .unknown unknown →
        unknown.causes.any s.several = false) :
        lookAt (look env) one = (each.case check one).prof := by
      cases one with
      | ok value => exact steady value quiet env narrows
      | err why => rfl
    simp only [Scene.each, bare, List.lookup_nil] at quiet ⊢
    simp only [lookEach]
    rcases s.cases_view number (each.case check) with ⟨value, known, plain, same⟩ | same
    · rw [same] at quiet ⊢
      refine Possible.through_const fun one isIn => ?_
      rw [view_single fine known plain one (narrows.mem isIn)]
      exact case _ quiet
    · rw [same] at quiet ⊢
      have known {it : Truth} (is : it = .yes ∨ it = .no)
          (all : (s.view number).cases (each.case check) = it) :
          (env number).through (lookAt (look env)) = it.prof := by
        refine Possible.through_const fun one isIn => ?_
        have eq := (Possible.cases_known (fine.view number) is).1 all one (narrows.mem isIn)
        rw [case one fun unknown isUnknown => ?_, eq]
        rw [eq] at isUnknown
        rcases is with rfl | rfl <;> cases isUnknown
      cases all : (s.view number).cases (each.case check) with
      | yes => exact known (.inl rfl) all
      | no => exact known (.inr rfl) all
      | unknown it =>
        rw [all] at quiet
        have quiet := quiet _ rfl
        simp only [List.any_cons, Bool.or_eq_false_iff] at quiet
        have none := not_several quiet.1
        have is : s.view number = .only (s.view number).last := by
          cases it : s.view number with
          | mk branches last => rw [it] at none; simp only at none; subst none; rfl
        have settled : env number = .only (s.view number).last := by
          rcases narrows number with same | ⟨one, isIn, same⟩
          · exact same.trans is
          · rw [is, Possible.outcomes_only, List.mem_singleton] at isIn
            rw [same, isIn]
        have only : each.case check (s.view number).last = .unknown it := by rw [is] at all; exact all
        rw [settled, Possible.through_only, case _ fun unknown isUnknown => ?_, only, prof_blame]
        rw [only] at isUnknown
        cases isUnknown
        exact quiet.2

theorem Steady.negate {it : Truth} {look : Env → Prof} (steady : s.Steady it look) :
    s.Steady it.negate fun env => (look env).negate := by
  intro quiet env narrows
  dsimp only
  rw [steady (fun unknown is => ?_) env narrows, Truth.prof_negate]
  subst is
  exact quiet unknown.negate rfl

theorem Steady.and {a b : Truth} {first second : Env → Prof} (steady : s.Steady a first)
    (other : s.Steady b second) : s.Steady (a.and b) fun env => (first env).and (second env) := by
  have facts : ∀ x : Level, Level.never.and x = .never ∧ x.and .never = .never ∧
      Level.done.or x = .done ∧ x.or .done = .done := by decide
  intro quiet env narrows
  dsimp only
  have left (it : ∀ unknown, a = .unknown unknown → unknown.causes.any s.several = false) :=
    steady it env narrows
  have right (it : ∀ unknown, b = .unknown unknown → unknown.causes.any s.several = false) :=
    other it env narrows
  cases a with
  | no => rw [left (fun _ is => nomatch is)]; simp [Truth.and, Prof.and, Prof.no, facts]
  | yes =>
    rw [left (fun _ is => nomatch is), right fun unknown is => quiet unknown (by subst is; rfl)]
    exact (Truth.prof_and _ _).symm
  | unknown a =>
    cases b with
    | no => rw [right (fun _ is => nomatch is)]; simp [Truth.and, Prof.and, Prof.no, facts]
    | yes =>
      rw [right (fun _ is => nomatch is), left fun unknown is => quiet unknown (by cases is; rfl)]
      exact (Truth.prof_and _ _).symm
    | unknown b =>
      have quiet := quiet _ rfl
      simp only [Unknown.both, List.any_append, Bool.or_eq_false_iff] at quiet
      rw [left fun _ is => by cases is; exact quiet.1, right fun _ is => by cases is; exact quiet.2]
      exact (Truth.prof_and _ _).symm

theorem steady_combine (fine : s.Fine) (bare : s.assumed = []) (condition : Cond) :
    s.Steady (s.combine condition) (look s.facts · condition) := by
  have told (left : Ref) (it : Option Bool) : s.Steady (decided left it) fun _ => told it :=
    fun _ _ _ => (prof_decided left it).symm
  induction condition with
  | top => exact fun _ _ _ => rfl
  | test it =>
    cases it with
    | one left check => exact .each fine bare _ fun _ => told _ _
    | two left right check => exact .each fine bare _ fun _ => .each fine bare _ fun _ => told _ _
  | not it ih => exact ih.negate
  | all a b first second => exact first.and second
  | any a b first second => exact (first.negate.and second.negate).negate

/-- Then it does not matter which decisions are gone through. -/
theorem looks_steady {condition : Cond} {it : Prof} {facts : Nat → Fact} {env : Env}
    (steady : ∀ narrow, Env.Narrows narrow env → look facts narrow condition = it)
    (nodes : List Nat) : looks facts env condition nodes = it := by
  have all : ∀ narrow, Env.Narrows narrow env → looks facts narrow condition nodes = it := by
    induction nodes with
    | nil => exact steady
    | cons node rest ih =>
      exact fun narrow narrows => Possible.through_const fun one isIn => ih _ (narrows.set isIn)
  exact all env (.refl env)

/-! ### Decisions that are named twice -/

theorem again_nodup (nodes : List Nat) : (again nodes).Nodup := by
  have go : ∀ nodes seen found, found.Nodup → (again.go nodes seen found).Nodup := by
    intro nodes
    induction nodes with
    | nil => exact fun _ _ once => once
    | cons node rest ih =>
      intro seen found once
      unfold again.go
      split
      · next new =>
        refine ih _ _ (List.nodup_append.2 ⟨once, by simp, fun a isIn b isNode same => ?_⟩)
        simp only [List.mem_singleton] at isNode
        subst same isNode
        simp [isIn] at new
      · exact ih _ _ once
  exact go nodes [] [] List.nodup_nil

/-- It makes no difference whether some are left out before or afterwards. -/
theorem again_filter (keep : Nat → Bool) (nodes : List Nat) :
    again (nodes.filter keep) = (again nodes).filter keep := by
  have go : ∀ nodes seen found, again.go (nodes.filter keep) (seen.filter keep) (found.filter keep) =
      (again.go nodes seen found).filter keep := by
    intro nodes
    induction nodes with
    | nil => exact fun _ _ => rfl
    | cons node rest ih =>
      intro seen found
      by_cases kept : keep node = true
      · have same : ∀ list : List Nat, (list.filter keep).contains node = list.contains node := by
          intro list
          rw [Bool.eq_iff_iff]
          simp [kept]
        rw [List.filter_cons_of_pos kept]
        unfold again.go
        rw [same, same]
        split
        · rw [← ih, List.filter_append, List.filter_cons_of_pos kept, List.filter_nil]
        · rw [← ih, List.filter_cons_of_pos kept]
      · rw [List.filter_cons_of_neg kept, again.go]
        split
        · rw [← ih, List.filter_append, List.filter_cons_of_neg kept, List.filter_nil, List.append_nil]
        · rw [← ih, List.filter_cons_of_neg kept]
  exact go nodes [] []

/-- Decisions with a single value do not have to be gone through. -/
theorem looks_filter {facts : Nat → Fact} {keep : Nat → Bool} (condition : Cond) (nodes : List Nat)
    {env : Env} (single : ∀ node, keep node = false → (env node).branches = []) :
    looks facts env condition (nodes.filter keep) = looks facts env condition nodes := by
  have goOn {env : Env} (single : ∀ node, keep node = false → (env node).branches = [])
      (node : Nat) (it : Result) (other : Nat) (left : keep other = false) :
      ((env.set node it) other).branches = [] := by
    unfold Env.set
    split
    · rfl
    · exact single other left
  induction nodes generalizing env with
  | nil => rfl
  | cons node rest ih =>
    by_cases kept : keep node = true
    · rw [List.filter_cons_of_pos kept]
      exact Possible.through_congr fun it _ => ih (goOn single node it)
    · rw [List.filter_cons_of_neg kept, ih single]
      have none := single node (by simpa using kept)
      have is : env node = .only (env node).last := by
        cases it : env node with
        | mk branches last => rw [it] at none; simp only at none; subst none; rfl
      have same : env.set node (env node).last = env := by
        funext other
        by_cases same : other = node
        · subst same; simp [Env.set, ← is]
        · simp [Env.set, same]
      rw [looks, is, Possible.through_only, same]

/-! ### All of it -/

/-- The decisions that a condition names twice do not have more values together than are gone
through. -/
def Small (s : Scene) (condition : Cond) : Prop :=
  ∀ limit, s.limit = some limit → ((again condition.nodes).map s.width).foldl (· * ·) 1 ≤ limit

theorem width_filter (s : Scene) (nodes : List Nat) (start : Nat) :
    ((nodes.filter s.several).map s.width).foldl (· * ·) start =
      (nodes.map s.width).foldl (· * ·) start := by
  induction nodes generalizing start with
  | nil => rfl
  | cons node rest ih =>
    by_cases several : s.several node = true
    · rw [List.filter_cons_of_pos several]; exact ih _
    · rw [List.filter_cons_of_neg several, ih]
      have : s.width node = 1 := by simp [width_view, not_several (by simpa using several)]
      simp [this]

/-- What a condition comes to is what it comes to for each value of the decisions that it names
twice, put together. -/
theorem prof_eval (fine : s.Fine) (bare : s.assumed = []) {condition : Cond}
    (small : s.Small condition) :
    (s.eval condition).prof = looks s.facts s.view condition (again condition.nodes) := by
  have steady := steady_combine fine bare condition
  unfold eval
  cases all : s.combine condition with
  | yes => rw [all] at steady; exact (looks_steady (steady fun _ is => nomatch is) _).symm
  | no => rw [all] at steady; exact (looks_steady (steady fun _ is => nomatch is) _).symm
  | unknown it =>
    rw [all] at steady
    dsimp only
    by_cases gate : it.causes.any s.several = true
    · have nodes : s.namedTwice condition it.causes = again (condition.nodes.filter s.several) := by
        unfold namedTwice
        rw [ite_eq_left gate]
        cases limit : s.limit with
        | none => rfl
        | some limit' =>
          have := small _ limit
          rw [← width_filter, ← again_filter] at this
          exact ite_eq_right (Nat.not_lt.2 this)
      have skipped := looks_filter (facts := s.facts) (keep := s.several) condition
        (again condition.nodes) (env := s.view) fun _ => not_several
      rw [nodes, again_filter, ← skipped]
      split
      · next none =>
        rw [none]
        exact all ▸ prof_combine fine condition ▸ by simp [looks, show s.sees = s.view by funext; simp [sees, bare]]
      · rw [prof_caseByCase fine condition ((again_nodup _).sublist List.filter_sublist)
          fun _ _ => by simp [bare], show s.sees = s.view by funext; simp [sees, bare]]
    · have nodes : s.namedTwice condition it.causes = [] := by
        unfold namedTwice
        rw [ite_eq_right gate]
      rw [nodes]
      exact (looks_steady (steady fun _ is => by cases is; simpa using gate) _).symm

/-- Even if there are too many of them, it is what it comes to for some of them. -/
theorem prof_eval_some (fine : s.Fine) (bare : s.assumed = []) (condition : Cond) :
    ∃ nodes, (s.eval condition).prof = looks s.facts s.view condition nodes := by
  have whole : (s.combine condition).prof = looks s.facts s.view condition [] := by
    rw [prof_combine fine, show s.sees = s.view by funext; simp [sees, bare]]; rfl
  unfold eval
  cases all : s.combine condition with
  | yes => rw [all] at whole; exact ⟨[], whole⟩
  | no => rw [all] at whole; exact ⟨[], whole⟩
  | unknown it =>
    rw [all] at whole
    dsimp only
    split
    · exact ⟨[], whole⟩
    · next nodes _ =>
      have once : (s.namedTwice condition it.causes).Nodup := by
        unfold namedTwice
        split
        · dsimp only
          split
          · split
            · exact List.nodup_nil
            · exact again_nodup _
          · exact again_nodup _
        · exact List.nodup_nil
      exact ⟨_, (prof_caseByCase fine condition once fun _ _ => by simp [bare]).trans
        (by rw [show s.sees = s.view by funext; simp [sees, bare]])⟩

theorem good_eval (fine : s.Fine) (condition : Cond) : (s.eval condition).Good := by
  unfold eval
  cases all : s.combine condition with
  | yes => exact Truth.good_yes
  | no => exact Truth.good_no
  | unknown it =>
    dsimp only
    split
    · exact all ▸ good_combine fine condition
    · exact good_caseByCase fine condition _

end Scene

end Wminspect
