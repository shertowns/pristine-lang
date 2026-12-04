# Luau-first language for agents: design

Working copy of the design doc, settled after 17 review rounds, 2026-12-02. Subsequent Truss-inspired additions cover exact state changes, rejection fixtures and public guarantee diffs. See the [review log](design-history.md).

## Design overview

For runnable examples and commands supported in this checkout, start with the [compiler basics index](compiler-cli.md).

Rust and Cargo build the host compiler and command-line tools. The compiler emits typed Luau modules for Roblox. There is no self-hosting or bootstrap compiler. Each running realm has one runtime entry that initializes its crates and owns their shared lifetime. A project can use a generated startup script or call the same entry explicitly from its own script.

| v1 package | Responsibility |
| --- | --- |
| `core` | Values, collections, atoms and scoped ownership |
| `tasks` | Structured tasks, cancellation and channels |
| `ui` | Client views, layout, events and keyed updates |
| `net` | Shared remote schemas, generated endpoints and wire codecs |
| `store` | Typed, version-aware transactions on one persistent key |
| `test` | Inline tests, deterministic mocks and counters |
| `profile` | Named execution scopes for performance measurement |

Gameplay rules belong in game crates. Player profiles, session leases and save policies are optional libraries above `store`. The [player-session example](player-sessions.md) exercises one such policy. A dedicated `input` package comes later.

### Optional gameplay analytics

