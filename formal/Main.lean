import Pristine.Examples
import Lean.Data.Json

open Pristine Lean

private def eventJson : Event → Json
  | .silent => toJson ["silent"]
  | .acquired i => Json.arr #["acquired", toJson i]
  | .moved i => Json.arr #["moved", toJson i]
  | .released i c => Json.arr #["released", toJson i, toJson (cleanup c)]
  | .invoked e => Json.arr #["invoked", toJson (effect e)]
where
  cleanup : Cleanup → String
    | .pure => "pure" | .reads => "reads" | .writes => "writes"
  effect : Effect → String
    | .reads => "reads" | .writes => "writes" | .yields => "yields"

def main : IO Unit := do
  for (name, p) in Examples.cases do
    let some (events, outcome) := Examples.execute 32 (initial p)
      | throw (IO.userError s!"{name} failed to reach an exit")
    IO.println (Json.mkObj [("case", toJson name), ("events", toJson (events.map eventJson)),
      ("panics", toJson outcome.causes)]).compress
