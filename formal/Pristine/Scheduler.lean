import Pristine.Proofs

namespace Pristine.Scheduler

/-- Child snapshot at the cooperative boundary where close seals admission.
    Lists are already in unwind order, including the final work.drop. -/
inductive Snapshot
  | ready (xs : List Token)
  | parked (xs : List Token)
  | engine (xs : List Token)
  | cleaning (o : Outcome) (xs : List Token)
  | settled (o : Outcome)

inductive Child
  | queued (xs : List Token)
  | held (xs : List Token)
  | draining (o : Outcome) (xs : List Token)
  | settled (o : Outcome)
  deriving DecidableEq

/-- The non-yielding cancellation sweep. A parked waiter disconnects and
    queues a checkpoint. Only its host can return an engine-held coroutine. -/
def cancel : Snapshot → Child
  | .ready xs | .parked xs => .queued xs
  | .engine xs => .held xs
  | .cleaning o xs => .draining o xs
  | .settled o => .settled o

inductive Turn
  | dispatch
  | returned (late : Option Token)
  | cleanup
  deriving DecidableEq

/-- A cleanup turn abstracts the return (or captured fault) of one masked
    callback. Empty drains publish on the logical owner,
    with a separate silent step for the sequential kernel's exit. -/
inductive Advance : Child → Turn → Event → Child → Prop
  | checkpoint : Advance (.queued xs) .dispatch .silent (.draining ⟨[]⟩ xs)
  | plain : Advance (.held xs) (.returned none) .silent (.draining ⟨[]⟩ xs)
  | owned (fresh : t.id ∉ xs.map Token.id) :
      Advance (.held xs) (.returned (some t)) .silent (.draining ⟨[]⟩ (t :: xs))
  | release : Advance (.draining o (t :: xs)) .cleanup (.released t.id t.cleanup)
      (.draining (o.cleanup t) xs)
  | settle : Advance (.draining o []) .cleanup .silent (.settled o)

theorem engine_exclusive (h : Advance (.held xs) a e next) :
    ∃ late, a = .returned late ∧ next = .draining ⟨[]⟩ (late.toList ++ xs) := by
  cases h <;> exact ⟨_, rfl, rfl⟩

theorem no_user_effect (h : Advance c a e d) : ∀ eff, e ≠ .invoked eff := by
  cases h <;> simp

/-- Non-idle projection onto one child, including steps interleaved globally. -/
inductive Trace : Child → List Event → Child → Prop
  | nil : Trace c [] c
  | cons : Advance c a e d → Trace d es f → Trace c (e :: es) f

private theorem settled_trace (h : Trace (.settled o) es f) : es = [] ∧ f = .settled o := by
  cases h with
  | nil => exact ⟨rfl,rfl⟩
  | cons a _ => cases a

theorem drain_refines (h : Trace (.draining o xs) es (.settled final)) :
    Steps ⟨.drain o xs, 0⟩ es ⟨.done final, 0⟩ := by
  induction xs generalizing o es with
  | nil =>
    cases h with
    | cons a tail =>
      cases a
      obtain ⟨rfl, eq⟩ := settled_trace tail
      cases eq
      exact .cons rfl .nil
  | cons t ts ih =>
    cases h with
    | cons a tail =>
      cases a
      exact .cons rfl (ih tail)

theorem late_disposed_once (returned : Advance (.held xs) (.returned (some t)) e d)
    (tail : Trace d es (.settled final)) :
    (es.flatMap Event.deaths).count t.id = 1 ∧
    es = .released t.id t.cleanup :: (xs.map (fun x => .released x.id x.cleanup) ++ [.silent]) := by
  cases returned with
  | owned fresh =>
    obtain ⟨rfl, _⟩ := exit_releases_owned (drain_refines tail)
    have deaths (ys : List Token) : (ys.map (fun x => Event.released x.id x.cleanup)).flatMap Event.deaths =
        ys.map Token.id := by induction ys <;> simp_all [Event.deaths]
    simp [deaths, List.count_eq_zero.mpr fresh, Event.deaths]

