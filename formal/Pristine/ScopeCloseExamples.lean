import Pristine.ScopeCloseOwnership

namespace Pristine.Scheduler.Examples

private def lease : Token := ⟨0,.pure,none⟩
private def one (c : Child) (barrier := false) : Scope 1 := ⟨fun _ => c, barrier⟩

private theorem oneTurn (h : Advance c a e d) :
    Step (one c) (.child 0 a e) (one d) := by
  simpa [one, Subsingleton.elim (α := Fin 1) _ 0] using
    (Step.child (i := (0 : Fin 1)) (s := one c) rfl h)

/-- The host holds the last child across one idle turn. The late lease is
    disposed before child settlement and publication. -/
def lastChild : Execution 1 where
  state
    | 0 | 1 => one (.held [])
    | 2 => one (.draining ⟨[]⟩ [lease])
    | 3 => one (.draining ⟨[]⟩ [])
    | 4 => one (.settled ⟨[]⟩)
    | _+5 => one (.settled ⟨[]⟩) true
  choice
    | 1 => .child 0 (.returned (some lease)) .silent
    | 2 => .child 0 .cleanup (.released lease.id lease.cleanup)
    | 3 => .child 0 .cleanup .silent
    | 4 => .publish
    | _ => .idle
  valid
    | 0 => .idle
    | 1 => oneTurn (.owned (by simp))
    | 2 => oneTurn .release
    | 3 => oneTurn .settle
    | 4 => .publish rfl (fun _ => ⟨_,rfl⟩)
    | _+5 => .idle

private def newest (fault : Option String) : Token := ⟨2,.writes,fault⟩
private def oldest (fault : Option String) : Token := ⟨1,.reads,fault⟩

theorem last_child_then_parent (o : Outcome) (a b : Option String) :
    let ts := [newest a,oldest b]
    let atTime := closeAt lastChild o ts (fun _ => true)
    atTime 4 = none ∧ atTime 5 = some ([],⟨.drain o ts,0⟩) ∧
    atTime 6 = some ([.released 2 .writes],⟨.drain (o.cleanup (newest a)) [oldest b],0⟩) ∧
    atTime 8 = some ([.released 2 .writes,.released 1 .reads,.silent],
      ⟨.done (ts.foldl Outcome.cleanup o),0⟩) :=
  ⟨rfl,rfl,rfl,rfl⟩

theorem return_or_reraise :
    closeResult ([newest none, oldest none].foldl Outcome.cleanup ⟨[]⟩) = .ok () ∧
    closeResult ([newest "new", oldest "old"].foldl Outcome.cleanup ⟨["original"]⟩) =
      .error ("original",["new","old"]) := ⟨rfl,rfl⟩

/-- After publication the callback may remain pending forever. -/
theorem pending_parent (o : Outcome) (t : Token) (d : Nat) :
    closeAt lastChild o [t] (fun _ => false) (5+d) = some ([],⟨.drain o [t],0⟩) := by
  have age : parentAge lastChild (5+d) = some d := by
    exact parentAge_after lastChild (k := 5) rfl d
  have noService : serviceCount (fun _ => false) d = 0 := by
    clear age
    induction d with
    | zero => rfl
    | succ d ih => simp [serviceCount,ih]
  simp [closeAt,age,noService,runParent]

/-- A child owns one token at the snapshot. No host turns issue additional IDs. -/
private def initialChild : Execution 1 where
  state
    | 0 => one (.draining ⟨[]⟩ [lease])
    | 1 => one (.draining ⟨[]⟩ [])
    | 2 => one (.settled ⟨[]⟩)
    | _+3 => one (.settled ⟨[]⟩) true
  choice
    | 0 => .child 0 .cleanup (.released lease.id lease.cleanup)
    | 1 => .child 0 .cleanup .silent
    | 2 => .publish
    | _+3 => .idle
  valid
    | 0 => oneTurn .release
    | 1 => oneTurn .settle
    | 2 => .publish rfl (fun _ => ⟨_,rfl⟩)
    | _+3 => .idle

theorem disjoint_close_releases :
    let releases := closeReleases initialChild ⟨[]⟩ [oldest none] (fun _ => true)
    releases 3 = [0] ∧ releases 4 = [0,1] ∧ (releases 4).Nodup := by decide

theorem duplicate_initial_close_id :
    let ids := closeReleases initialChild ⟨[]⟩ [lease] (fun _ => true) 4
    ids = [0,0] ∧ ¬ ids.Nodup := by decide

end Pristine.Scheduler.Examples
