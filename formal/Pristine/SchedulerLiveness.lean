import Pristine.Scheduler

namespace Pristine.Scheduler

private def rank : Child → Nat
  | .settled _ => 0
  | .draining _ xs => xs.length + 1
  | .held xs => xs.length + 3
  | .queued xs => xs.length + 2

private theorem decreases (h : Advance c a e d) : rank d < rank c := by
  cases h <;> simp [rank]

variable {n : Nat} (x : Execution n)

def Selected (k : Nat) (i : Fin n) (turn : Turn) :=
  ∃ e, x.choice k = .child i turn e

/-- Weak fairness only for a continuously enabled scheduler action. -/
structure FairDispatch : Prop where
  queued : ∀ i k xs, (∀ j ≥ k, (x.state j).child i = .queued xs) →
    ∃ j ≥ k, Selected x j i .dispatch
  closer : ∀ k, (∀ j ≥ k, (x.state j).complete = false ∧ ∀ i, Finished ((x.state j).child i)) →
    ∃ j ≥ k, x.choice j = .publish

def EngineReturns := ∀ i k xs, (∀ j ≥ k, (x.state j).child i = .held xs) →
    ∃ j ≥ k, ∃ late, Selected x j i (.returned late)

/-- The finite stack is structural. Each individual callback, including
    masked abandonment, must return or fault; the final bookkeeping must run. -/
def FiniteCleanup := ∀ i k o xs, (∀ j ≥ k, (x.state j).child i = .draining o xs) →
    ∃ j ≥ k, Selected x j i .cleanup

private theorem selected_decreases (h : Selected x j i a) :
    rank ((x.state (j+1)).child i) < rank ((x.state j).child i) := by
  obtain ⟨e, he⟩ := h
  have v := x.valid j
  rw [he] at v
  generalize x.state j = s, x.state (j+1) = d at *
  cases v with
  | child _ adv => simpa using decreases adv

private theorem child_monotone (i : Fin n) (k l : Nat) (h : k ≤ l) :
    (x.state l).child i = (x.state k).child i ∨
    rank ((x.state l).child i) < rank ((x.state k).child i) := by
  induction h with
  | refl => exact Or.inl rfl
  | @step j _ ih =>
    rcases project_step (x.valid j) i with eq | ⟨_,_,_,a⟩
    · rwa [eq]
    · have lt := decreases a
      rcases ih with eq | lt'
      · exact Or.inr (eq ▸ lt)
      · exact Or.inr (Nat.lt_trans lt lt')

private theorem changes (fair : FairDispatch x) (host : EngineReturns x) (clean : FiniteCleanup x)
    (k : Nat) (i : Fin n) (active : ¬ Finished ((x.state k).child i)) :
    ∃ j ≥ k, rank ((x.state j).child i) < rank ((x.state k).child i) := by
  classical
  apply Classical.byContradiction
  intro no
  have same (j) (hj : j ≥ k) : (x.state j).child i = (x.state k).child i :=
    (child_monotone x i k j hj).resolve_right (fun lt => no ⟨j,hj,lt⟩)
  have impossible {j a} (hj : j ≥ k) (sel : Selected x j i a) : False := by
    have lt := selected_decreases x sel
    rw [same j hj, same (j+1) (by omega)] at lt
    exact Nat.lt_irrefl _ lt
  cases hc : (x.state k).child i with
  | queued xs =>
    obtain ⟨j,hj,sel⟩ := fair.queued i k xs (fun j hj => (same j hj).trans hc)
    exact impossible hj sel
  | held xs =>
    obtain ⟨j,hj,_,sel⟩ := host i k xs (fun j hj => (same j hj).trans hc)
    exact impossible hj sel
  | draining o xs =>
    obtain ⟨j,hj,sel⟩ := clean i k o xs (fun j hj => (same j hj).trans hc)
    exact impossible hj sel
  | settled o => exact active ⟨o,hc⟩

theorem child_settles (fair : FairDispatch x) (host : EngineReturns x) (clean : FiniteCleanup x)
    (i : Fin n) (k : Nat) : ∃ j ≥ k, Finished ((x.state j).child i) := by
  classical
  by_cases done : Finished ((x.state k).child i)
  · exact ⟨k, Nat.le_refl _, done⟩
  · obtain ⟨j,hj,lt⟩ := changes x fair host clean k i done
    obtain ⟨l,hl,f⟩ := child_settles fair host clean i j
    exact ⟨l,Nat.le_trans hj hl,f⟩
termination_by rank ((x.state k).child i)

theorem eventual_late_disposal (fair : FairDispatch x) (host : EngineReturns x)
    (clean : FiniteCleanup x) (i : Fin n) (k : Nat) (held : (x.state k).child i = .held xs)
    (ret : x.choice k = .child i (.returned (some t)) e) :
    ∃ len, Finished ((x.state (k+1+len)).child i) ∧
      ((eventsFor x i (k+1) len).flatMap Event.deaths).count t.id = 1 := by
  obtain ⟨j,hj,o,ho⟩ := child_settles x fair host clean i (k+1)
  obtain ⟨len,rfl⟩ := Nat.exists_eq_add_of_le hj
  exact ⟨len,⟨o,ho⟩,execution_late_disposal x i k len held ret ho⟩

private theorem finite_bound {p : Fin n → Nat → Prop}
    (stable : ∀ i k l, k ≤ l → p i k → p i l) (each : ∀ i, ∃ k, p i k) :
    ∃ k, ∀ i, p i k := by
  induction n with
  | zero => exact ⟨0, fun i => i.elim0⟩
  | succ n ih =>
    obtain ⟨a,ha⟩ := each 0
    obtain ⟨b,hb⟩ := ih (fun i => stable i.succ) (fun i => each i.succ)
    exact ⟨max a b, Fin.cases (stable 0 a _ (Nat.le_max_left ..) ha)
      (fun i => stable i.succ b _ (Nat.le_max_right ..) (hb i))⟩

theorem scope_completes (fair : FairDispatch x) (host : EngineReturns x) (clean : FiniteCleanup x) :
    ∃ k, (x.state k).complete = true := by
  classical
  have stable (i : Fin n) (k l : Nat) (le : k ≤ l) (f : Finished ((x.state k).child i)) :
      Finished ((x.state l).child i) := by
    obtain ⟨o,ho⟩ := f
    rcases child_monotone x i k l le with eq | lt
    · exact ⟨o,eq.trans ho⟩
    · simp [ho,rank] at lt
  obtain ⟨k,hk⟩ := finite_bound stable (fun i => by
    obtain ⟨j,_,h⟩ := child_settles x fair host clean i 0
    exact ⟨j,h⟩)
  apply Classical.byContradiction
  intro never
  have unfinished (j) : (x.state j).complete = false := by
    cases h : (x.state j).complete <;> simp_all
  obtain ⟨j,_,hp⟩ := fair.closer k (fun j hj => ⟨unfinished j, fun i => stable i k j hj (hk i)⟩)
  have v := x.valid j
  rw [hp] at v
  have published {s d : Scope n} (v : Step s .publish d) : d.complete = true := by cases v; rfl
  exact never ⟨j+1,published v⟩

end Pristine.Scheduler
