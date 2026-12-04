import Pristine.ScopeClose
import Pristine.SchedulerOwnership

namespace Pristine.Scheduler

/-- All releases since the close snapshot through turn count k. -/
def closeReleases (x : Execution n) (o : Outcome) (ts : List Token) (pulse : Nat → Bool) (k : Nat) :=
  history x Choice.releases k ++
    match closeAt x o ts pulse k with
    | none => []
    | some (es, _) => es.flatMap Event.deaths

private theorem parent_releases (fuel : Nat) (o : Outcome) (ts : List Token) :
    (runParent ⟨.drain o ts, 0⟩ fuel).1.flatMap Event.deaths = (ts.map Token.id).take fuel := by
  induction fuel generalizing o ts with
  | zero => rfl
  | succ fuel ih =>
    cases ts with
    | nil => cases fuel <;> rfl
    | cons t ts =>
      simpa [runParent, step, Event.deaths] using congrArg (t.id :: ·) (ih (o.cleanup t) ts)

/-- The initial child and parent inventories jointly own each ID at most once.
    Host returns must also be fresh against the parent inventory. -/
theorem close_releases_nodup (x : Execution n) (o : Outcome) (ts : List Token)
    (pulse : Nat → Bool)
    (initial : ∀ id, (x.state 0).heldCount id + (ts.map Token.id).count id ≤ 1)
    (host : UniqueIssuance x)
    (freshParent : ∀ j id, id ∈ Choice.issued (x.choice j) → id ∉ ts.map Token.id)
    (k : Nat) : (closeReleases x o ts pulse k).Nodup := by
  apply List.nodup_iff_count.mpr
  intro id
  have inv := initial id
  have child := scope_at_most_once x (fun i => Nat.le_trans (Nat.le_add_right ..) (initial i)) host k id
  have parentBound (fuel) := (List.take_sublist (l := ts.map Token.id) fuel).count_le id
  have bound : (history x Choice.releases k).count id + (ts.map Token.id).count id ≤ 1 := by
    by_cases mem : id ∈ ts.map Token.id
    · have unissued (j) : (history x Choice.issued j).count id = 0 := by
        induction j with
        | zero => rfl
        | succ j ih =>
          have absent : id ∉ Choice.issued (x.choice j) := fun h => freshParent j id h mem
          simp [history, ih, List.count_eq_zero.mpr absent]
      have ledger := history_balance x k id
      rw [unissued] at ledger
      omega
    · rw [List.count_eq_zero.mpr mem]
      omega
  unfold closeReleases closeAt
  cases h : parentAge x k with
  | none => simpa using Nat.le_trans (Nat.le_add_right ..) bound
  | some age =>
    simp only [Option.map_some, List.count_append, parent_releases]
    have := parentBound (serviceCount pulse age)
    omega

end Pristine.Scheduler
