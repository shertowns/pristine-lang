# Concurrency, resources, and channels

Back to the [CLI and guide index](compiler-cli.md).

## Source-owned tasks

A function with an omitted return type returns unit. A local owner created by
`let tasks = TaskScope.new()` or `var tasks = TaskScope.new()` requires
`uses yields`. Submit work with `spawn(tasks) { ... }` and consume the owner
with `join(tasks)` or `close(tasks)` in its declaring block. Join waits for
completion. Close requests cancellation and waits for cleanup. An exceptional
exit closes each still-owned scope before propagating. Task bodies support
bound completions such as `let done = detach(tasks) { read_setting() }`, discarded completions, immutable task captures and immediate task-body
`defer { ... }` blocks. Task and cleanup calls use the enclosing function's
effect allowance, with `awaits` excluded.

`sleep(seconds)` takes a nonnegative, finite duration in seconds and requires
`yields`. The duration can be a `number` (including fractional seconds) or an
`int`. For a quarter-second sleep, write `sleep(0.25)`. Passing a `number<s>` to this API is a type error.
Zero seconds still suspends until a later scheduler turn. A negative duration panics with `R0002`. The reference scheduler advances its virtual clock
to the earliest deadline when its ready queue empties. Executable Lune and
linked place targets use the platform timer. A standalone module that calls
`sleep` uses `Tasks.host(enqueue, observe, timer)` with an optional observer. The timer receives the duration and a wake callback and returns a
synchronous disconnect function. Cancellation disconnects the timer and queues
one resumption for cleanup.

A structured group requires `uses yields`. For example, `let first = race { a() } { b() }` binds one result, and `let (x, y) = sync { a() } { b() }` binds both in source order. Two or more arms are supported. A value-position `sync` can also produce a copyable tuple. For an owned result, bind the owner in the group's declaring block and consume it there. Arms can return a local resource, scope, owned record, or optional token. A `branch { ... }` has a unit body and belongs to the enclosing function or task activation, including when started inside a conditional.

A group waits for every arm's cleanup. A race picks the earliest source arm completing in a tied scheduler step. The scheduler retains produced results until delivery and releases abandoned owners, including the selected winner if cleanup or cancellation prevents delivery. Joined arms may share scalar mutable bindings for reading or give one arm exclusive access. Background branches require immutable value captures or explicit ownership transfer. Compound mutable places and arbitrary affine result containers require further lowering.

A standalone generated Luau module containing scopes exports
`module["$setTaskHost"](Tasks.host(enqueue))`. The caller installs the host
before invoking a task-using export. Load the ABI in `crates/pristine/src/tasks.luau`
once per scheduler and share the host across modules. The enqueue function
must queue callbacks in FIFO order for a later turn, including callbacks
queued from inside a task. Call task-using exports from a yieldable coroutine.
Lune executable targets install a host with `@lune/task.defer`. A linked
Roblox place initializes one host in its root ModuleScript using `task.defer`
and passes it through the realm's module state.

The Rust reference backend schedules child entry and drain resumptions on one
FIFO queue across nested scopes and function calls. A nested block can submit
to an enclosing owner. A close skips children that have yet to enter. A child
already waiting at a join checks cancellation after the joined scope drains.
Task defers run in reverse registration order before the task releases its
still-open owners. Reference diagnostics expose the first panic after draining.
Luau also retains attached cleanup panics and tracebacks.

## Source resources and cleanup

Inside a block, `resource { deinit { ... } }` registers an anonymous synchronous
resource with that block's owners. Its destructor can read live local places
and call helpers within the enclosing read/write effect allowance. It cannot
yield, acquire resources, or escape the block. When registered directly in a
task body, it runs after task defers, in reverse order with the other owners.
The inout cleanup fixture uses this destructor on panic and a task-body
`defer` on cancellation. Named fieldless token destructors have no lexical
access to their constructor's caller.

Declare a fieldless token before its use. A synchronous finalizer may read or
write. An async finalizer carries its cleanup effects, including an implicit
`yields`. Its declared authority must cover the helpers it calls.

```pristine
resource Token { deinit { assert true } }
resource Lease { async close uses io(datastore) { assert true } }

fn finish(tasks: TaskScope<io(datastore)>) uses yields, io(datastore) {
    join(tasks)
}

fn run() uses yields, io(datastore) {
    let tasks = TaskScope<io(datastore)>.new()
    let fresh = Lease.new()
    let lease = move fresh
    tasks.own(lease)
    finish(tasks)
}
```

