import Wminspect.Sleep

/-!
# What is not repeated

Events come in bursts, and a rule about recent events acts once for each. Questions fail, and are
put again, but not forever. What the engine forgets of the past, it does not need any more.
-/

namespace Wminspect

/-! ### Bursts -/

/-- How far two times are from each other. -/
def apart (a b : Time) : Time := max a b - min a b

theorem apart_comm (a b : Time) : apart a b = apart b a := by unfold apart; omega

/-- Of the times at which a condition holds, those that act. They come in the order in which they
are judged, which need not be the one in which they were. `held` are those judged before. -/
def acting (last : Time) (held : List Time) : List Time → List Time
  | [] => []
  | now :: rest =>
    if isFirst last held now then now :: acting last (now :: held) rest
    else acting last (now :: held) rest

variable {last keep now : Time} {held times : List Time}

theorem isFirst_iff : isFirst last held now = true ↔ ∀ other ∈ held, last ≤ apart other now := by
  simp [isFirst, apart]

theorem acting_far {time : Time} (isIn : time ∈ acting last held times) :
    ∀ other ∈ held, last ≤ apart other time := by
  induction times generalizing held with
  | nil => exact nomatch isIn
  | cons now rest ih =>
    unfold acting at isIn
    split at isIn
    · next first =>
      cases List.mem_cons.1 isIn with
      | inl is => rw [is]; exact isFirst_iff.1 first
      | inr isIn => exact fun other among => ih isIn other (List.mem_cons_of_mem _ among)
    · exact fun other among => ih isIn other (List.mem_cons_of_mem _ among)

/-- No two times that act belong to the same burst. -/
theorem acting_apart : (acting last held times).Pairwise fun a b => last ≤ apart a b := by
  induction times generalizing held with
  | nil => exact .nil
  | cons now rest ih =>
    unfold acting
    split
    · exact .cons (fun time isIn => acting_far isIn now (List.mem_cons_self ..)) ih
    · exact ih

/-- One gets from one time to another by way of some of these, in steps of less than `last`. -/
inductive Linked (last : Time) (times : List Time) : Time → Time → Prop
  | here (time : Time) : Linked last times time time
  | step {a b c : Time} (near : apart a b < last) (isIn : b ∈ times) (rest : Linked last times b c) :
    Linked last times a c

theorem Linked.mono {some all : List Time} (part : ∀ time ∈ some, time ∈ all) {a b : Time}
    (linked : Linked last some a b) : Linked last all a b := by
  induction linked with
  | here => exact .here _
  | step near isIn _ ih => exact .step near (part _ isIn) ih

