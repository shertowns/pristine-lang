import Pristine.Kernel

namespace Pristine

private theorem next_or_done (b : Budget) (s : State) (h : WellTyped b s) :
    (∃ o, s.control = .done o) ∨ ∃ e t, step s = some (e,t) ∧
      WellTyped b t ∧ e.safe b ∧ Balance s e t := by
  obtain ⟨ctl, n⟩ := s
  cases ctl with
  | done o => exact Or.inl ⟨o, rfl⟩
  | drain o pending =>
    right
    cases pending <;> refine ⟨_, _, rfl, ?_⟩ <;>
      simp_all [WellTyped, Ready, Event.safe, Balance, Event.births, Event.deaths, Control.live]
  | run c f =>
    right
    cases c <;> cases f <;> try (simp [WellTyped, check, Frame.bound] at h; done)
    all_goals refine ⟨_, _, rfl, ?_⟩
    case' branch.scope test yes no owned =>
      cases hx : test.eval
      case' ok v => cases v
    case' branch.local test yes no token owned =>
      cases hx : test.eval
      case' ok v => cases v
    case' dispose.local k t ts => cases hf : t.fault
    all_goals simp_all [WellTyped, check, Frame.bound, Ready, Event.safe, Balance,
        Event.births, Event.deaths, Control.live, Frame.tokens, resumeDispose]

theorem progress (h : WellTyped b s) :
    (∃ o, s.control = .done o) ∨ ∃ e t, step s = some (e,t) := by
  rcases next_or_done b s h with done | ⟨e,t,hs,_⟩
  · exact Or.inl done
  · exact Or.inr ⟨e,t,hs⟩

private theorem step_spec (h : WellTyped b s) (hs : step s = some (e,t)) :
    WellTyped b t ∧ e.safe b ∧ Balance s e t := by
  rcases next_or_done b s h with ⟨o, ho⟩ | ⟨e', t', ht, rest⟩
  · simp [step, ho] at hs
  · rw [hs] at ht
    cases ht
    exact rest

theorem preservation (h : WellTyped b s) (hs : step s = some (e,t)) : WellTyped b t :=
  (step_spec h hs).1

/-- Chronological, finite execution prefixes, including unfinished unwinds. -/
inductive Steps : State → List Event → State → Prop
  | nil : Steps s [] s
  | cons : step s = some (e,t) → Steps t es u → Steps s (e :: es) u

theorem effect_context_soundness (h : WellTyped b s) (run : Steps s es t) :
    ∀ e ∈ es, e.safe b := by
  induction run with
  | nil => simp
  | cons hs _ ih =>
    obtain ⟨ht, he, _⟩ := step_spec h hs
    simpa using And.intro he (ih ht)

/-- Every allocated ID appears exactly once, in the chronological release
    history or in one of the currently held slots. -/
def Ledger (s : State) (released : List Nat) : Prop :=
  (released ++ s.control.live).Perm (List.range s.fresh)

private theorem ledger_step (h : Ledger s past) (bal : Balance s e t) :
    Ledger t (past ++ e.deaths) := by
  obtain ⟨hl, hb, hn⟩ := bal
  unfold Ledger at *
  cases e <;> simp [Event.births, Event.deaths] at *
  case acquired id =>
    subst id
    rw [← hl, hn, List.range_succ]
    exact List.perm_middle.trans ((h.cons _).trans (List.perm_append_comm (l₁ := [s.fresh])))
  all_goals simpa [List.append_assoc, ← hl, hn] using h

private theorem ledger_steps (run : Steps s es t) (h : WellTyped b s) (inv : Ledger s past) :
    Ledger t (past ++ es.flatMap Event.deaths) := by
  induction run generalizing past with
  | nil => simpa using inv
  | cons hs _ ih =>
    obtain ⟨ht, _, bal⟩ := step_spec h hs
    simpa [List.append_assoc] using ih ht (ledger_step inv bal)

theorem conservation (hc : check b p false) (run : Steps (initial p) es t) :
    Ledger t (es.flatMap Event.deaths) := by
  have ht : WellTyped b (initial p) := ⟨hc, by simp [Ready, Frame.tokens]⟩
  have inv : Ledger (initial p) [] := List.Perm.refl []
  simpa using ledger_steps run ht inv

theorem prefix_resource_safety (hc : check b p false) (run : Steps (initial p) es t) :
    ((es.flatMap Event.deaths) ++ t.control.live).Nodup :=
  (conservation hc run).nodup_iff.mpr List.nodup_range

/-- A drain of k pending tokens takes exactly k release steps and one exit.
    Cleanup panics accumulate without truncating the tail. -/
theorem scope_exit (ts : List Token) (o : Outcome) (n : Nat) :
    Steps ⟨.drain o ts, n⟩
      (ts.map (fun t => Event.released t.id t.cleanup) ++ [.silent])
      ⟨.done (ts.foldl Outcome.cleanup o), n⟩ := by
  induction ts generalizing o with
  | nil => exact .cons rfl .nil
  | cons t ts ih => exact .cons rfl (ih (o.cleanup t))

private theorem finished_unique (first : Steps s xs t) (last : t.control = .done o)
    (second : Steps s ys u) (last' : u.control = .done o') : xs = ys ∧ t = u := by
  induction first generalizing ys with
  | nil =>
    cases second with
    | nil => exact ⟨rfl, rfl⟩
    | cons hs _ => simp [step, last] at hs
  | cons hs _ ih =>
    cases second with
    | nil => simp [step, last'] at hs
    | cons hs' tail =>
      rw [hs] at hs'
      cases hs'
      obtain ⟨rfl, rfl⟩ := ih last tail
      exact ⟨rfl, rfl⟩

theorem exit_releases_owned (run : Steps ⟨.drain o ts, n⟩ events ⟨.done final, m⟩) :
    events = ts.map (fun t => Event.released t.id t.cleanup) ++ [.silent] ∧
    final = ts.foldl Outcome.cleanup o := by
  obtain ⟨eventsEq, stateEq⟩ := finished_unique run rfl (scope_exit ts o n) rfl
  cases stateEq
  exact ⟨eventsEq, rfl⟩

end Pristine
