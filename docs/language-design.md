# Pristine language design

Pristine checks Roblox game code before it becomes Luau. A pure function can run on the reference interpreter without a place or a player. At an engine boundary, the source declares what it can do, which realm can call it, and who cleans up any resulting resource. This guide describes the choices implemented in 0.1.0. For syntax and commands, use the [language and CLI guide](compiler-cli.md).

## Values and mutation

A value has snapshot semantics. After `let old = count`, assigning `count.n = count.n + 1` leaves `old.n` unchanged. The Luau emitter can reuse a uniquely held record and copy a shared record along the path being written. Passing a place with `inout` gives the callee exclusive access. Each completed assignment is visible to the caller's cleanup even if a later statement panics. The copy report identifies source sites that may allocate. [Mutable records and `inout`](language-reference.md#mutable-records-and-inout)

Use an `atom<T>` when two owners need to observe the same changing value. `get()` reads a snapshot. `transact(transition, req)` gives a pure function a private draft and publishes once on `Ok`. An `Err` or panic discards the draft. In the shop fixture, inventory overflow after a tentative debit leaves both the balance and the receipt set unchanged. [Purchase transition](../crates/pristine/tests/fixtures/transactions/purchase.pr) · [Atom operations](language-reference.md#atoms-and-value-sets)

### Typed constants

A package can declare configuration values and share them through ordinary imports.

```pristine
record Zone { modelName: string, holdSeconds: number }
pub const HOLD_SECONDS: number = 3.0
pub const SURFACE: Zone = Zone { modelName: "SurfaceZone", holdSeconds: 3.0 }
```

With a dependency named `settings`, write `use settings::SURFACE;` and read `SURFACE.modelName`. Each constant needs an explicit type. Initializers accept scalar literals (`bool`, `string`, `int`, `i32`, `u32`, or `number`) and complete record literals composed of those values, including nested records. Computations and references to other constants belong in functions. A plain `const` is private to its package.

For a root package that declares these values, Luau can read `require(root).HOLD_SECONDS` and `require(root).SURFACE.modelName`. The latter reads a recursively frozen table whose keys use the declared field names. Pristine expressions keep the declared nominal record type. [Constant tests](../crates/pristine/tests/constants.rs)

### Numbers and absence

`int` covers the exact integers from −(2⁵³ − 1) to 2⁵³ − 1. Adding one to the upper bound raises `R0001`. Use `u32` or `i32` when the calculation needs 32-bit wrapping. `number` is finite binary64. A unit such as `number<studs / s>` is checked at compile time. A refinement such as `Health = number where 0 <= self && self <= 1000` also constrains the value. `Health[x] ?? 0` checks a computed number and supplies a fallback. [Numeric expressions](language-reference.md#numeric-expressions) · [Bounded numbers and units](language-reference.md#bounded-numbers-and-units)

A map can store `None`. Looking up a missing key fails, while looking up a present key containing `None` succeeds with that value. Similarly, a channel of `Option<int>` can distinguish a sent `None` from a closed, empty channel. The compiler preserves these cases when lowering to Luau, where `nil` also represents an absent table entry. [Maps and tuples](language-reference.md#maps-and-tuples) · [Channels and oneshots](concurrency-and-resources.md#channels-and-oneshots)

## Effects and realms

A function without `uses` has pure invocation. A shared atom read requires `reads`, an update requires `writes`, and a function that can suspend declares `yields`. Calling contexts impose a separate constraint. For example, a render callback must satisfy `in frame`. A helper that sleeps cannot be called there even if the package has permission to yield. [Effects and authority](language-reference.md#effects-and-authority) · [Frame bindings](../crates/pristine/bindings/README.md)

Registration creates work that may run after the installer returns. An installer that connects a DataStore callback can declare `uses writes authority(io(datastore))`. A consumer may copy or forward it, but invoking it requires the `datastore` capability, including through a generic or trait object. The returned `Connection` has an owner responsible for disconnecting it. [Installer source](../crates/pristine/tests/fixtures/installer/provider.pr) · [Consumer](../crates/pristine/tests/fixtures/installer/consumer.pr)

A package declares its realm and capabilities in `pristine.toml`. A client or server can depend on shared packages. Each realm has its own runtime and root lifetime. When linking two roots, the compiler checks both dependency graphs against Rojo's resolved place. A server script exposed through `ReplicatedStorage` fails the build. [Two-realm steering project](../examples/dive-steering/README.md) · [Placement rules](roblox-integration.md#building-a-local-roblox-place)

## Concurrency and failure

`join(tasks)` seals a task scope and waits for its children. `close(tasks)` also requests cancellation. A scheduler-owned wait can be woken for cleanup. If a Roblox call owns the suspended thread, close waits for the engine to return. The child then observes cancellation before its next source operation. For example, cancelling a task inside `WaitForChild` prevents a subsequent rename. [Task semantics](concurrency-and-resources.md#source-owned-tasks) · [Engine cancellation regression](../crates/pristine/tests/engine_source.rs)

`race` picks the first result by scheduler step, breaking same-step ties by source order. The caller receives the winner after losing arms finish cleanup. `sync` returns results in source order. A `Completion<T>` can report `Done(value)`, `Cancelled`, or `Panicked(cause)`. A registered shutdown handler can await it. Observing a panic leaves it available for the owning scope to report on close. [Structured task fixtures](../crates/pristine/tests/structured.rs) · [Completion tests](../crates/pristine/tests/typed_completion.rs)

Use `Option<T>` for absence, `Result<T,E>` for a value or a reason, and a bracket call for an operation declared `uses fails`. For example, `div_floor[1, 0] ?? 9` evaluates to `9`. Prefix `try` propagates a typed `Err` from the enclosing result-returning function. A failed assertion panics and unwinds resources. [Failure contexts](language-reference.md#failure-contexts) · [Stored options and results](language-reference.md#stored-options-and-results)

## Resources and cleanup

A resource has one owner. For a signal connection, bind the result of `connect`, then call `dispose(c)` or transfer it with `scope.own(c)`. A plain `Scope` disposes its owners in reverse transfer order. An async lease belongs in a task scope whose cleanup budget covers the lease. Joining a `TaskScope<io(datastore)>` containing one lease releases it even when the scope has no children. Unwinding continues through the remaining owners when a destructor panics. [Resource fixture](../crates/pristine/tests/fixtures/resources/src/lib.pr) · [Cleanup rules](concurrency-and-resources.md#source-resources-and-cleanup)

A `Player` or other borrowed Instance handle preserves identity. Its relationships can change. Guard a character operation with `Engine.currentCharacter(p, candidate)` and recheck after a write, suspension, or rebinding. A player can respawn during a wait. A successful clone produces an owner that must be disposed or transferred to a parent. [Reviewed engine operations](../crates/pristine/bindings/README.md) · [Player session lifetime](player-sessions.md)

## Roblox contracts

The remote schema bounds bytes, elements, nesting and rate. The server receives the engine-supplied player identity. A valid frame still needs game authorization. An atom-backed `serve` binding runs its private authorizer and commit against the same snapshot. A durable handler can record a purchase ID, grant and outcome in one key so a fresh server can answer a retry after a lost reply. A two-key promo has different requirements. It persists a reservation and reconciles unfinished claims after interruption. [Server bindings](roblox-integration.md#serving-a-remote-in-a-checked-place) · [One-key purchase](../examples/durable-purchase/README.md) · [Two-key promo](../examples/promo-redemption/README.md)

Native bindings are a trust boundary. The checker uses their declared types, effects and context. A project that imports a reviewed native package pins its interface and Luau dependencies. Engine scheduling, service responses and the honesty of those declarations affect the running game. The offline fixtures use controlled hosts to test retries, cancellation and ownership changes. [Binding catalog and validation scope](../crates/pristine/bindings/README.md#validation-scope)

## Verification and formal semantics

`pristine test` executes examples. `pristine verify` asks Z3 whether a supported contract holds for its admitted inputs. For example, the account fixture starts with balances of 100 and 80. A debit of 10 produces 90 and 80. Its two postconditions require the exact debit and the unchanged bystander for every eligible input. Charging twice violates the first. Charging the bystander violates both. [Account contract and failing variants](../crates/pristine/tests/fixtures/contracts/accounts)

`old(buyer.coins)` denotes the entry balance even if the body mutates the field. At a verified call that relies on an unverified dependency's postcondition, the release build checks the relied-on clause when the dependency returns. A wrong debit there raises `R0006`. An ordinary advisory precondition alone cannot justify removing an overflow check. [Cross-package boundary fixture](../crates/pristine/tests/fixtures/contracts/accounts/boundary) · [Release check report](verification-and-guarantees.md#release-integer-check-report)

For the purchase proof, map equality includes key presence. A free purchase that creates a balance entry of zero differs from leaving that buyer absent, even when a lookup with a zero fallback would give the same number. The proof covers all collection sizes. The replay builder can currently reconstruct at most one entry per input collection, so a failed obligation needing a larger witness can remain `unknown`. [Purchase proof tests](../crates/pristine/tests/collection_contracts.rs)

A reported counterexample is replayed through the reference evaluator. In the combat fixture, full armor makes damage zero. Constructing `Hit.Damage(0)` violates its positive payload bound. Returning `Hit.Blocked` in that branch satisfies the contract. An inconclusive solver result or timeout leaves the claim unproved. A successful proof that relies on a checked dependency return identifies the callee and its clauses. Use `pristine guarantees` to distinguish a proof from a release check, advisory clause or trusted native promise. [Combat fixtures](../crates/pristine/tests/fixtures/contracts/aggregate) · [Public guarantee reports](verification-and-guarantees.md#public-guarantee-summaries-and-version-comparisons)

Lean checks ownership and progress for a sequential kernel. A separate close model proves release uniqueness under fresh ownership IDs. Eventual close also needs fair dispatch, engine return and completion of cleanup. A permanently held engine call can keep the parent waiting. A replay harness compares Rust, generated Luau and Lean for a restricted source fragment. Whole-compiler correctness and live Roblox behavior remain outside these proofs. [Kernel and assumptions](../formal/README.md) · [Scheduler model](../formal/Scheduler.md) · [Checked-source replay](../formal/SequentialReplay.md)
