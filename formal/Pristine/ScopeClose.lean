import Pristine.SchedulerLiveness

namespace Pristine.Scheduler

/-- Elapsed turns since child publication. The publication turn itself only
    opens the parent drain, even when the parent stack is empty. -/
def parentAge (x : Execution n) : Nat → Option Nat
  | 0 => none
  | k+1 => match parentAge x k with
    | some age => some (age+1)
    | none => if x.choice k = .publish then some 0 else none

private theorem published (x : Execution n) (start : (x.state 0).complete = false)
    (k : Nat) (done_ : (x.state k).complete = true) :
    ∃ b, x.choice b = .publish ∧ parentAge x (b+1) = some 0 := by
  induction k with
  | zero => simp [start] at done_
  | succ k ih =>
    by_cases prior : (x.state k).complete = true
    · exact ih prior
    · have hp : x.choice k = .publish := by
        have v := x.valid k
        generalize x.state k = s, x.state (k+1) = d, x.choice k = a at *
        cases v <;> simp_all
      have waiting (j) (h : (x.state j).complete = false) : parentAge x j = none := by
        induction j with
        | zero => rfl
        | succ j ih =>
          have v := x.valid j
          have prev : (x.state j).complete = false ∧ x.choice j ≠ .publish := by
            generalize x.state j = s, x.state (j+1) = d, x.choice j = a at *
            cases v <;> simp_all
          simp [parentAge, ih prev.1, prev.2]
      exact ⟨k,hp,by simp [parentAge,waiting k (by simpa using prior),hp]⟩

theorem parentAge_after (x : Execution n) (base : parentAge x k = some 0) (d : Nat) :
    parentAge x (k+d) = some d := by
  induction d with
  | zero => exact base
  | succ d ih => rw [Nat.add_succ, parentAge, ih]

/-- A service pulse means the current masked callback returned or faulted,
    or the closer ran its final bookkeeping. Time starts at publication. -/
def serviceCount (pulse : Nat → Bool) : Nat → Nat
  | 0 => 0
  | k+1 => serviceCount pulse k + (if pulse k then 1 else 0)

def FairParent (ts : List Token) (pulse : Nat → Bool) :=
  ∀ k, serviceCount pulse k < ts.length + 1 → ∃ j ≥ k, pulse j = true

private theorem enough (fair : FairParent ts pulse) (m : Nat) (bound : m ≤ ts.length+1) : ∃ k, m ≤ serviceCount pulse k := by
  induction m with
  | zero => exact ⟨0,Nat.zero_le _⟩
  | succ m ih =>
    obtain ⟨k,h⟩ := ih (by omega)
    by_cases serviced : m+1 ≤ serviceCount pulse k
    · exact ⟨k,serviced⟩
    obtain ⟨j,hj,on⟩ := fair k (by omega)
    have mono : serviceCount pulse k ≤ serviceCount pulse j := by
      clear on
      induction hj with
      | refl => exact Nat.le_refl _
      | step _ ih => exact Nat.le_trans ih (Nat.le_add_right ..)
    exact ⟨j+1,by simp [serviceCount,on]; omega⟩

/-- A pulse takes precisely one sequential kernel step. A terminal state
    retains its result and emits no further events. -/
def runParent (s : State) : Nat → List Event × State
  | 0 => ([],s)
  | fuel+1 => match step s with
    | none => ([],s)
    | some (e,t) =>
      let (es,u) := runParent t fuel
      (e :: es,u)

private theorem replay (run : Steps s es t) (terminal : step t = none)
    (fuel : Nat) (h : es.length ≤ fuel) : runParent s fuel = (es,t) := by
  induction run generalizing fuel with
  | nil => cases fuel <;> simp [runParent,terminal]
  | cons hs _ ih =>
    cases fuel with
    | zero => simp at h
    | succ fuel => simp [runParent,hs,ih terminal fuel (by simpa using h)]

/-- Before the barrier the parent has no observations. After it, this is the
    actual release history and state for the supplied callback schedule. -/
def closeAt (x : Execution n) (o : Outcome) (ts : List Token) (pulse : Nat → Bool) (k : Nat) :=
  (parentAge x k).map fun age => runParent ⟨.drain o ts,0⟩ (serviceCount pulse age)

/-- Observe the closer's return or its primary panic and ordered attachments. -/
def closeResult : Outcome → Except (String × List String) Unit
  | ⟨[]⟩ => .ok ()
  | ⟨primary :: attached⟩ => .error (primary, attached)

theorem drain_causes (ts : List Token) (o : Outcome) :
    (ts.foldl Outcome.cleanup o).causes = o.causes ++ ts.filterMap Token.fault := by
  induction ts generalizing o with
  | nil => simp
  | cons t ts ih =>
    cases h : t.fault <;> simp [List.foldl,ih,Outcome.cleanup,List.filterMap,h,List.append_assoc]

theorem final_close_completes (x : Execution n) (start : (x.state 0).complete = false)
    (fair : FairDispatch x) (host : EngineReturns x) (child : FiniteCleanup x)
    (o : Outcome) (ts : List Token) (parent : FairParent ts pulse) :
    ∃ b d, x.choice b = .publish ∧ (∀ i, Finished ((x.state b).child i)) ∧
      closeAt x o ts pulse (b+1) = some ([],⟨.drain o ts,0⟩) ∧
      closeAt x o ts pulse (b+1+d) = some
        (ts.map (fun t => Event.released t.id t.cleanup) ++ [.silent],
         ⟨.done (ts.foldl Outcome.cleanup o),0⟩) := by
  obtain ⟨k,hk⟩ := scope_completes x fair host child
  obtain ⟨b,hb,base⟩ := published x start k hk
  have v := x.valid b
  rw [hb] at v
  obtain ⟨d,hd⟩ := enough parent (ts.length+1) (Nat.le_refl _)
  refine ⟨b,d,hb,publication_safe v,by simp [closeAt,base,serviceCount,runParent],?_⟩
  simp [closeAt,parentAge_after x base d,replay (scope_exit ts o 0) rfl _ (by simpa using hd)]

end Pristine.Scheduler
