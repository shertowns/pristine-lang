# Stage 5 sequential kernel

From the repository root, run `./formal/check.sh` with Elan or the pinned Lean and Lake binaries on PATH. The project uses Lean 4.24.0 and its bundled libraries. The script builds the proofs and executable, compares six execution traces with a checked-in fixture, and verifies the transitive axiom report. To run the corresponding existing Rust interpreter regression, use:

```sh
cargo test -p pristine --test resources reference_drains_all_tokens_after_a_panic_and_an_empty_join -- --exact
```

## Transition interface

Import `Pristine`. Start with `Pristine.initial p`. Each call to `Pristine.step s : Option (Event × State)` performs one instruction or one cleanup step. The budget and the type checker are independent of the transition function. Inspect `s.control` to distinguish a completed `.done outcome` from an ill-typed instruction that cannot advance. The public relation `Steps s events t` uses chronological events and includes empty and interrupted prefixes.

Code has instruction continuations, two branch continuations and unit return. Integer and Boolean expressions have intrinsic operand/result types. Closed expression evaluation is atomic within a branch. Addition uses mathematical integers and checks the signed Pristine bound ±(2^53 − 1). An out-of-range literal or intermediate result panics. The release outcome records the primary cause followed by attached causes in encounter order.

A frame has one temporary owner and one plain scope. Acquisition creates a fresh token. Handoff moves the temporary into the scope, invalidating the local binding. Direct disposal consumes the temporary. Normal return requires an empty temporary slot. For a populated scope, `ret` represents a tail-position explicit `dispose(scope)` followed by return. Panic instead starts a drain of the local, if live, and the scope. Draining releases one token per step, newest first. Even a panicking destructor consumes the token. Each token models a synchronous destructor with one effect class (pure, reads or writes) and an optional panic. Acquisition charges its class because any later unwind may execute it.

Call events abstract a completed primitive invocation with one declared effect. The yields event requires serial context. Its sequential step observes the invocation only. The separate [scheduler model](Scheduler.md) starts at task-scope cancellation, tracks child ownership across suspension and uses the sequential drain for cleanup.

## Mechanically checked claims

| Theorem | Statement |
| --- | --- |
| `progress`, `preservation` | Every well-typed state has finished or takes a step. Each step from a well-typed state leaves its successor well typed. The raw machine can get stuck on an empty-slot move or disposal. |
| `effect_context_soundness` | Every invocation and every explicit or implicit release on a finite execution from a well-typed state satisfies its declared budget and calling context. Static branch checking covers both arms. |
| `conservation` | For every finite prefix from checked code and an empty initial frame, released IDs followed by live IDs are a permutation of all IDs allocated so far. Live IDs include the temporary, scope members or pending unwind entries. |
| `prefix_resource_safety` | That concatenation has no duplicates. Each live ID has one owner, each released ID has been released once, and no released ID remains live. |
| `scope_exit`, `exit_releases_owned` | For any finite pending list and any initial outcome, the drain can finish in exactly one step per token plus a final silent step. Every completed drain has that exact event sequence and the same accumulated outcome, including when several destructors panic. |

The examples also check static rejection of a write-effect destructor in a pure function, a yields call in no_yield with yields declared, a use after handoff, and a live local at normal return. A serial call with yields declared passes.

## Reference observations and trace fixture

`lake exe kernelExamples` in this directory emits one JSON object per line. Each contains a case name, ordered events and an ordered panic list. The expected rows are in [fixtures/sequential.jsonl](fixtures/sequential.jsonl). IDs are zero-based allocation ordinals local to a case. For cross-backend comparison, discard silent steps and compare observations supported by the backend. Rust's resource counter exposes acquisition and release totals. The Luau resource host also exposes release order. Binding handoffs and kernel instruction boundaries are finer-grained observations.

The source cases below are in [the resource fixture](../crates/pristine/tests/fixtures/resources/src/lib.pr). The [existing reference and Luau gates](../crates/pristine/tests/resources.rs) assert outcomes, acquisition and release counts, attached causes and backend-specific order.

| Case | Correspondence |
| --- | --- |
| `sync` | `Scope.new(); Token.new(); scope.own(token); release(scope)` transfers one live token, then disposes it on the normal exit. The consuming helper's tail call is inlined. |
| `pass_token` | Passing an owner to `consume_token` and disposing it releases one token. The kernel inlines the helper and erases the binding rename. |
| `exceptional` | The failed assertion `201 == 202` starts the unwind. Both Fault destructors panic at `101 == 102`; the original panic survives both and Token still releases. Pristine allocates three locals before the three handoffs. The single-slot example interleaves each acquisition and handoff, preserving allocation, handoff and release order within each respective event class. The Rust diagnostic's nested attachments are projected to a flat encounter-order list. |
| `overflow`, `normal_cleanup_panic`, `calls` | Kernel controls for checked addition with a live local, multiple cleanup faults on normal exit, and a successful arithmetic branch with observable calls. The integer bound comes from [the Rust numeric primitives](../crates/pristine/src/numeric.rs). |

## Trust boundary

The Lean kernel checks the statements over the definitions in this project. The project introduces no axioms. [Audit.lean](Audit.lean) prints transitive dependencies for every public safety theorem. The checked-in [audit output](fixtures/axioms.txt) lists Lean's propositional extensionality, quotient soundness and, for the no-duplicates corollary, classical choice. The constructive drain witness uses no axioms. Running the examples also relies on Lake, compiled Lean code and the host runtime.

The six historical example projections are hand-written. A separate [checked-source replay](SequentialReplay.md) translates a supported fragment directly from the compiler AST and compares Rust, Luau and Lean execution. Source parsing, type checking, desugaring, freshness at foreign boundaries, primitive effect summaries, destructor bodies, Rust execution and Luau generation remain trusted for any comparison to a real program. In particular, the kernel checks a token's concrete cleanup class. A Pristine module accepting an opaque Scope charges the broader declared cleanup bound. The kernel does not reconstruct that module-level authority charge.

This increment treats one lexical frame, serial/no_yield invocation contexts, closed scalar expressions and protected synchronous panic unwinding. To model nested source exits such as the edit → relay → caller path in [inout_cleanup.pr](../crates/pristine/tests/fixtures/inout_cleanup.pr), a later elaboration needs a stack of lexical owners, call continuations and defer actions. Each frame must perform its inout write-backs before the caller's cleanup. Flattening that source path into this frame would lose those observable effects. Failure-context rollback, close-only resources, asynchronous cleanup, task cancellation, liveness and compiler refinement are outside these theorems.