A named `resource` can store a `Completion<T>` for its destructor. Declare
each field before the destructor, followed by a comma. Pass the fields to
`.new(...)` in declaration order. The constructor evaluates each argument
once, and the destructor reads the captured value by its field name.

```pristine
resource ShutdownWait {
    finished: Completion<()>,
    async close uses awaits {
        assert match finished.await() { Done(_) => true, Cancelled => false, Panicked(_) => false }
    }
}
```

Inside a registered `game.bind_to_close` handler,
`let waiter = ShutdownWait.new(finished)` followed by `close(waiter)`
waits for the task outcome. Transferring `waiter` to `app.own` raises
`E0232` because root cleanup runs after the handlers settle. Constructing
this resource in a spawned task raises `E0222` because unwinding could
invoke the awaiting destructor.

A token moves through `let other = move owner`, `scope.own(owner)`, or a
direct call to a concrete, unit-returning helper with one by-value owner
parameter. Use `dispose` for a synchronous token or ordinary `Scope`, and
`close` for an async token. A TaskScope accepts either `join` or `close`.
The checker charges the cleanup bound on acquisition and on entry to the
receiving helper, including when a scope has zero tasks. A token retains its
destructor’s declared context guarantee. For example, a frame function cannot
acquire a token with a serial-only destructor because a panic may release it.
A plain TaskScope
allows `yields`. An ordinary Scope allows `reads, writes` and accepts
synchronous resources whose cleanup is valid in no_yield context. Both kinds
of scope release their resources in reverse
order of transfer. An unconsumed local, a second move, or a copy
is a compile error. Transfer the owner in its declaring block.

Finalizers run on panic, cancellation and `try` propagation. If cleanup
panics, later releases still run. Reference diagnostics retain later panics
in `attached`, available in JSON and through the Rust API. Generated Luau
retains the panic tree and traceback. `Module::resource_counts()` exposes
acquisitions and finalizer attempts by generated symbol in the reference
backend. A Luau host can observe the same events with the optional second
argument to `Tasks.host(enqueue, observe)`. It receives the symbol and
either `"acquired"` or `"released"`.

General resource fields, returning tokens from functions, and moving an
outer owner in alternative branches require further lowering. The checker
preserves ownership through nested types and rejects unsupported moves.
A synchronous finalizer rejects registration through a direct helper as
well as indirect calls whose registration behavior is unknown.

The resource fixture includes a Rojo place whose owner and cleanup helper
compile into separate ModuleScripts. Run its reference, strict Luau and
optimized split-module checks with `cargo test -p pristine --test resources`.

## Channels and oneshots

`let (tx, rx) = channel<T>()` creates a copyable sender and a single receiver.
`oneshot<T>()` creates a sender that must be sent or disposed exactly once.
Send, receive, finish, and abandonment require `writes`. A send runs
synchronously, including when a waiting reader wakes. A callback declared
`uses writes in no_yield` can send. A receive also requires `yields`, checks
cancellation, and shares its 64-ready-receive budget with the task's helper
calls and other receivers. A suspended receive takes its item after resumption.

A successful `tx.send(value)` returns `Ok(())`. A sealed receiver returns
`Err(value)` with ownership intact. `rx.finish()` consumes the receiver.
For a channel, bind its result and use `for item in drained { ... }` to consume
the counted queue in FIFO order. A oneshot finish or a receive returns
`Option<T>`, preserving the difference between abandonment and a sent `None`.

Direct helpers accept `Sender<T>`, `Receiver<T>`, `OneshotSender<T>`, and
`OneshotReceiver<T>`. The checker tracks consuming operations in the owner's
declaring block. For a leaf resource token or `Option<Token>`, match send and
receive results, consume the drained queue, and close or dispose every token.
The owner's cleanup effects apply to exceptional exits as well. A scope or
receiver nested in a payload is rejected. Copyable senders can cross callback and helper boundaries. Transfers of
arbitrary resource-bearing records still require further ownership support.

`let next = move rx` transfers an endpoint's cleanup obligation. Dropping
the old binding leaves the moved handle usable. A copied ordinary sender can
outlive its receiver and return a rejected payload. In the Luau task ABI,
`host.captureWork(handles, function(ctx, moved) ... end)` moves the listed
handles before submission and passes their replacement handles to the task.
The same `work.drop()` releases remaining captures on rejection, pre-entry
cancellation, or task exit. Receiver cleanup releases queued tokens. After a
receive or finish, the recipient owns the transferred payloads independently.