`analytics` is an optional first-party package. Game crates define typed events and decide when they occur. For example, the server emits `TutorialCompleted` after accepting the final tutorial step. Sending requires the server realm and the transitive `io(analytics)` effect, so the checker rejects emission inside a pure, retryable store update. For a durable purchase, emit after store confirmation. Delivery is best effort and its failure leaves the gameplay outcome intact. Tests use a local event recorder. In a published game the adapter sends events to Roblox. [Roblox custom events](https://create.roblox.com/docs/production/analytics/custom-events)

### UI and profiling

The client UI library uses GPUI-like builders. Layout, styling, events and composition are ordinary typed methods, with no JSX or special tree syntax. The library can grow to include substantial layout and widget code while the privileged adapter stays small. For example, a scoreboard can mount a column of rows keyed by player ID:

```rust
fn mount_scores(players: Array<Score>, scope: inout Scope) uses writes {
    let board = ui.column().keyed_rows(players, |p| p.id, |p| {
        ui.row().child(ui.text(p.name)).child(ui.text(p.points.to_string()))
    })
    scope.own(board.mount())
}
```

When the mounted view receives updated scores, reordering a stable key preserves its row and subscriptions. Removing a key disposes its row scope. Disposing the mount releases the remaining rows, instances and connections.

```rust
let rows = profile.scope("scoreboard.sort", || sorted_scores(scores))
```

`profile.scope` runs its `no_yield` closure once, returns its value and carries its invocation effects and authority. The adapter closes the marker on every exit and propagates the original panic after normal unwinding and cleanup. In Roblox the label appears on the MicroProfiler timeline. The test runner records calls by label alongside counters such as row mounts and disposals, so a reorder fixture can assert zero remounts without a timing threshold.

## Goals and non-goals

The language is a statically typed, semi-functional language that coding agents write for Roblox. Its compiler rejects the mistakes agents make most often, and its output is plain, typed Luau with only a small runtime core.

**Goals**

1. **Agent mistakes become compile errors where the compiler can know them:** wrong realm, nil, unowned connections, yields in the wrong context, unauthorised client requests reaching state changes, mixed units, incompatible saved-data changes.
2. **Efficient output with predictable cost:** typed Luau. Every copy and check the compiler adds appears in a report, and performance is gated on measured allocations, code size, startup and frame time.
3. **Verifiable:** an executable reference semantics, mechanised safety theorems for the kernel, and SMT-checked contracts in `verify` crates under sound numeric models.
4. **Learnable in context:** the spec and the standard-library index fit in an agent's context. Target: 40k tokens (not yet measured).
5. **A Cargo-like workflow:** crates, inline tests, one formatter, machine-readable diagnostics.

**Non-goals**

- Source compatibility with Rust, TypeScript or Verse. We borrow ideas, not code.
- Raw memory, pointers, `unsafe` or byte-level layout.
- A native backend. Pure tests run on Lune, a standalone Luau runtime.
- Rolling back engine side effects.
- Parallel Luau (actors) in the first version.
- Replacing Luau for library authors. Luau libraries come in through typed externs.

## Why a new language

No existing option combines a Luau target, a strong type system, deterministic cleanup and compile-time code generation without bringing semantics that Luau can't run cheaply.

| Option | What it offers | Why it doesn't fit |
| --- | --- | --- |
| roblox-ts | Mature; near-zero runtime in the reference implementation (its only runtime call is `TS.import`) | Types are erased and can be bypassed with `as` casts and hand-written declarations. Unions are structural and exhaustiveness is opt-in through `never` checks. No effects, no RAII (roblox-ts 3.0 rejects `using`), untyped Luau output |
| Rust through a MIR backend | Types, traits, `Drop`, proc macros | `core` assumes byte-addressed memory: `&mut` to places, pointer-based slice iterators, type-erased `fmt`. Fixed-width integers. Nightly lang-item churn. `Rc<RefCell>` in event code |
| Verse | Effects in signatures, structured concurrency, failure contexts, persistable evolution rules, literal-bound refinements | No open compiler. Relies on rolling back writes. 64-bit `int`. No built-in tests or package versions. Default effects allow side effects (`<no_rollback>` in Epic's UEFN docs; the Book of Verse describes `<transacts>`). Less public code than Rust or TS |
| Haxe | Sum types, exhaustive `switch`, AST macros, a Lua target | Arrays on the Lua target are wrapped tables, so arrays passed to Roblox APIs need conversion. Sizeable runtime. No destructors |
| C# (roblox-cs) | `using`, source generators | No closed unions; nullability is only a warning. `struct` and `ref` bring back copy and place problems. Heavy runtime. Last commit activity in 2024 |

The design takes Verse's effects and concurrency, Rust's type discipline and Haxe's compile-time macros. It drops everything that needs pointers, rollback or 64-bit integers.

## Paradigm and data model

The language is semi-functional. Code is pure and immutable by default. Mutation is either local to a function, where nothing outside can observe it, or confined to three explicit kinds of value.

A fully functional design was ruled out. Persistent data structures and currying allocate heavily in Luau, the Instance tree is mutable, and agents write imperative code best. What we keep from functional programming is purity by default: a function with no effects can be tested without Roblox and proven by the verifier.

| Kind | Examples | Semantics | Luau form |
| --- | --- | --- | --- |
| Values | `record`, `enum`, arrays, maps, tuples | Mutable value semantics, defined independently of the optimiser: a mutation is never visible through another binding | Plain tables. The compiler mutates in place when it proves uniqueness and copies otherwise; every emitted copy appears in the copy report |
| Resources | `Connection`, `Tween`, `Thread`, `Scope`, owned `Instance`, user `resource` types | Affine: consumed exactly once on every path, with a `deinit` whose effects are restricted | The engine object or table, plus a dispose call the compiler inserts |
| Shared state | `atom<T>` with copyable `T`, `Instance` handles | The only aliased mutable things. Atoms change only through pure update functions; handles change through engine setters | A small atom object; the engine's userdata |

- **Exclusivity:** two `inout` arguments may not overlap, and nothing else can touch the place during the call. `swap(inout a[i], inout a[j])` needs `i != j` proven, or it gets a runtime check that panics.
- **Unique backing:** a record passed `inout` passes its table only when no other live binding shares it. After `let old = r`, `bump(inout r)` first copies `r`, or the paths `bump` mutates, and the copy appears in the copy report.
- **Write-back:** `inout` results are written back on every exit: normal return, failure, `Result` errors, panic and cancellation. Panic and cancellation unwind past callers whose `defer` blocks and `deinit` can read their places, so each unwound call boundary writes back the mutations the callee completed before the caller's cleanup runs. Records mutated in place already hold them, and a copy made for unique backing is written back. A scalar that the caller's cleanup can read is passed in a box cell instead of by copy-in/copy-out, and the box appears in the copy report. The reference interpreter defines this behaviour, and optimized Luau must match it.
- **Atoms:** `atom.update(f)` runs a pure `f(inout T)`, and `atom.transact(f)` runs a pure `f(inout T) -> Result<R, E>`. The runtime copies only the paths `f` mutates and publishes the new value once, only when `f` returns normally (with `Ok`, for `transact`). Earlier snapshots never change, and a panic leaves the atom as it was.
- **Externs:** values passed to Luau code are copied unless the extern is declared `borrows`, a trusted promise not to retain or mutate them. Values coming back are decoded into language-owned storage and validated on that copy, so a library that keeps and later mutates its table can't break a refinement.
- `var` locals and loops are allowed inside pure functions.
- Instance handles are freely copyable. The engine owns their lifetime, so code checks facts about them at the point of use (see Resources and cleanup).

## Effects and realms

A callable type records invocation effects, allowed contexts and a separate upper bound on the authority needed to invoke it. A function with no `uses` clause is pure, and the compiler never infers effects silently.

| Effect | Meaning | Where it comes from |
| --- | --- | --- |
| none | Pure: touches no shared state, doesn't yield, terminates | The default, unlike Verse's defaults |
| `reads` | Reads atoms or Instance properties | Verse `<reads>` |
| `writes` | Writes atoms or Instance properties, creates or destroys Instances | Verse `<writes>` |
| `yields` | May suspend the current thread | Verse `<suspends>`; the API dump's `Yields` and `CanYield` tags |
| `fails` | May fail; called with `f[x]` inside a failure context | Verse `<decides>` |
| `awaits` | Awaits a task's `Completion`; allowed only in `BindToClose` handlers | This design (see Concurrency and failure) |
| `io(group)` | An engine service group: `io(datastore)`, `io(http)`, `io(messaging)`, `io(marketplace)` | Binding correction layer |

| Context | A function is callable there when | Used by |
| --- | --- | --- |
| `serial` | Always | Ordinary code |
| `no_yield` | Nothing in it can yield, transitively | `deinit`, sort comparators, property-changed callbacks that must not yield |
| `frame` | `no_yield`, and every loop has a proven bound | Per-frame callbacks (Heartbeat, RenderStepped) |
| `desync` | Deferred: needs actor placement and atom-sharing rules first | Parallel Luau, from the API dump's ThreadSafety field |

- **Omitted means pure, everywhere.** When a body needs an effect its signature lacks, the compiler's suggested edit adds it up the call chain inside the crate. Agents apply it mechanically, and reviewers see every effect in the source.
- **Effects and contexts are checked separately.** A function with fewer effects fits where more are allowed. Contexts are requirements on the callee: `on_heartbeat(f: fn(number<s>) uses reads, writes in frame)` accepts `f` only if its body meets `frame`.
- **Registration versus invocation:** `connect` has the effect `writes`. The callback's effects must fit the event's allowed set and aren't added to the caller's. Event callbacks are `no_yield`, and yielding work goes to a spawner or a channel. The exceptions are the few callbacks the engine waits on, such as `BindToClose`, which the correction layer marks as yielding and allowing `awaits`.
- **Effect polymorphism:** generics and traits take effect variables, and context requirements follow instantiation. Passing a `yields` callback to `map` makes that `map` call `yields`, so the same call inside a `frame` callback is rejected.
- **API groups are transitive:** `io(datastore)` stays in every caller's signature, so a dependency can't hide a DataStore call behind a general effect.
- **Authority summaries:** for capability checks, every function and module has a summary: its own effects, the effects of callbacks it registers, and the effects of module initialisation, all transitive. A dependency's `install() uses writes` that registers a DataStore-using callback therefore needs `datastore` in the caller's crate. The callable's authority bound includes that summary even when its invocation effects are narrower. Exported signatures preserve the bound on callable parameters and results. A coercion must preserve or widen this bound. Trait methods (including `dyn Trait` dispatch) and generic parameters must bound every implementation or carry its bound through substitution. An indirect call charges the caller the static bound. Returning, passing or copying a callable alone executes none of its body and does not charge its latent authority. A Luau extern needs a trusted summary or is rejected.
- **Realms and dependencies:** each crate is `server`, `client`, `shared` or `plugin`. `shared` crates depend only on `shared` crates and see only realm-neutral APIs. `server` and `client` crates depend on `shared` crates and their own realm.
- **Erased at runtime:** effects and contexts cost nothing in release builds. Test builds route effects to mocks (see Crates, capabilities and tests).

## Concurrency and failure

Concurrency is structured: no task outlives the construct that started it unless it is explicitly detached into a TaskScope. Failure is control flow with no rollback, because a failure context can only write values it created.

**Structured concurrency**

- `sync { a } { b }` runs the arms concurrently and returns all results.
- `race { a } { b }` returns the first arm's result once every other arm has stopped.
- `branch { a }` runs background work that returns nothing. It is cancelled and joined when the enclosing function returns, so a function that uses `branch` is `yields`.
- `spawn(scope) { a }` and `detach(scope) { a }` are the only unstructured forms. With the owning `TaskScope` they take owned captures and run until they finish or the scope is closed. Each owner form returns a copyable `Completion<T>` for a copyable result `T`. Awaiting it yields until the task ends and returns a `TaskOutcome<T>`: `Done(T)`, `Cancelled` or `Panicked(Panic)`. Observing the outcome leaves the owning scope's panic record intact. Awaiting it has the effect `awaits` (see below). The scheduler settles it in every case, and a `Panic` keeps the original message and traceback with any later panics attached. A task that produces a resource hands it over through a channel instead.
- **Closing versus joining:** `close(scope)` cancels the scope's tasks and waits for them. `join(scope)` stops the scope accepting new work and waits for its tasks to finish without cancelling them. Both yield and consume the scope. If any task panicked, both re-raise the first panic, with the others attached, once every task has stopped.
- **Channels and spawners:** `channel<T>()` returns a copyable `Sender<T>` and a `Receiver<T>` resource, which is close-only when `T` is. `oneshot<T>()` is the single-value form. Its sender is a resource: `send` consumes it, and `dispose` abandons it unsent. `send` never yields; if the receiver is gone, it hands the value back as `Err(value)`, so a resource is never lost. `finish()` seals a receiver and returns everything still queued, which the caller must handle. A oneshot returns an `Option<T>`. Other receivers return a `Drained<T>`, a consuming queue that keeps every payload in order, `None` included. A `for` loop moves each item out, and a `Drained<T>` of resources is itself a resource, so an unhandled item is a compile error. `tasks.spawner()` returns a copyable handle that submits work to a TaskScope until closing or joining starts; after that, submitting returns `Err(work)` before any task is created, handing the closure back with everything it captured, so the caller must handle any resource inside it. Callbacks use these to hand yielding work to a long-running owner.
- **Channel payloads can't own scopes or receivers:** a payload type may not contain a `Scope`, a `TaskScope`, a `Receiver` or anything that can own one, transitively. Without this rule, a task could receive the scope it runs in and join itself, or a queue could own the scope that owns its only receiver. Token resources such as a `Lease` are allowed.
- **Arm and task captures:** each arm has a checked capture set. Two arms can't move the same resource or share mutable access to a place; they can share copyable values for reading. A task can't capture the TaskScope it is submitted to. Closures submitted through a spawner or registered as callbacks can't capture close-only values, so a scope can never wait for itself through a capture. Other waits between tasks follow the ownership tree (below).
- **Structural waits can't form cycles:** a task waits for another task structurally only through `join`, `close`, `sync`, `race`, `branch` and unwinding drains, and each waits on the task's own arms or on tasks in a scope it owns. Those waits follow the ownership tree, so they can't form a cycle. Awaiting a `Completion` has the effect `awaits`. Like every effect it propagates to callers, including through generic helpers and function values, and adding it to a public function is a major version. Only `BindToClose` handlers allow it; task bodies and the arms of `sync`, `race` and `branch` reject it. No task waits for a handler, so these awaits add no cycle among tasks. Everything else a task can wait on (a channel receive, an event, a lease watch, an engine call) can still deadlock in application code: for example, a shutdown handler awaiting an app task that waits for a lease only the root's close would release. The language doesn't detect those deadlocks; dev builds report tasks blocked longer than a set threshold.

```rust
fn touched_within(part: BasePart, limit: number<s>) -> Option<BasePart> uses yields, reads {
    race {
        { Some(part.touched.await()) }
        { sleep(limit); None }
    }
}
```

**Cancellation rules**

1. **One owner per thread at a time.** While a thread waits on a scheduler primitive (`sleep`, an event `await`, a channel receive, a task join), the scheduler owns it. While it is inside a yielding engine call (`UpdateAsync`, `GetAsync`, `WaitForChild`), the engine owns it, and the scheduler never resumes it.
2. **Cancellation points are scheduler waits.** Cancelling a thread there unregisters its waiter (disconnects the event connection or removes the timer) and resumes it with a cancel signal. The compiled code runs its defers, innermost first, and returns.
3. **Engine calls finish first.** A thread cancelled inside an engine call completes that call and then unwinds. Writes the call already submitted stay done.
4. **Joins wait for every arm.** `race` and `sync` return only after every arm has finished or unwound, so a timeout around an engine call can't shorten it. Code that needs the latency moves the call into `detach(scope)`.
5. **Ties and panics:** if two arms complete in the same scheduler step, the earlier arm in source order wins. A panic in an arm cancels its siblings, waits for them to unwind, then propagates.
6. **No `task.cancel` on language threads.** It closes a thread without running defers.
7. **Every produced result has an owner until it is delivered.** If delivery is abandoned for any reason (a lost `race`, a sibling's panic, cancellation of the parent while another arm is pending, a cancelled engine call), the scheduler disposes the result, or closes it if it is close-only.
8. **Closing a task scope yields and has no general deadline.** `close(scope)` cancels every task the scope owns and waits for each to unwind, so it has the effect `yields`. Waits with a real deadline (`sleep`, an `await` with a timeout, `WaitForChild`, which the bindings only expose with a timeout) bound how long that takes. DataStore calls have no deadline option, so `close` stays pending until they return, and ownership stays live meanwhile. Synchronous `dispose` is only for a plain `Scope`, which can't own tasks.
9. **Closing isn't interruptible, and every exit closes what it holds.** Cancelling a thread that is running `close` or `join` takes effect after it finishes. Normal exits must hand off every close-only value explicitly. On cancellation, failure, `try` propagation and panic, the unwinder closes any close-only value still held, yielding until the join completes, before the exit finishes. A function that holds a TaskScope is therefore `yields`.
10. **Disconnect during a callback:** the runtime marks the wrapper disconnected at once, so no new invocation starts, even one the engine already queued. An invocation that is already running keeps its closure until it returns. The captures are cleaned up exactly once, when the last running invocation exits, or immediately if none is running.
11. **Channel receives hand off.** Every receive is a cancellation point. The scheduler counts the receives a task completes without suspending, across receivers and helper calls, and forces a handoff after 64 of them; any real suspension resets the count. No loop of ready receives, even over fresh channels, can monopolise a thread.

**Failure**

- **Failure contexts are explicit:** `if let p = e`, `option { }`, `for ... where` filters and bodies of `fails` functions. A plain `if cond` takes a boolean and isn't a failure context, so effectful predicates work normally.
- **Calls that can fail use brackets:** `character.child["Humanoid"].as[Humanoid]`.
- **Speculative code writes only fresh values:** inside a failure context, code may write only values created after the context was entered. It can't write outer locals, pass an outer place as `inout` (even to a pure function), move resources, or call anything with `writes`, `io` or `yields`. Failure therefore needs no rollback.
- **Reads bind once:** a value read from an atom or an Instance is bound once, and refinements apply to that binding. A second read is a new value with no facts.
- **Handling removes `fails`:** `if let ... else`, `option { }` and `?? default` discharge it. Otherwise it propagates to the signature.

| Situation | Use |
| --- | --- |
| A lookup, cast or index that may find nothing | Failure |
| A value that may be absent and is stored or returned | `Option<T>` |
| An operation that fails with a cause the caller handles (DataStore, HTTP) | `Result<T, E>` with `try` |
| A bug: a broken invariant or failed assert | Panic |

```rust
if let hum = character.child["Humanoid"].as[Humanoid] {
    hum.take_damage(10)
}
```

## Resources and cleanup

Cleanup is deterministic, and ownership applies only to resources. The compiler guarantees unique ownership and at-most-once disposal on every path, and disposal of everything a scope owns when it exits under the unwinding rules below.

- **Resource types:** `Connection`, `Tween`, `Thread`, `Scope`, owned `Instance`, and any user type declared `resource`. Within the adapter access rules, an owned Instance is one the code created with `Instance.new` or `clone` and hasn't handed over. `parent_to(owned, parent)` consumes it and returns an ordinary handle; the engine owns it from then on.
- **The rule:** a resource value must be moved exactly once: into a `Scope`, into a field of another resource, or into `dispose`, or into `close` for close-only types. Letting one go out of scope unhandled is a compile error, not an implicit drop. Agents then have to say where each connection lives. One meant to last forever goes to the `app` handle that `init` receives (see Entry points).
- **Copyability through every type:** a type is copyable only if all its parts are. Arrays, maps, tuples, enum payloads, `Option`, generic parameters and `dyn Trait` all carry resource-ness. Generic parameters are copyable unless declared `T: resource`.
- **Closures:** a closure that captures a resource owns it and is itself a resource. Captured values are immutable, so an `fn` closure keeps no hidden state between calls, and one with no effects is pure. State that must survive between calls lives in an atom or behind a resource method, both of which carry `writes`. A `once fn` closure can consume its captures and is called at most once. Event callbacks take `fn`.
- **Containers and atoms:** removing an element moves it out. `Map.insert` never fails; it returns the displaced value as an `Option`, which must be handled when the value type is a resource. `set` is only for copyable values and simply overwrites. A bounded container's `try_insert` that fails hands the new value back. Atoms hold copyable values only, so a snapshot can never duplicate an owner.
- **Scopes:** a `Scope` owns resources and disposes them synchronously, in reverse order. A `TaskScope` can also own tasks (`spawn`, `detach`). It has a single owner, ends only through the yielding `close` or `join`, and makes any type holding it close-only too. Callbacks that need to start work get a copyable spawner or a channel sender instead of the TaskScope itself.
- **Async close:** a resource type can declare an `async close` instead of a `deinit`, for cleanup that must yield or do io, such as releasing a DataStore session lock. Such a type is close-only, like a TaskScope. Its close effects are part of its type, so closing a container of them, or unwinding past one, has statically known effects that authority summaries count. A TaskScope that owns such resources declares those effects in its bound (below).
- **Task scope bounds:** a `TaskScope` declares the close effects it may run, as in `TaskScope<io(datastore)>`; a plain `TaskScope` allows `yields` only. It accepts an owned resource only if that resource's close effects fit its bound, so a helper that receives a populated scope knows from its type what closing it does, and an explicit `close` or `join`, or an unwind past it, is charged the bound. Tasks differ: their effects, cleanup included, are charged where they're spawned. The root behind `app` has the union of the crates' declared capabilities as its bound, minus `awaits`: the bootstrap closes the root after every `BindToClose` handler has settled, so nothing in that close may await a `Completion`, transitively. `app.own(r)` accepts only a resource whose close effects the calling crate is allowed and that don't include `awaits`; a resource whose close awaits must be closed inside the handler.
- **`deinit` and unwinding:** a synchronous `deinit` can't yield, fail or acquire resources (no `connect`, no `spawn`). Its full authority summary, including everything it calls, stays within `reads` and `writes` with no `io` group. Every synchronously disposable resource shares that bound, so disposing a `Scope` filled in another crate can't exceed it. On block exit, failure, `try` propagation, cancellation and panic, `defer` blocks run innermost first, then owned resources are disposed in reverse acquisition order.
- **Protected cleanup:** each cleanup step runs protected. If one panics, the remaining steps still run, and the first panic propagates afterwards with later ones attached. A panic during unwinding from an earlier panic is recorded the same way.

**Facts about Instances**

Instance handles aren't owned, and no single "alive" check answers what code needs. Code checks the fact it relies on at the point of use, and the compiler drops that fact whenever it may have changed.

| Fact | Checked with | Dropped after |
| --- | --- | --- |
| Not destroyed, still under an expected ancestor | `under[h, workspace]` | Any call with `writes` or `yields`; any callback |
| Still the player's current character | `current_character[player, h]` | Same |
| Replicated or streamed in on this client | `await_child` or `child[...]` at use | Same; streaming can remove it again |

Facts attach to a value, not to a variable. Reassigning a `var`, directly or through an `inout` call, drops every fact about it. A relational fact such as `current_character[player, h]` drops when either operand changes. A handle read from a record, a closure capture or an atom starts with no facts and is checked again at use.

```rust
fn start(part: BasePart, scope: inout Scope) uses writes {
    scope.own(part.touched.connect(|hit| on_hit(hit)))
    // Calling connect without owning the result is a compile error.
}

fn run_round(arena: BasePart, length: number<s>) uses writes, yields {
    var scope = Scope.new()
    start(arena, inout scope)
    sleep(length)
    dispose(scope) // disconnects the touched handler
}
```

The [player-session example](player-sessions.md) follows ownership from lease acquisition through cancellation, save and shutdown.

## Types

The base is nominal records and enums, structural tuples, and generics with trait bounds. On top sit four additions aimed at Roblox mistakes: checked numbers, refinements, units and a `Key` bound for maps.

**Core**

- **Sum types:** `enum Hit { Kill, Damage(amount: Damage) }`. `match` must be exhaustive. A `_` arm on an enum from the same crate is rejected; this ban is provisional and stays only if the agent evaluation shows it prevents defects.
- **No nil:** `Option<T>` lowers to the value or `nil`. Nested options and generic code follow the representation rules in Lowering.
- **Traits:** calls on concrete types resolve statically into direct calls. Generic code receives dictionaries (see Lowering).
- **Equality:** `Eq` is derived. It is structural for values, with cost proportional to size, and identity for Instance handles and atoms. `==` exists only for `Eq` types.

**Numbers**

- **`int`** is an exact integer within ±(2^53 − 1), where every integer is an exact double. `+`, `-` and `*` check the result against that range after the operation. A true result outside the range rounds to 2^53 or beyond, so the check catches it: `2^53 + 1` can't slip through as `2^53`. The verifier can remove the check, and literals outside the range are compile errors.
- **`int` division:** `/` returns a `number`. `div_floor[a, b]` and `mod[a, b]` fail on zero, and both are computed exactly: take the truncating remainder r from `math.fmod`, form the exact quotient (a - r) / b, then adjust the quotient and remainder when r is non-zero and its sign differs from b's. Every intermediate stays in range. Luau's `%` and `//` round in between and can be off by one near the range ends: with `a = -(2^53 - 1)` and `b = 3`, `%` gives 1 instead of 2.
- **`number`** is an IEEE double restricted to finite values. Each arithmetic result is checked for overflow to infinity, unless interval bounds from refinements prove it finite. Most game values are bounded, so most checks are removed. `x / y` also needs `y != 0`, established by a runtime comparison or a checked cast on that same value; real-number reasoning never establishes it. `sqrt`, `log`, `asin` and `acos` take refined arguments or fail.
- **`float`** is unchecked IEEE (NaN and infinity allowed) for hot math. It converts back to `number` through `finite[f]`, which fails on NaN or infinity.
- **`i32` and `u32`** wrap. Multiplication lowers to an exact 16-bit split so intermediate results stay below 2^53: `0xffffffff * 0xffffffff` gives 1, not 0. These boundary cases are compiler tests.
- **Conversions are explicit.** `floor`, `round` and `trunc` from `number` to `int` fail when the result is outside ±(2^53 − 1).

**Refinements and units**

- **Refinements:** `type Health = number where 0 <= self && self <= 1000`. A refined value can only come from a literal, a checked cast `Health[x]`, a computation the checker proves in range, or a boundary check. An unverified crate therefore can't hand a verified one an out-of-range `Health`. Tier 2 contracts are SMT-proven (see Verification).
- **Contracts across the verified boundary:** preconditions are part of callable types. A verified function with `requires x > 0` has the type `fn(int) requires x > 0`, which converts to a plain `fn(int)` only through a generated wrapper that checks the precondition in release. Whatever route a verified function takes into unverified code (a direct call, a returned function value, a trait object, an engine callback), it arrives checked. Unchecked entry is used only at call sites with a proof. A verified caller relies on an unverified callee's `ensures` only if that clause is checked in release; otherwise it assumes nothing. For a release-checked postcondition over mutable data, the wrapper captures the referenced entry values before the call and compares them on normal return. A retained collection snapshot must survive mutation under the usual value semantics. The check and copy reports include these costs. Proof-only uses of entry values need no runtime capture.
- **Units of measure:** `number<studs>`, `number<s>`, `number<rad>`, `number<px>`, `number<scale>`, with derived units such as `number<studs / s>`. `CFrame.angles` takes radians, `UDim2` takes scale and offset separately, and units are erased in the output.

A release check may be elided only when every premise holds in release, including through transitive proof dependencies. A checked type, a dominating guard on the same value or an enforced contract can supply a premise. A dev-only assertion cannot. An unverified increment with advisory `requires x < MAX_INT` must still check overflow in release. An explicit branch that increments only when `x < MAX_INT` proves that operation safe.

| Runtime check | Example | In release builds |
| --- | --- | --- |
| Executable cast | `Health[x]`, `child["Humanoid"]` | Always kept; it is control flow |
| Boundary check | A refined value entering from an extern, a remote or an unverified crate | Kept unless proven redundant |
| Entry check | `requires` of a verified `pub` function, when the caller is unverified | Kept |
| Relied-on postcondition | An unverified callee's `ensures` that a verified caller depends on | Kept |
| Advisory assert | Other `requires` and `ensures` in an unverified crate | Dev builds only |

**Collections and strings**

- **Arrays are native Luau arrays.** After alias expansion and generic substitution their element type must be non-optional. Constructing or exposing an array of a type parameter imposes that constraint on the parameter. Exported signatures and forwarding generics preserve it, and each instantiation checks it across crates. Thus `#` stays correct and arrays pass to Roblox APIs without conversion. Sequences that must keep optional entries, such as a receiver's `Drained<T>`, store an explicit count instead.
- **Maps need `K: Key`:** ints, strings, bools, payload-free enums, Instance handles and atoms, plus tuples and records whose fields are all `Key`. A map with a composite key lowers to nested tables, one level per component, so lookups compare components and never table identity. Other records as keys need an explicit key function. Maps with optional values store a sentinel for a present `None`.
- **Strings are immutable Luau strings.** A `StringBuilder` handles concatenation in loops, and substrings copy.

## Roblox contracts

Roblox facts that agents often get wrong are checked against four sources: the API dump, the Rojo tree, the asset manifest and a schema lockfile.

| Contract | What the compiler checks | Source of truth |
| --- | --- | --- |
| API bindings | Adapter bindings are generated from a pinned API dump. A reviewed correction layer adds nullability (`WaitForChild` with a timeout and `Clone` can return nil), tuple returns, overloads, callback types, effects, realms and per-access security (properties have separate read and write security). Datatypes and libraries outside the class dump (`CFrame`, `task`, `buffer`) come from reviewed Luau type definitions. Binding fixtures and `studio` tests check the correction layer. Missing or unknown safety metadata fails closed | The pinned dump and the correction layer, versioned together |
| Remotes | A shared wire schema declares the request type, depth, element and byte limits, and rate limit. A server crate selects the atom or store binding with `serve` | The shared schema and the server binding |
| Scene | Authored paths are checked against the Rojo project and place file as a build diagnostic. At runtime, replicated and streamed instances are always reached through checked lookups, because build-time presence says nothing about replication or streaming | The Rojo project and the place file, read with rbx-dom |
| Assets | Asset references are typed (`ImageAsset`, `SoundAsset`, `MeshAsset`) and must exist in the manifest | The asset manifest |
| Saved data | Persisted fields and enum variants have stable tags and IDs independent of declaration order. Release builds enforce migration compatibility | The schema lockfile and historical payload fixtures |
| Config | `config` declarations carry units, a refinement range and a doc line. An out-of-range literal fails at compile time | The config module |

### Adapter boundary

Only the designated, version-pinned `ui`, `net` and `store` adapters may access raw GUI objects, Roblox remote transport and DataStore APIs respectively. Their public interfaces expose typed values or opaque resources. The compiler checks construction, service and scene lookup, traversal, upcasts, downcasts, generic `Instance` operations and extern signatures so compiled callers cannot obtain, recover or operate on a protected handle. Dynamic lookup or traversal through a generic handle must filter protected objects at runtime. A capability permits the public operation and its declared effects, without granting a raw binding. Mounting a view exposes `writes`, sending exposes `io(remotes)`, and a persistent update exposes `io(datastore)` and `yields`. These rules apply transitively in compiled code. The pinned adapters and their native implementations are trusted. Independently running native Luau is outside compiler enforcement.

For native code reachable from compiled crates, the build resolves and pins the whole native dependency graph, including module initialization. The project's trusted manifest records which exact native source digests have been reviewed for protected operations and the dependencies they may load. Only the designated adapter for a service can receive direct access to it. Other reviewed native packages may call that adapter's public API within their declared authority. The build rejects unreviewed code, changed digests and unresolved dynamic loads. The review of native bodies is a trust assumption recorded in the guarantee summary. A scalar-only extern signature or a crate's own effect declaration cannot certify its implementation.

### Network and persistence

A single shared remote declaration generates the typed client sender, server API and matching bounded buffer encoder and decoder. Roblox remotes carry the encoded buffer. The receiver checks the byte limit before decoding and enforces length, depth and element budgets before allocating nested values. The engine copies the arguments before these checks, outside the language’s control. The decoder rejects invalid payloads before constructing a request. Local buffers are available for ordinary computation and confer no transport authority.

Removing or retyping a persisted field, or tightening a refinement, breaks compatibility. With `release = true`, the build requires both a version bump and a tested migration for every breaking change.

`store` updates one persistent key. Each `UpdateAsync` callback checks that attempt's stored version and returns `nil` to cancel a write to a newer schema. Otherwise it decodes the current value, including historical formats, preserves unknown fields and applies the change. Migrations and caller transformations are pure and retry-safe.

For durable requests the server selects the store in the binding, for example `serve BuyItem { store: accounts, key: sender.user_id, authorize: authorize_buy, commit: commit_buy }`. The generated receiver passes the validated request and authenticated identity to a server-owned task that can yield on the store update. On each store attempt, the pure transition first looks up the request ID in the authenticated buyer's current record. A matching request returns its recorded outcome, and reusing its ID for a different payload yields a conflict. For a fresh request the transition authorizes and commits against that attempt's snapshot, storing the receipt, successful outcome, debit and grant together in that record. The task replies only after confirmation, including confirmation of an already committed matching receipt. An ambiguous store result leaves acknowledgement pending. The caller retries with the same ID.

The following `BuyItem` fixture specifies an **in-memory** atom transaction. Its success establishes one local publication. Durable acknowledgement uses the separate store transaction above.

Well-formed data alone can't change server state. The atom form of the `serve` binding generates the entry point: it decodes the request, reads the sender's `UserId`, then runs `authorize` and `commit` inside one `transact` on the same snapshot. A denial propagates. On success the entry point returns `Ok` and publishes the new state once, so a panic halfway through the debit publishes nothing. A `Purchase` can't be stored, returned or captured outside that transition, so it can't be replayed against a later snapshot. Receipts are keyed by sender and request id, so a duplicate is refused and two players' ids never collide.

```rust
// shared crate: the wire schema
remote BuyItem {
    request: { item: ItemId, request_id: RequestId }
    limits: { depth: 2, elements: 4, bytes: 64, rate: 5 per 10 s }
}

// server crate: the binding and its two pure functions
serve BuyItem { state: shop, authorize: authorize_buy, commit: commit_buy }

fn authorize_buy(sender: UserId, req: BuyItem.Request, shop: Shop) -> Result<Purchase, Deny> {
    let receipt = (sender, req.request_id)       // a composite Key
    if shop.receipts.contains(receipt) { return Err(Deny.Duplicate) }
    if let price = shop.prices[req.item] {
        if (shop.coins[sender] ?? 0) < price { return Err(Deny.CannotAfford) }
        return Ok(Purchase { receipt, item: req.item, price })
    }
    Err(Deny.UnknownItem)
}

fn commit_buy(p: Purchase, shop: inout Shop) {
    let buyer = p.receipt.0
    let balance = shop.coins[buyer] ?? 0
    shop.coins.set(buyer, balance - p.price)
    shop.inventory.add(buyer, p.item)
    shop.receipts.insert(p.receipt)
}
```

The stage 4 proof covers the composed pure authorize-and-commit transition. For every decoded, rate-admitted request with a fresh sender-keyed receipt, an existing item, an entry price no greater than the buyer's entry balance (default zero) and an entry count for the purchased item (default zero) whose increment fits, the transition must return normally with success and the exact state below. Both a denial and a panic on these inputs violate the obligation. Let `buyer` be the authenticated sender and `price` the entry price for the requested item. Prices, balances and item counts are nonnegative checked `int` values. Each resulting collection must equal its entry value with exactly the following update.

| Collection | Update |
| --- | --- |
| Coins | Set the buyer's balance to its entry value (default zero) minus `price`. |
| Inventory | Set the count for `(buyer, req.item)` to its entry value (default zero) plus one. |
| Receipts | Insert the previously absent `(buyer, req.request_id)`. |

For a free item and an absent buyer balance, the resulting coins map contains the buyer with value zero. Every other key retains its presence and value, including other items owned by the buyer. Prices and all other shop fields stay unchanged. Authorization establishes receipt absence, price and affordability on that snapshot. Overflow and denial publish nothing, including when a bystander's balance would cover the price. Duplicate receipts, missing items and insufficient funds return their specified denials in the authorizer's test order. With those checks passed, an unrepresentable increment panics. Runtime fixtures count publications by `transact`, and the engine binding supplies the trusted sender identity.

## Lowering to Luau and performance

The compiler translates source to source and emits typed Luau. Everything the type system knows is either erased or used to pick a cheaper Luau form.

| Source construct | Luau output |
| --- | --- |
| Record that escapes | Table with its fields, built in one constructor |
| Small record that doesn't escape | Separate locals |
| Payload-free enum | Number constants with stable ids |
| Enum with payloads | `{ tag = n, ... }` table |
| `Option<T>` | The value or `nil`; boxed only where `T`'s own representation may be `nil` |
| `Drained<T>` | A table with an explicit count `n`, so `nil` entries keep their positions |
| Method call on a concrete type | Direct call to a local function |
| Generic function with trait bounds | One body that receives a dictionary per type parameter, holding trait methods and representation flags. `#[specialize]` emits typed copies without dictionaries |
| `dyn Trait` | The value plus its dictionary |
| `inout` parameter | The table itself for records when no other live binding shares it, otherwise a reported copy first; copy-in/copy-out for scalars, or a reported box cell when the caller's unwinding cleanup can read them |
| Failure context | `if` chains with early exits |
| `race`, `sync`, `branch` | Threads driven by the runtime scheduler |
| Units, effects, contexts, proven refinements | Erased |

Release checks follow the [runtime-check rules in Types](#types).

- **Typed output:** every local and parameter gets a Luau type annotation. Ordinary builds omit `--!optimize` and use the host's default. From the first emitter, tests can force level 0, 1 or 2 per generated module. The same release-check rules apply at every level.
- **Native code generation:** whole-module `--!native` is off by default. Once repeatable benchmarks exist, `#[hot]` and profiler results identify individual candidates for `@native`. Compare the same workload with and without native execution on a supported target, including startup and code size, before selecting a release function. The interpreted path must preserve the same behavior.
- **Module layout:** one ModuleScript per source module. Bundling a crate into one script is deferred until measurements show it pays. Dependency cycles are rejected, including cycles through externs.
- **Luau limits:** the emitter budgets for the per-function local, register and upvalue limits (200, 255 and 200), as well as Luau's limits on constants, instructions and nested functions, and splits chunks when needed. Stress fixtures compile with the pinned Luau compiler.
- **Entry points:** select one startup path per realm, either a generated Script or LocalScript or an explicit call from the project's entry script. Both invoke the same runtime entry once and initialize the same crate modules. The build resolves the final Rojo instance tree and checks every emitted module and bootstrap at its physical destination. Server-only code must stay outside client replication, each bootstrap must execute in its declared realm, and every generated require target must be reachable there. Custom locations are valid when they meet these conditions. The bootstrap keeps one root TaskScope per running realm and passes each crate's `init` an `app: AppScope`. This copyable handle permits `app.own(r)` and task submission, and nothing that moves, replaces, closes or joins the root. No initializer can end another's connections, and a task holding the handle can't wait for its own scope. Once closing starts, `own` still hands its value to the closing root, which disposes or closes it before the close finishes. Both `spawn(app)` and `detach(app)` return `Ok(Completion<T>)` on admission or `Err(work)` with all captures intact if root close has begun. Checking admission and registering the task are one scheduler operation. Both forms enforce spawner capture restrictions. Connections and tasks meant to run for the whole session go there. There's no `forget` or `leak`, so `app.own(...)` is the only way to keep something alive forever, and it's easy to search for.
- **Shutdown order:** `game.bind_to_close` in language code registers with the bootstrap, which owns the place's only native `BindToClose` handler for them. On shutdown, it starts every registered handler and waits for all of them to settle, reporting any panic without stopping the others. Registration seals before the first handler starts; a later `bind_to_close` returns an error, and that handler never runs. Then it closes the root. Root close waits for all tasks and protected cleanup and re-raises the first recorded task panic with its original traceback and later panics attached, even if a handler awaited its completion. The native bootstrap catches and reports that close failure with its traceback before returning to the engine. The order covers only handlers registered through the language, and only as far as the engine's 30-second shutdown budget allows; native handlers from other scripts run in parallel, unordered. On a client, the root lasts until the player leaves.
- **Performance gates:** allocations, emitted copies and checks, code size, startup time and frame time on benchmark scenes, compared with roblox-ts output.
- **Runtime core:** the scheduler, Scope, atom, StringBuilder, equality and decoder helpers. Its size is reported but isn't a gate.
- **Error lines:** dev builds embed a line map, and the runtime's error handler rewrites error messages to source lines. Studio's debugger still shows the emitted Luau.

## Verification and formal semantics

Verification has three layers: a mechanised kernel, SMT-checked contracts in `verify` crates, and differential testing of the compiler. Each one states what it assumes.

1. **Kernel:** the surface language desugars into a small kernel. An executable reference interpreter for it exists from stage 1. The [Lean 4 sequential kernel](../formal/README.md) models one lexical frame and proves three properties:
    1. Progress and preservation: well-typed programs don't get stuck.
    2. Effect soundness: runtime effects stay within the declared effects, and context requirements hold.
    3. Resource safety: unique ownership and at-most-once disposal on every execution prefix, and disposal of everything a scope owns when it exits under the unwinding rules.

    The [checked-source replay](../formal/SequentialReplay.md) compares Rust, Luau and Lean on a sequential subset with closed expressions, one plain scope and at most one live local token. Compiler and runtime correspondence remain trusted. The separate [scheduler model](../formal/Scheduler.md) starts at cancellation of a fixed, finite set of children. Scope-wide at-most-once child disposal assumes disjoint initial ownership and fresh host IDs. Close completes given fair dispatch and closer service, eventual engine returns and eventual cleanup completion.
2. **Admitted logic:**
    - `int`: exact integers with range side conditions. Linear integer arithmetic is decidable. Nonlinear integer arithmetic isn't, so it can come back unknown.
    - `number`: sound interval bounds with outward rounding, or Z3's floating-point theory for small obligations. Real-number reasoning never proves facts about doubles.
    - Transcendental functions (`sin`, `exp`) are uninterpreted, with stated bounds.
    - Array lengths and enum tags.
    - From stage 3, `old(account.coins)` in an `ensures` clause denotes the entry value of a scalar field of an `inout` parameter. On normal return, `account.coins == old(account.coins) - price` specifies the exact debit. Contract arithmetic uses the same checked operations and range obligations as the body.
      The current scalar verifier admits straight-line field assignments on flat records of `int` and `bool`, plus scalar expressions and pure conditional expressions. It reconstructs record inputs from the solver model and replays writes through the reference evaluator's exclusive argument slots. The JSON diagnostic gives the first false clause and attaches any other clauses that the same execution falsified.
    - A verified function can lend a whole parameter to a direct, pure, nongeneric unverified dependency function. At that call the solver assigns fresh values to all lent fields and the result, proves the callee's preconditions, and uses the release-checked clauses on normal return. A successful caller report names each callee whose normal return and passing checks are assumptions of the proof. Its JSON `normal_return_assumptions` gives each callee's source file and the byte spans of its checked clauses. A callee panic or rejected return can still terminate execution. The generated wrapper captures each distinct referenced scalar once before invoking the callee. `pristine emit --copy-report` lists the captures and `pristine check-report` lists the retained return checks. Nested field writes, branch-dependent mutation, indirect calls and collection snapshots are outside this verifier fragment and yield unknown.
    - Stage 4 checks normal success for eligible purchase inputs on every path through authorization and commit, including explicit denials and checked arithmetic that can panic. It adds equality to an entry map or set with specified point updates. Map equality includes the key domain and every value, and set equality includes every member. Nested keys use the language's composite-key equality. The verifier admits lookup, map replacement and set insertion for these clauses. This fragment needs no user-written quantifiers.
3. **Outcomes:** proved, refuted, unknown, or timeout. A solver model is replayed through the reference interpreter. If the replay confirms it, it is reported as a counterexample. If the replay fails, for example because an uninterpreted `sin` let the solver pick `sin(0) = 1`, the checker refines and solves again a bounded number of times, then reports unknown. A failed replay never becomes a refutation or a proof. Unknown and timeout fail the build in `verify` crates; elsewhere the obligation becomes the matching runtime check.
4. **Caching:** each result is keyed on the normalised obligation, its semantic dependencies (callee contracts, type definitions, the numeric model) and the solver version and settings. The current compiler caches successful declaration proofs using a conservative source-graph key and reconstructs source locations and conditional assumptions on each run. Incremental effect checking with the same dependency keys remains planned. See [Proof-result cache](compiler-cli.md#proof-result-cache).
5. **Termination:** every loop back-edge and recursive cycle, mutual recursion included, needs a well-founded measure. That is an `int` that stays at or above zero and strictly decreases, or iteration over a collection snapshot that can't be mutated during the loop. An unbounded loop is allowed only in `yields` code that receives from a channel (the scheduler forces a handoff after 64 consecutive non-suspending receives by the task) or calls a guaranteed-suspension primitive (`next_frame()` or `sleep`) on every iteration. A may-yield engine call such as `WaitForChild` doesn't count, since it can return at once. This rules out unbounded busy loops, but a long finite loop can still exhaust the script time budget.
6. **Compiler correctness:** randomly generated well-typed programs run through both the reference interpreter and the generated Luau on Lune, and their results must match.

```rust
// crate fighting: verify = true
pub type Health = number where 0 <= self && self <= 1000
pub enum Hit { Kill, Damage(amount: number where self > 0) }
pub record Fighter { hp: Health, armor: number where 0 <= self && self <= 1 }

pub fn apply(f: Fighter, dmg: number where self > 0) -> (Fighter, Hit)
    ensures result.0.hp <= f.hp
{
    let taken = dmg * (1 - f.armor)
    if taken >= f.hp { (Fighter { hp: 0, ..f }, Hit.Kill) }
    else { (Fighter { hp: f.hp - taken, ..f }, Hit.Damage(taken)) }
}
```

The verifier refutes `Damage.amount > 0` with full armor and positive health and damage. One such input is `f.armor = 1, dmg = 5, f.hp = 10`, which replays through the interpreter as `taken = 0`. Because the crate is `verify = true`, the build fails. A test would only find this if someone thought to try full armor.

**Limits.** Engine behaviour enters only through the correction layer, which is trusted. Interleavings at yield points aren't model-checked. Unknown and timeout are reported as such, never as proofs.

## Crates, capabilities and tests

A crate is the unit of compilation, realm and capability. Tests sit next to the code, and each one names the backend it needs.

**Crates**

```toml
[crate]
name = "combat"
version = "0.3.0"
realm = "server"
verify = false
capabilities = ["reads", "writes", "yields", "remotes", "datastore"]

[dependencies]
shared-types = { path = "../shared-types" }
ui-kit = { git = "https://example.com/ui-kit.git", tag = "v1.2.0" }
```

- **Capabilities** list the effects and API groups a crate may use. They are checked against authority summaries (see Effects and realms), which include registered callbacks and module initialisation, transitively.
- **Modules** are files. Visibility is explicit with `pub`, and module cycles are rejected.
- **Dependencies** come from git or a path, pinned by a lockfile. A package registry is deferred.
- **Semver is checked:** the compiler diffs public signatures, including effects, contexts, authority summaries and persisted schemas. Removing a `pub` item or adding an effect needs a major version. A dependency update that adds a capability needs explicit approval in the manifest.
- **Public guarantee diff.** The compiler generates a readable summary of each exported contract, its preconditions, normal-success obligations and postconditions, and the evidence for each guarantee. It distinguishes proofs under named assumptions, checks enforced at the release boundary, dev-only assertions and trusted promises. Proof assumptions name their release evidence when used for check elision. For an atom `serve` contract, the summary identifies the authenticated endpoint, linked schema, private callbacks and source clauses. The checker proves the same transition the receiver executes. The summary distinguishes its eligible-input and exact-update proof from the trusted sender binding and atom runtime’s rollback and single-publication behavior. Plain bindings report transition evidence as unestablished. Durable bindings identify their host and acknowledgement assumptions separately. The version diff shows removed or changed clauses and changes in evidence. For changed contracts, compatibility requires old preconditions to imply new ones and new guarantees to imply the old ones for previously admitted calls. The diff marks compatibility unestablished when the checker cannot prove it, including on timeout. A clean signature diff alone cannot establish compatibility.
- **Luau packages** (Wally) come in through typed `extern` declarations. Incoming values are decoded into language-owned storage and validated in every build. What an extern promises about its effects, about not retaining values (`borrows`) and about handing over resources uniquely can't be checked, so each such promise is explicitly marked trusted.
- **Macros** are derive macros at first. They run at build time, can only read their input, and are trusted like externs.

**Tests**

From stage 1, each rejection fixture names the exact code and primary source span of each expected diagnostic and sits beside a passing control. The harness fails on acceptance, a different diagnostic or an unexpected extra error. A passing control must compile.

```rust
test "overkill kills" {
    let (f, hit) = apply(Fighter { hp: 10, armor: 0 }, 15)
    assert f.hp == 0 && hit == Hit.Kill
}

property "damage never raises health" (f: Fighter, dmg: number where self > 0) {
    assert apply(f, dmg).0.hp <= f.hp
}
```

- **Inline `test` blocks** are removed from release builds.
- **`property` tests** run alongside inline tests with `pristine test FILE_OR_PROJECT [--seed U64] [--backend reference|lune]`. The default seed is 1. Both backends receive the same input sequence and evaluate the body during generation and shrinking. Release modules omit the runner and generated inputs.
- Each parameter or nested record field gets a finite candidate list. Supported leaves are `()`, `bool`, `string`, `int`, `i32`, `u32`, finite `number`, measured numbers and numeric refinements. A property parameter may use a named interval or a one-sided comparison such as `number where self > 0`. Numeric lists include both admissible endpoints and their immediate inward neighbors when distinct. Binary64 lists include signed zeros, unit magnitudes and subnormals where admitted. A seeded generator adds numeric samples and short strings. Each leaf visits its entire list in descending rank, wrapping shorter lists, followed by 32 seeded combinations. A property with no leaves runs once.
- Shrinking visits parameters left to right and record fields in declaration order. It tries lower-ranked candidates for one leaf at a time, accepting the first that reproduces the original failure on that backend. It repeats full passes until none succeeds. Numbers rank by absolute value, with negative values first on ties (including signed zero). Strings rank by UTF-8 byte length then lexicographically, and false precedes true. The reported input is minimal under these single-leaf changes within the generated lists. Other values or simultaneous changes can produce a smaller counterexample. Replay the printed command against the same source and compiler version.
- Bodies use the ordinary checker with an empty invocation-effect budget. Resource acquisition and latent authority are rejected. Generators cover concrete, transparent value records recursively. Collections, enums, recursive records, handles, resources and callable parameters have no generator.
- **Doc tests:** code in doc comments compiles and runs.
- **Backends:** a test runs on `lune` (pure logic and mocks) or `studio` (engine behaviour). Lune mocks don't reproduce replication, physics, rendering or client input.
- **Engine mocks** are effect handlers chosen at build time:
    - a virtual clock, so `sleep` advances instantly in a deterministic order
    - an in-memory DataStore that can replay `UpdateAsync` retries
    - fake Players and a minimal in-memory Instance tree
    - a seeded random number generator

    Release builds resolve these effects to engine implementations. Protected operations go through the designated adapters.
- **`studio` tests** run in Studio through MCP, or headless through Roblox's Open Cloud Luau execution API, which can't cover client input or rendering.
- **Resource and cancellation tests** count acquisitions, disposals, waiter registrations and cancellations through runtime hooks.

## Designing for agents

Agents have never seen this language, so it has to be learnable from context and has to correct them fast. Every feature is weighed against the mistakes agents will make before the compiler teaches them.

- **Familiar syntax:** close to Rust, which has lots of training data, but with no lifetimes, no `unsafe` and no macro_rules. Verse ideas keep Rust-shaped spelling: `if let x = f[y]` rather than `if (X := F[Y])`.
- **One way to do things:** no implicit conversions, no overloading, and one formatter with no options. Bans with a cost, such as no shadowing and no `_` on same-crate enums, are provisional.
- **A spec that fits in context:** the kernel spec plus the standard-library index, within the 40k-token target. Each crate also publishes a generated API summary for agents to read.
- **[Basics index](compiler-cli.md#find-a-working-example):** a searchable entry for each common task gives its package, signature, effects and a minimal example, from collection iteration to mounting a view or updating a stored key. An optional exact-duplicate lint points to both copies and leaves extraction to the author.
- **Worked examples** cover the choices agents face most: failure versus `Option`, `Result` or panic; where a Scope lives; which Instance fact to check; how to write an authorizer.
- **Diagnostics an agent can act on:**
    - JSON output with stable error codes and machine-applicable suggested edits, including missing effects up the call chain and moving yielding work out of a no-yield callback
    - verifier counterexamples as concrete values, already replayed
    - an `explain <code>` command
    - hints for habits from other languages ("this is Rust's `Option::unwrap`; here use `x[]` in a failure context")
- **Typed holes:** `todo` compiles in dev builds and reports the expected type, the effects and context allowed at that point, and the candidate values in scope.
- **Limited macros:** derive macros only at first, with an `expand` command. Macros that invent new syntax hide code from agents and reviewers.
- **Fast incremental checking:** target under a second for type and effect checks on a warm cache (not yet measured).
- **Evaluation:** a fixed task corpus runs in roblox-ts and in the language. It measures task correctness, defects that escape to QA, unnecessary edits and time to a passing build. First-pass compile errors alone would reward a compiler that accepts bugs. Stage 1 uses the [pure debit task and four-trial pilot](../evaluation/debit/README.md#independent-trials). Later stages add character replacement, replicated-object arrival, duplicate event registration, DataStore retries and server authorisation.

## Build order

Ship tested increments as their exit checks pass. The [acceptance tests](acceptance-tests.md) give the full exit criteria and schedules for each stage. Start the scalar verifier as soon as the pure core runs, independently of Stage 2 engine integration. Begin with bounded integer arithmetic, scalar entry values, counterexample replay and the debit fixture. Extend verification to collections and engine boundaries as those features land. Lean mechanisation follows the executable semantics and compiler fixtures.

Run tests and paired agent benchmarks from the first release. Pin the model, settings, tool versions, prompt, starter and cases for each comparison. Repeat clean runs and report correctness and time to passing alongside the run count and spread.

1. **Pure core and executable semantics.** Build the pure language, interpreter, Luau emitter and Lune test runner. Generated pure programs must agree under differential testing.
2. **Effects, bindings and resources.** Add authority and realm checks, engine bindings, ownership and the scheduler. Closing a scope with a child held in a DataStore call must keep ownership live until the call returns and cleanup runs exactly once.
3. **Refinements and verification.** Extend scalar verification to units, refinements and broader contracts. In release, optimized Luau and the reference interpreter must both panic when an increment guarded only by an advisory precondition overflows.
4. **Roblox contracts.** Add remote bindings, scene diagnostics, assets, persisted schemas and config. Retrying a confirmed purchase after a lost reply on a fresh server must return the recorded outcome with exactly one debit and grant.
5. **Formal layer.** Mechanise the sequential kernel in Lean, then the scheduler transitions. Prove the [named safety and liveness theorems](#verification-and-formal-semantics) with their assumptions listed.

Deferred until a measured task needs them: Parallel Luau and `desync`, attribute macros, a package registry, replicated atoms, and bundling a crate into one script. Portable proof files are also deferred. The readable guarantee summary ships with the crate.

## Risks and open questions

| Unresolved risk | How to assess it |
| --- | --- |
| Agents may struggle with unfamiliar syntax and the combined annotation load | Use the paired task corpus from stage 1. Drop rules that add work without preventing defects. |
| Runtime checks and copies may cost too much in hot code | Compare benchmark scenes with roblox-ts and inspect the emitted check and copy reports. |
| A trusted binding may describe engine behavior incorrectly | Exercise the pinned binding in Studio and name the assumption in the [adapter boundary](#adapter-boundary). |
| SMT proofs may be slow or inconclusive | Track unknown results under the verifier's time budgets and dependency-keyed cache. |
| The compiler, tooling, mocks and proofs may exceed the implementation budget | Ship each tested stage independently. |

**Open questions**

- Should `writes` split into atom writes and Instance writes?
- How do crates map onto Parallel Luau actors, once `desync` returns?
- Replicated state: language-level replicated atoms (as charm-sync does), or a library?
- Working name for the language.
