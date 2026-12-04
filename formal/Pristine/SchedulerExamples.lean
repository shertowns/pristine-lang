import Pristine.SchedulerLiveness
import Pristine.SchedulerOwnership

namespace Pristine.Scheduler.Examples

/-- The sealed one-child scope from the heldEngine fixture, extended by idle
    turns when its host permanently withholds release(). -/
def blocked : Execution 1 where
  state := fun _ => close (fun _ => .engine [])
  choice := fun _ => .idle
  valid := fun _ => .idle

theorem blocked_engine :
    FairDispatch blocked ∧ FiniteCleanup blocked ∧ ¬ EngineReturns blocked ∧
    ∀ k, (blocked.state k).complete = false := by
  refine ⟨⟨?_,?_⟩, ?_, ?_, fun _ => rfl⟩
  · intro i k xs h
    cases h k (Nat.le_refl k)
  · intro k h
    obtain ⟨_,bad⟩ := (h k (Nat.le_refl k)).2 0
    cases bad
  · intro i k o xs h
    cases h k (Nat.le_refl k)
  · intro h
    obtain ⟨_,_,_,_,bad⟩ := h 0 0 [] (fun _ _ => rfl)
    cases bad

/-- Same observable unwind order as fixtures/tasks/schedules.luau:
    lease disposed, inner, outer, work.drop. -/
theorem held_engine_schedule (lease inner outer drop : Token)
    (fresh : lease.id ∉ [inner.id, outer.id, drop.id]) :
    Trace (cancel (.engine [inner,outer,drop]))
      [.silent, .released lease.id lease.cleanup, .released inner.id inner.cleanup,
       .released outer.id outer.cleanup, .released drop.id drop.cleanup, .silent]
      (.settled ([lease,inner,outer,drop].foldl Outcome.cleanup ⟨[]⟩)) :=
  .cons (.owned fresh) (.cons .release (.cons .release (.cons .release (.cons .release (.cons .settle .nil)))))

/-- Two distinct children with empty stacks can each legally accept and release
    the same raw host ID. Local freshness alone cannot ensure global uniqueness. -/
theorem duplicate_host_id (t : Token) :
    ∃ s₁ s₂ s₃ s₄ : Scope 2,
      Step (close (fun _ => .engine [])) (.child 0 (.returned (some t)) .silent) s₁ ∧
      Step s₁ (.child 0 .cleanup (.released t.id t.cleanup)) s₂ ∧
      Step s₂ (.child 1 (.returned (some t)) .silent) s₃ ∧
      Step s₃ (.child 1 .cleanup (.released t.id t.cleanup)) s₄ :=
  ⟨_,_,_,_, .child rfl (.owned (by simp)), .child rfl .release,
    .child rfl (.owned (by simp)), .child rfl .release⟩

end Pristine.Scheduler.Examples
