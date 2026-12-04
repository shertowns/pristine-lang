import Pristine.Scheduler

namespace Pristine.Scheduler

private def pending : Child → List Token
  | .queued xs | .held xs | .draining _ xs => xs
  | .settled _ => []

private def live (c : Child) (id : Nat) := ((pending c).map Token.id).count id

def Turn.issuance : Turn → List Nat
  | .returned (some t) => [t.id]
  | _ => []

private theorem balance (h : Advance c a e d) (id : Nat) :
    live c id + (Turn.issuance a).count id = live d id + (e.deaths.count id) := by
  cases h <;> simp [live, pending, Turn.issuance, Event.deaths, List.count_cons, Nat.add_comm]

private def total : {n : Nat} → (Fin n → Nat) → Nat
  | 0, _ => 0
  | _+1, f => f 0 + total (fun i => f i.succ)

private theorem total_add (f g : Fin n → Nat) :
    total (fun i => f i + g i) = total f + total g := by
  induction n with
  | zero => rfl
  | succ n ih =>
    simp only [total, ih (fun i => f i.succ) (fun i => g i.succ)]
    omega

private theorem total_single (i : Fin n) (v : Nat) :
    total (fun j => if j = i then v else 0) = v := by
  induction n with
  | zero => exact i.elim0
  | succ n ih =>
    refine Fin.cases ?_ (fun j => ?_) i
    · have zero (m : Nat) : total (fun _ : Fin m => 0) = 0 := by
        induction m <;> simp_all [total]
      simp [total, Fin.succ_ne_zero, zero]
    · simp [total, Ne.symm (Fin.succ_ne_zero j), ih]

def Scope.heldCount (s : Scope n) (id : Nat) := total (fun i => live (s.child i) id)

def Choice.issued : Choice n → List Nat
  | .child _ a _ => Turn.issuance a
  | _ => []

def Choice.releases : Choice n → List Nat
  | .child _ _ e => e.deaths
  | _ => []

theorem scope_balance {s d : Scope n} (h : Step s a d) (id : Nat) :
    s.heldCount id + (Choice.issued a).count id = d.heldCount id + (Choice.releases a).count id := by
  cases h with
  | idle | publish => rfl
  | @child turn e dst _ i _ adv =>
    let delta (v : Nat) := fun j : Fin n => if j = i then v else 0
    have eq : (fun j => live (s.child j) id + delta ((Turn.issuance turn).count id) j) =
        (fun j => live (if j = i then dst else s.child j) id + delta (e.deaths.count id) j) := by
      funext j
      by_cases hj : j = i
      · subst j; simpa [delta] using balance adv id
      · simp [delta, hj]
    have sums := congrArg total eq
    simpa only [total_add, delta, total_single, Scope.heldCount, Choice.issued, Choice.releases] using sums

/-- History includes every engine return since close, even after its child settles. -/
def history (x : Execution n) (observe : Choice n → List Nat) : Nat → List Nat
  | 0 => []
  | k+1 => history x observe k ++ observe (x.choice k)

theorem history_balance (x : Execution n) (k id : Nat) :
    (x.state 0).heldCount id + (history x Choice.issued k).count id =
    (x.state k).heldCount id + (history x Choice.releases k).count id := by
  induction k with
  | zero => rfl
  | succ k ih =>
    have h := scope_balance (x.valid k) id
    simp only [history, List.count_append]
    omega

def InitialDisjoint (x : Execution n) := ∀ id, (x.state 0).heldCount id ≤ 1

/-- A host-issued ID is absent from both the entire initial scope inventory
    and all earlier host issuances. No fairness is required for safety. -/
def UniqueIssuance (x : Execution n) := ∀ k id, id ∈ Choice.issued (x.choice k) →
    (x.state 0).heldCount id = 0 ∧ id ∉ history x Choice.issued k

theorem scope_at_most_once (x : Execution n) (initial : InitialDisjoint x) (host : UniqueIssuance x)
    (k id : Nat) : (x.state k).heldCount id + (history x Choice.releases k).count id ≤ 1 := by
  rw [← history_balance]
  induction k with
  | zero => simpa [history] using initial id
  | succ k ih =>
    let a := x.choice k
    by_cases mem : id ∈ Choice.issued a
    · obtain ⟨zero, fresh⟩ := host k id mem
      have singleton (c : Choice n) : (Choice.issued c).count id ≤ 1 := by
        cases c with
        | child i t e =>
          cases t with
          | returned late => cases late <;> simp [Choice.issued, Turn.issuance, List.count_cons] <;> split <;> decide
          | _ => simp [Choice.issued, Turn.issuance]
        | _ => simp [Choice.issued]
      simpa [history, zero, List.count_eq_zero.mpr fresh] using singleton a
    · simpa [history, List.count_eq_zero.mpr mem, a] using ih

end Pristine.Scheduler
