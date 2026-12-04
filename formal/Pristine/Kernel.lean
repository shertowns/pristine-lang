import Std

namespace Pristine

inductive Ty | int | bool
abbrev Value : Ty → Type
  | .int => Int
  | .bool => Bool

inductive Expr : Ty → Type
  | int (n : Int) : Expr .int
  | bool (b : Bool) : Expr .bool
  | add : Expr .int → Expr .int → Expr .int
  | eqInt : Expr .int → Expr .int → Expr .bool

def checked (n : Int) : Except String Int :=
  if n.natAbs ≤ 9007199254740991 then .ok n else .error "overflow"

def Expr.eval : Expr t → Except String (Value t)
  | .int n => checked n
  | .bool b => .ok b
  | .add a b => do checked ((← a.eval) + (← b.eval))
  | .eqInt a b => do return (← a.eval) == (← b.eval)

inductive Effect | reads | writes | yields deriving DecidableEq, Repr
inductive Context | serial | noYield deriving DecidableEq, Repr
structure Budget where
  effects : List Effect
  context : Context

def allowed (b : Budget) (e : Effect) : Prop :=
  e ∈ b.effects ∧ (e = .yields → b.context = .serial)

inductive Cleanup | pure | reads | writes deriving Repr, DecidableEq

def Cleanup.safe (b : Budget) : Cleanup → Prop
  | .pure => True
  | .reads => allowed b .reads
  | .writes => allowed b .writes

inductive Code
  | ret
  | panic (cause : String)
  | branch (test : Expr .bool) (yes no : Code)
  | call (effect : Effect) (next : Code)
  | acquire (cleanup : Cleanup) (fault : Option String) (next : Code)
  | own (next : Code)
  | dispose (next : Code)

structure Token where
  id : Nat
  cleanup : Cleanup
  fault : Option String
  deriving Repr, DecidableEq

/-- At most one temporary binding, plus one plain Scope, newest handoff first. -/
inductive Frame
  | scope (owned : List Token)
  | local (binding : Token) (owned : List Token)
  deriving Repr

def Frame.tokens : Frame → List Token
  | .scope ts => ts
  | .local t ts => t :: ts

def Frame.bound : Frame → Bool
  | .scope _ => false
  | .local _ _ => true

structure Outcome where
  /-- Primary panic, then attached cleanup panics in encounter order. -/
  causes : List String
  deriving Repr, DecidableEq

def Outcome.cleanup (o : Outcome) (t : Token) : Outcome :=
  ⟨o.causes ++ t.fault.toList⟩

inductive Control
  | run (code : Code) (frame : Frame)
  | drain (result : Outcome) (pending : List Token)
  | done (result : Outcome)

structure State where
  control : Control
  fresh : Nat

inductive Event
  | silent
  | invoked (effect : Effect)
  | acquired (id : Nat)
  | moved (id : Nat)
  | released (id : Nat) (cleanup : Cleanup)
  deriving DecidableEq, Repr

def initial (p : Code) : State := ⟨.run p (.scope []), 0⟩

def resumeDispose (next : Code) (t : Token) (ts : List Token) : Control :=
  match t.fault with
  | none => .run next (.scope ts)
  | some cause => .drain ⟨[cause]⟩ ts

/-- The runtime consults neither the static budget nor a typing derivation. -/
def step (s : State) : Option (Event × State) := do
  let n := s.fresh
  match s.control with
  | .done _ => none
  | .drain o [] => return (.silent, ⟨.done o, n⟩)
  | .drain o (t :: ts) => return (.released t.id t.cleanup, ⟨.drain (o.cleanup t) ts, n⟩)
  | .run code f =>
    match code with
    | .ret => return (.silent, ⟨.drain ⟨[]⟩ f.tokens, n⟩)
    | .panic msg => return (.silent, ⟨.drain ⟨[msg]⟩ f.tokens, n⟩)
    | .branch test yes no =>
      let dest := match test.eval with
        | .error msg => Control.drain ⟨[msg]⟩ f.tokens
        | .ok b => .run (if b then yes else no) f
      return (.silent, ⟨dest, n⟩)
    | .call eff k => return (.invoked eff, ⟨.run k f, n⟩)
    | .acquire cleanup fault k =>
      let .scope ts := f | none
      return (.acquired n, ⟨.run k (.local ⟨n, cleanup, fault⟩ ts), n + 1⟩)
    | .own k =>
      let .local t ts := f | none
      return (.moved t.id, ⟨.run k (.scope (t :: ts)), n⟩)
    | .dispose k =>
      let .local t ts := f | none
      return (.released t.id t.cleanup, ⟨resumeDispose k t ts, n⟩)

/-- Resource-flow and invocation checks on arbitrary (potentially stuck) code. -/
def check (b : Budget) : Code → Bool → Prop
  | .ret, slot => slot = false
  | .panic _, _ => True
  | .branch _ yes no, slot => check b yes slot ∧ check b no slot
  | .call e k, slot => allowed b e ∧ check b k slot
  | .acquire cleanup _ k, slot => slot = false ∧ cleanup.safe b ∧ check b k true
  | .own k, slot | .dispose k, slot => slot = true ∧ check b k false

def Ready (b : Budget) (ts : List Token) : Prop := ∀ t ∈ ts, t.cleanup.safe b

def WellTyped (b : Budget) (s : State) : Prop :=
  match s.control with
  | .run c f => check b c f.bound ∧ Ready b f.tokens
  | .drain _ ts => Ready b ts
  | .done _ => True

def Event.safe (b : Budget) : Event → Prop
  | .invoked e => allowed b e
  | .released _ cleanup => cleanup.safe b
  | _ => True

def Control.live : Control → List Nat
  | .run _ f => f.tokens.map Token.id
  | .drain _ ts => ts.map Token.id
  | .done _ => []

def Event.births : Event → List Nat
  | .acquired i => [i]
  | _ => []

def Event.deaths : Event → List Nat
  | .released i _ => [i]
  | _ => []

/-- Ledger equation for one step. Disposals have to come from the live head. -/
def Balance (s : State) (e : Event) (s' : State) : Prop :=
  (e.births ++ s.control.live = e.deaths ++ s'.control.live) ∧
  (∀ i ∈ e.births, i = s.fresh) ∧ s'.fresh = s.fresh + e.births.length

end Pristine