/-- Each time belongs to the burst of one that acts. -/
theorem acting_linked {acted : List Time}
    (before : ∀ time ∈ held, ∃ first ∈ acted, Linked last held time first) :
    ∀ time ∈ times ++ held, ∃ first ∈ acting last held times ++ acted, Linked last (times ++ held) time first := by
  induction times generalizing held acted with
  | nil => exact before
  | cons now rest ih =>
    -- The next one acts, or is close to one that has been judged before.
    have next {acted' : List Time} (all : ∀ first ∈ acted, first ∈ acted')
        (own : ∃ first ∈ acted', Linked last (now :: held) now first) :
        ∀ time ∈ now :: held, ∃ first ∈ acted', Linked last (now :: held) time first := by
      intro time isIn
      cases List.mem_cons.1 isIn with
      | inl is => rw [is]; exact own
      | inr isIn =>
        have ⟨first, among, linked⟩ := before time isIn
        exact ⟨first, all first among, linked.mono fun _ => List.mem_cons_of_mem _⟩
    have order {some items : List Time} (time : Time) :
        time ∈ some ++ now :: items ↔ time ∈ now :: some ++ items := by simp [or_left_comm]
    intro time isIn
    unfold acting
    split
    · have ⟨first, among, linked⟩ := ih (held := now :: held) (acted := now :: acted)
        (next (fun _ => List.mem_cons_of_mem _) ⟨now, List.mem_cons_self .., .here _⟩) time ((order _).2 isIn)
      exact ⟨first, (order _).1 among, linked.mono fun _ => (order _).1⟩
    · next near =>
      have ⟨other, among, near⟩ : ∃ other ∈ held, apart now other < last := by
        rw [isFirst_iff] at near
        simp only [Classical.not_forall, Nat.not_le] at near
        have ⟨other, among, near⟩ := near
        exact ⟨other, among, apart_comm .. ▸ near⟩
      have ⟨first, acts, linked⟩ := before other among
      have ⟨first, among, linked⟩ := ih (held := now :: held) (acted := acted)
        (next (fun _ => id) ⟨first, acts, .step near (List.mem_cons_of_mem _ among)
          (linked.mono fun _ => List.mem_cons_of_mem _)⟩) time ((order _).2 isIn)
      exact ⟨first, among, linked.mono fun _ => (order _).1⟩

/-! ### What is forgotten -/

/-- Times that are too far back make no difference to a burst. -/
theorem isFirst_forget (far : keep + last ≤ now) :
    isFirst last (held.filter (keep ≤ ·)) now = isFirst last held now := by
  rw [Bool.eq_iff_iff, isFirst_iff, isFirst_iff]
  constructor
  · intro all other isIn
    by_cases kept : keep ≤ other
    · exact all other (List.mem_filter.2 ⟨isIn, by simpa using kept⟩)
    · unfold apart; omega
  · exact fun all other isIn => all other (List.mem_filter.1 isIn).1

/-- Nor do events that are too far back make one to a number. -/
theorem select_forget {events : List Event} {query : EventQuery} {upto : Nat} (ordered : Ordered events)
    (far : keep + query.last ≤ now) :
    select (events.dropWhile (·.time < keep)) query now upto = select events query now upto := by
  have kept : Ordered (events.dropWhile (·.time < keep)) := ordered.sublist (List.dropWhile_sublist _)
  rw [select_filter kept, select_filter ordered,
    dropWhile_sorted (ordered.imp fun ⟨time, _⟩ => by simp; omega), List.filter_filter]
  refine List.filter_congr fun one _ => ?_
  by_cases old : one.time < keep
  · have : one.time + query.last ≤ now := by omega
    simp [old, this]
  · simp [old]

/-! ### Retries -/

/-- Whether the question is put. -/
def Turn.puts (now : Time) (entry : Option Entry) : Turn → Bool
  | .ask _ => (Entry.state false now entry).1 == .unasked
  | _ => false

/-- How often a question is put in the course of all this. -/
def puts (entry : Option Entry) : List (Time × Turn) → Nat
  | [] => 0
  | (now, turn) :: rest => (if turn.puts now entry then 1 else 0) + puts (Entry.turn now entry turn) rest

/-- What can happen to a question that somebody goes on to want. -/
def Turn.isWanted : Turn → Bool
  | .cancel _ => false
  | .answer reply => reply != .unasked
  | _ => true

/-- How often it can still be put, and that this makes sense. -/
def Entry.left : Option Entry → Option Nat
  | none => some maxAttempts
  | some (.asked _ attempts) => some (maxAttempts - attempts)
  | some (.settled reply) => if reply = .unasked then none else some 0
  | some (.failed _ none) => some 0
  | some (.failed attempts (some _)) =>
    if attempts < maxAttempts then some (maxAttempts - attempts) else none

theorem left_turn {now : Time} {entry : Option Entry} {turn : Turn} {left : Nat}
    (is : Entry.left entry = some left) (wanted : turn.isWanted = true) :
    ∃ left', Entry.left (Entry.turn now entry turn) = some left' ∧
      (if turn.puts now entry then 1 else 0) + left' ≤ left := by
  cases turn with
  | cancel => exact nomatch wanted
  | answer reply =>
    have : reply ≠ .unasked := by simpa [Turn.isWanted] using wanted
    exact ⟨0, by simp [Entry.turn, Entry.left, this], by simp [Turn.puts]⟩
  | fail request passes =>
    have stays (same : Entry.turn now entry (.fail request passes) = entry) :
        ∃ left', Entry.left (Entry.turn now entry (.fail request passes)) = some left' ∧
          (if (Turn.fail request passes).puts now entry then 1 else 0) + left' ≤ left :=
      ⟨left, by rw [same]; exact is, by simp [Turn.puts]⟩
    match entry with
    | none => exact stays rfl
    | some (.settled _) => exact stays rfl
    | some (.failed ..) => exact stays rfl
    | some (.asked current attempts) =>
      by_cases own : current = request
      · simp only [Entry.left, Option.some.injEq] at is
        simp only [Entry.turn, own, ite_true, Turn.puts]
        cases again : passes && decide (attempts < maxAttempts) with
        | false => exact ⟨0, rfl, by simp⟩
        | true =>
          have : attempts < maxAttempts := by simp at again; exact again.2
          exact ⟨left, by simp [Entry.left, this, is], by simp⟩
      · exact stays (by simp [Entry.turn, own])
  | ask request =>
    match entry with
    | none => cases is; exact ⟨maxAttempts - 1, rfl, Nat.le_refl maxAttempts⟩
    | some (.asked ..) => exact ⟨left, is, by simp [Turn.puts, Entry.state]⟩
    | some (.settled reply) =>
      have : reply ≠ .unasked := fun same => by simp [Entry.left, same] at is
      refine ⟨left, ?_, by simp [Turn.puts, Entry.state, this]⟩
      cases reply <;> first | exact is | exact (this rfl).elim
    | some (.failed _ none) => exact ⟨left, is, by simp [Turn.puts, Entry.state]⟩
    | some (.failed attempts (some again)) =>
      by_cases ready : again ≤ now
      · simp only [Entry.left] at is
        split at is
        · next less =>
          cases is
          refine ⟨maxAttempts - (attempts + 1), by simp [Entry.turn, Entry.state, ready, Entry.state.unasked, Entry.left], ?_⟩
          simp [Turn.puts, Entry.state, ready, Entry.state.unasked]
          omega
        · exact nomatch is
      · exact ⟨left, by simpa [Entry.turn, Entry.state, ready] using is,
          by simp [Turn.puts, Entry.state, ready]⟩

/-- However often it fails, a question is only put so many times. -/
theorem puts_most {turns : List (Time × Turn)} (wanted : ∀ turn ∈ turns, turn.2.isWanted = true)
    {entry : Option Entry} {left : Nat} (is : Entry.left entry = some left) : puts entry turns ≤ left := by
  induction turns generalizing entry left with
  | nil => exact Nat.zero_le _
  | cons turn rest ih =>
    have ⟨left', is', less⟩ := left_turn (now := turn.1) is (wanted turn (List.mem_cons_self ..))
    have := ih (fun turn isIn => wanted turn (List.mem_cons_of_mem _ isIn)) is'
    unfold puts
    omega

end Wminspect