inductive Choice (n : Nat)
  | idle
  | child (i : Fin n) (turn : Turn) (event : Event)
  | publish
  deriving DecidableEq

structure Scope (n : Nat) where
  child : Fin n → Child
  complete : Bool

def close (s : Fin n → Snapshot) : Scope n := ⟨fun i => cancel (s i), false⟩

def Finished (c : Child) := ∃ o, c = .settled o

inductive Step {n : Nat} : Scope n → Choice n → Scope n → Prop
  | idle : Step s .idle s
  | child (open_ : s.complete = false) (h : Advance (s.child i) a e d) :
      Step s (.child i a e) ⟨fun j => if j = i then d else s.child j, false⟩
  | publish {s : Scope n} (open_ : s.complete = false) (all : ∀ i, Finished (s.child i)) :
      Step s .publish ⟨s.child, true⟩

structure Execution (n : Nat) where
  state : Nat → Scope n
  choice : Nat → Choice n
  valid : ∀ k, Step (state k) (choice k) (state (k+1))

theorem publication_safe {s d : Scope n} (h : Step s .publish d) : ∀ i, Finished (s.child i) := by
  cases h; assumption

theorem project_step {s d : Scope n} (h : Step s a d) (i : Fin n) :
    (d.child i = s.child i) ∨ ∃ turn e, a = .child i turn e ∧
      Advance (s.child i) turn e (d.child i) := by
  cases h with
  | idle | publish => exact Or.inl rfl
  | @child _ _ _ _ j _ adv =>
    by_cases hij : i = j
    · subst j; exact Or.inr ⟨_,_,rfl,by simpa using adv⟩
    · exact Or.inl (if_neg hij)

theorem completed_children (x : Execution n) (start : (x.state 0).complete = false)
    (k : Nat) (complete : (x.state k).complete = true) : ∀ i, Finished ((x.state k).child i) := by
  induction k with
  | zero => simp [start] at complete
  | succ k ih =>
    have v := x.valid k
    generalize x.state k = s, x.state (k+1) = d, x.choice k = a at *
    cases v with
    | idle => exact ih complete
    | child => contradiction
    | publish _ all => exact all

/-- Erase idle, closer and sibling actions from a finite global interval. -/
def eventsFor (x : Execution n) (i : Fin n) (k : Nat) : Nat → List Event
  | 0 => []
  | len+1 =>
    let tail := eventsFor x i (k+1) len
    match x.choice k with
    | .child j _ e => if i = j then e :: tail else tail
    | _ => tail

theorem execution_trace (x : Execution n) (i : Fin n) (k len : Nat) :
    Trace ((x.state k).child i) (eventsFor x i k len) ((x.state (k+len)).child i) := by
  induction len generalizing k with
  | zero => exact .nil
  | succ len ih =>
    have tail := ih (k+1)
    rw [show k+1+len = k+(len+1) by omega] at tail
    simp only [eventsFor]
    generalize hs : x.state k = s, hd : x.state (k+1) = d,
      ha : x.choice k = a at *
    have v := x.valid k
    rw [hs,hd,ha] at v
    cases v with
    | idle | publish => exact tail
    | @child turn e dst _ j _ adv =>
      by_cases eq : i = j
      · subst j
        simp at tail ⊢
        exact .cons adv tail
      · simpa [eq] using tail

theorem execution_late_disposal (x : Execution n) (i : Fin n) (k len : Nat)
    (held : (x.state k).child i = .held xs)
    (ret : x.choice k = .child i (.returned (some t)) e)
    (done_ : (x.state (k+1+len)).child i = .settled final) :
    ((eventsFor x i (k+1) len).flatMap Event.deaths).count t.id = 1 := by
  have tail := execution_trace x i (k+1) len
  rw [done_] at tail
  have v := x.valid k
  rw [ret] at v
  generalize hs : x.state k = s, hd : x.state (k+1) = d at *
  cases v with
  | child _ adv =>
    rw [held] at adv
    simp at tail
    exact (late_disposed_once adv tail).1

end Pristine.Scheduler
