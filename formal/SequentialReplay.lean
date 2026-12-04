import Pristine.Examples
import Lean.Data.Json

open Pristine Lean

private def decAllowed (b : Budget) (e : Effect) : Decidable (allowed b e) := by
  unfold allowed
  infer_instance

private def decSafe (b : Budget) (c : Cleanup) : Decidable (c.safe b) :=
  match c with
  | .pure => isTrue trivial
  | .reads => decAllowed b .reads
  | .writes => decAllowed b .writes

/-- Decide the existing kernel proposition, including both branch continuations. -/
private def decCheck (b : Budget) (c : Code) (slot : Bool) : Decidable (check b c slot) :=
  match c with
  | .ret => inferInstanceAs (Decidable (slot = false))
  | .panic _ => isTrue trivial
  | .branch _ y n =>
    letI := decCheck b y slot
    letI := decCheck b n slot
    inferInstanceAs (Decidable (check b y slot ∧ check b n slot))
  | .call e k =>
    letI := decAllowed b e
    letI := decCheck b k slot
    inferInstanceAs (Decidable (allowed b e ∧ check b k slot))
  | .acquire c _ k =>
    letI := decSafe b c
    letI := decCheck b k true
    inferInstanceAs (Decidable (slot = false ∧ c.safe b ∧ check b k true))
  | .own k | .dispose k =>
    letI := decCheck b k false
    inferInstanceAs (Decidable (slot = true ∧ check b k false))

private def effect : Json → Except String Effect
  | "reads" => pure .reads
  | "writes" => pure .writes
  | "yields" => pure .yields
  | _ => throw "unknown effect"

private partial def integer (j : Json) : Except String (Pristine.Expr .int) := do
  match (← j.getArr?).toList with
  | ["int", n] => return .int (← fromJson? n)
  | ["add", x, y] => return .add (← integer x) (← integer y)
  | _ => throw "invalid integer expression"

private def boolean (j : Json) : Except String (Pristine.Expr .bool) := do
  match (← j.getArr?).toList with
  | ["bool", x] => return .bool (← x.getBool?)
  | ["eq", x, y] => return .eqInt (← integer x) (← integer y)
  | _ => throw "invalid Boolean expression"

private partial def code (j : Json) : Except String Code := do
  match (← j.getArr?).toList with
  | ["ret"] => return .ret
  | ["panic", x] => return .panic (← x.getStr?)
  | ["branch", x, y, n] => return .branch (← boolean x) (← code y) (← code n)
  | ["call", e, k] => return .call (← effect e) (← code k)
  | ["acquire", c, fault, k] =>
    let cleanup : Cleanup ← match c with
      | "pure" => pure .pure
      | "reads" => pure .reads
      | "writes" => pure .writes
      | _ => throw "unknown cleanup class"
    return .acquire cleanup (← fromJson? fault) (← code k)
  | ["own", k] => return .own (← code k)
  | ["dispose", k] => return .dispose (← code k)
  | _ => throw "invalid instruction"

private def replay (source : String) : Except String Json := do
  let j ← Json.parse source
  unless (← j.getObjValAs? Nat "version") == 1 do throw "unknown version"
  let effects ← j.getObjVal? "effects"
  unless effects == (← j.getObjVal? "authority") do throw "separate authority unsupported"
  let es ← (← effects.getArr?).toList.mapM effect
  let ctx : Context ← match ← j.getObjVal? "context" with
    | "serial" => pure .serial
    | "no_yield" | "frame" => pure .noYield
    | _ => throw "unknown context"
  let p ← code (← j.getObjVal? "code")
  let b := Budget.mk es ctx
  letI := decCheck b p false
  if decide (check b p false) then do
    let some (events, o) := Examples.execute (3 * source.length + 4) (initial p)
      | throw "checked execution failed to finish"
    let acquired := events.filterMap fun | .acquired i => some i | _ => none
    let released := events.filterMap fun | .released i _ => some i | _ => none
    return Json.mkObj [("status", "checked"), ("disposition", if o.causes.isEmpty then "return" else "panic"),
      ("panics", toJson o.causes), ("acquired", toJson acquired), ("released", toJson released)]
  else
    return Json.mkObj [("status", "rejected"), ("disposition", "unexecuted")]

def main : IO Unit := do
  let input ← (← IO.getStdin).readToEnd
  IO.println (← IO.ofExcept (replay input)).compress
