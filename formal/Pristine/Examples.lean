import Pristine.Proofs

namespace Pristine.Examples

def sync : Code := .acquire .pure none (.own .ret)
def passToken : Code := .acquire .pure none (.dispose .ret)

def exceptional : Code :=
  .acquire .pure none <| .own <|
  .acquire .pure (some "101 == 102") <| .own <|
  .acquire .pure (some "101 == 102") <| .own <|
  .branch (.eqInt (.int 201) (.int 202)) .ret (.panic "201 == 202")

def overflow : Code :=
  .acquire .writes none <|
  .branch (.eqInt (.add (.int 9007199254740991) (.int 1)) (.int 0))
    (.dispose .ret) (.dispose .ret)

def normalCleanupPanic : Code :=
  .acquire .reads (some "older") <| .own <|
  .acquire .writes (some "newer") <| .own .ret

def calls : Code :=
  .branch (.eqInt (.add (.int 20) (.int 22)) (.int 42))
    (.call .reads (.call .writes .ret)) (.panic "wrong branch")

def pureBudget : Budget := ⟨[], .noYield⟩
def rw : Budget := ⟨[.reads, .writes], .noYield⟩

example : check rw exceptional false := by simp [exceptional, check, Cleanup.safe]
example : check rw overflow false := by simp [overflow, check, Cleanup.safe, allowed, rw]
example : check rw normalCleanupPanic false := by simp [normalCleanupPanic, check, Cleanup.safe, allowed, rw]
example : check rw calls false := by simp [calls, check, allowed, rw]
example : ¬ check pureBudget overflow false := by
  simp [overflow, check, Cleanup.safe, allowed, pureBudget]
example : ¬ check ⟨[.yields], .noYield⟩ (.call .yields .ret) false := by simp [check, allowed]
example : check ⟨[.yields], .serial⟩ (.call .yields .ret) false := by simp [check, allowed]
example : ¬ check rw (.acquire .pure none .ret) false := by simp [check]
example : ¬ check rw (.acquire .pure none (.own (.dispose .ret))) false := by simp [check]

/-- Test driver. Exhaustion and a blocked instruction both fail the test. -/
def execute : Nat → State → Option (List Event × Outcome)
  | 0, _ => none
  | fuel + 1, s => do
    match s.control with
    | .done o => return ([], o)
    | _ =>
      let (e, t) ← step s
      let (events, o) ← execute fuel t
      return (e :: events, o)

def cases : List (String × Code) :=
  [("sync", sync), ("pass_token", passToken), ("exceptional", exceptional),
   ("overflow", overflow), ("normal_cleanup_panic", normalCleanupPanic), ("calls", calls)]

end Pristine.Examples
