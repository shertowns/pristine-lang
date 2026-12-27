# Run linked places with two clients

Use [the linked runner](../tools/linked-runner.luau) to exercise a trusted local place in a fresh Lune process. It loads the actual server and client boot scripts, the root modules they require, and their dependencies. Each client has its own environment, module cache and player identity. RemoteEvents use the emitted wire codecs. Delivery is immediate by default. A scenario can explicitly queue and release messages.

## Replication at startup

[ReplicatedFirst](https://create.roblox.com/docs/reference/engine/classes/ReplicatedFirst) can start the client before its events arrive. A linked client waits for the `ReplicatedStorage.Remotes` folder and the RemoteEvents used by the compiled client. The root module checks their classes before running application initializers. Already present objects require no wait. Missing objects share one 30-second [WaitForChild](https://create.roblox.com/docs/reference/engine/classes/Instance#WaitForChild) budget. An exhausted budget or wrong class fails startup. Unused remote declarations need no instance. After startup, send and subscribe operations still work in `no_yield` code.

The linked runner supplies the instance tree immediately. A separate [replication fixture](../crates/pristine/tests/fixtures/remotes/place.luau) suspends module loading for each object and checks ready, late, missing, expired and wrong-class paths across six configurations.

## Run the steering scenario

From the repository root with Rojo 7 and [Lune 0.11.2](../tools/setup-lune.sh) installed, build the release place and run the [steering assertions](../crates/pristine/tests/fixtures/steering/place.luau).

```sh
cargo build --locked --release -p pristine
scratch=$(mktemp -d)
target/release/pristine build examples/dive-steering/server \
  --client examples/dive-steering/client \
  --rojo examples/dive-steering/dive.project.json \
  --release --optimize 2 -o "$scratch/dive.rbxlx"
tools/.bin/lune run tools/linked-runner.luau "$scratch/dive.rbxlx" 2 \
  crates/pristine/tests/fixtures/steering/place.luau
```

The runner accepts `PLACE.rbxlx LEVEL SCENARIO.luau [ARG ...]`. Match the level to the emitted `--optimize` setting. The fixture uses players 17 and 23. Expect four simulated blockcasts, a correction to each player, and no new correction after shutdown.

For the [purchase scenario](../crates/pristine/tests/fixtures/transactions/linked/place.luau), assemble the server adapter and the [original transaction](../crates/pristine/tests/fixtures/transactions/purchase.pr) in a temporary project. The request contains only an item and request ID. The server takes the buyer from the connection and the price from the shop. The elevated test rate limit supports local benchmark batches.

```sh
scratch=$(mktemp -d)
fixtures=crates/pristine/tests/fixtures/transactions
cp -R "$fixtures/linked" "$scratch/shop"
cat "$fixtures/purchase.pr" >> "$scratch/shop/server/src/lib.pr"
target/release/pristine build "$scratch/shop/server" \
  --client "$scratch/shop/client" --rojo "$scratch/shop/shop.project.json" \
  --release --optimize 2 -o "$scratch/shop.rbxlx"
tools/.bin/lune run tools/linked-runner.luau "$scratch/shop.rbxlx" 2 \
  "$fixtures/linked/place.luau"
```

The purchase case checks replayed IDs across buyers, old snapshots, denials, rollback and listener cleanup. Run `cargo test --locked --test dive_steering --test linked_runner` with the [pinned analyzer](../tools/setup-luau-analyze.sh) installed to rebuild both scenarios for development and release at levels 0, 1 and 2, analyze every generated script and exercise failure controls.

## Test delayed messages and reloads

After building the shop above, run the [queued purchase scenario](../crates/pristine/tests/fixtures/transactions/linked/queued.luau).

```sh
tools/.bin/lune run tools/linked-runner.luau "$scratch/shop.rbxlx" 2 \
  "$fixtures/linked/queued.luau"
```

The first player buys one item, a duplicate request loses its reply, and the player reconnects before the original receipt arrives. A simulated save fails and a later confirmation supplies the committed snapshot for reload. The restored shop rejects another debit for the same purchase. The expected balances are 6 and 20.

Set `queued = true` in the scenario table to enable `ctx.queue`. The queue snapshots the wire bytes at send time. IDs start at one in insertion order. Each callback runs synchronously. A delivery advances the simulated tick to that event’s due time. For equal times, the lower ID goes first.

- `ctx.queue:peek()` returns the next ID, remote, user ID and session generation in delivery order, or `nil` when empty. It leaves the queue unchanged. Use this to drain periodic traffic without assuming fixed event numbers.
- `ctx.queue:delay(id, ticks)` adds a positive integer delay. `duplicate(id)` enqueues a copy due now. `drop(id)` discards pending work explicitly.
- `ctx.queue:deliver(id, remote, userId)` checks the next ID, endpoint and player before invoking the callback. `ctx:restart(index)` boots a fresh client for the same user. A delayed response still targets its original session.
- `ctx.queue:completion(name, fn)` queues a fixture callback. Deliver it by ID and name with no player. Capture the intended snapshot in the fixture. The simulator makes no storage calls.

Queued transcripts add `schedule` with ordered actions, payload hashes, client generations, the current tick, pending count and an action digest. On failure, `pending_ids` identifies work still in the queue. Unknown IDs, unexpected recipients, out-of-order deliveries, exceeding the action limit or a nonempty queue at completion fail the run. Replay the same command with the same files to compare `schedule.actions` and the resulting state. The action digest covers the event trace only.

The default limit is 512 recorded actions. A queued Luau scenario with `run(ctx, args)` can set `scheduleLimit` to an integer from 1 to 4,096. Count both queueing and delivery, plus drops, delays, duplicates and restarts. An overflow fails the run even if a callback catches the error. The separate `traceLimit` controls how many remote events are included in the report. Scripted JSON schedules retain their 256-instruction and 512-action limits and reject `scheduleLimit`.

## Consume a transcript

Require exit zero, one JSON object, `schema_version == 1`, `outcome == "passed"`, `completed == true`, `shutdown == true` and the expected scenario name and result. Treat absent or truncated output as failure. The runner records the requested level, the two player IDs, loaded scripts per realm, request and response counts, and the scenario's own result. Optional `events` list the direction, remote, sender or recipient ID, byte count and whether shutdown had completed. The `omitted` count records traffic beyond the trace limit.

Invalid input, a failed assertion, a skipped shutdown, a suspended scenario or an invalid result produces a nonzero exit. Inspect `error.message` and, when available, `error.realm`, `error.player`, `error.script` and `error.line`. Precision `generated_luau` means an emitted chunk location supplied by Luau. `generated_stack` identifies the nearest available generated frame, which can be a cleanup or rethrow site. `unavailable` means there is no generated line. These lines refer to the Luau in the place. The runner does not infer a Pristine source location.

## Add a scenario

Supply a Luau file returning a table with a name and a synchronous `run(ctx, args)` function. Use the existing place conventions, with `ServerScriptService.Boot` and `ReplicatedFirst.Boot` each requiring its root module first. Additional command-line arguments are strings starting at `args[1]`.

- `players` optionally sets two distinct integer IDs. The default is `{1, 2}`. `traceLimit` defaults to 64 and can be zero.
- Optional `setup(ctx, args)` runs before bootstrap and receives the same scenario arguments as `run`. Add scenario-specific services to `ctx.services`, globals to `ctx.globals`, and mock instances through `ctx:instance(object)`. The scenario can use the provided `roblox` library for engine values.
- Optional `client(ctx, index, player)` runs before each client bootstrap, including restarts. Return `{services = {...}, globals = {...}}` to override shared defaults for that client only. For example, return a client-specific `Players` view with `LocalPlayer = player` and an `Instance` constructor that records this player's UI. The runner still owns `game`, `task`, `require`, `typeof` and the module cache.
- `ctx.server` and `ctx.clients[1..2]` expose the loaded root APIs. `ctx.players[1..2]` are the corresponding player objects. The host supplies the player argument to each server callback. Use `ctx:send(index, remoteName, buffer)` to inject a malformed request from a specific client.
- Call `ctx:shutdown()` exactly once to drain the server's registered close hook and assert that its remote listeners disconnected. Check post-shutdown behavior before returning a nonempty JSON-compatible table summarizing the assertions.

Use separate invocations for public and private cases. Pin the runner, scenario, tools and assertions outside the submission workspace when scoring. Keep a process timeout in automation. Live transport, Studio scheduling, real client teardown and persistence require separate validation.

Diagnostics from the scenario are buffered until the run ends and then written to standard error. The runner limits logs to 64 KiB with a truncation notice. This keeps the JSON report separate and prevents I/O from suspending a synchronous callback.

### Virtual time and player sessions

By default, the runner rejects host timers and deferred tasks. A trusted scenario can select `virtualTime = true` to run production `detach`, `sleep`, cancellation and close handlers under a local clock. The [automatic replication test](../crates/pristine/tests/fixtures/replica/auto.luau) uses this to drop an early request and wait for recovery without sleeping in real time.

- `ctx:clock()` starts at zero and supplies `os.clock` in each realm. `ctx:advance(seconds)` runs all due callbacks in deadline order, breaking ties in submission order. A zero advance drains only current work. Network queue ticks remain independent.
- Call `ctx:wait(seconds)` inside a virtual task to model a slow service. It suspends only that caller until its deadline. Other workers continue. Use `advance` and `runTask` only from the scenario driver. A nested call could move the clock backwards.
- `ctx:runTask(fn, ...)` runs a yielding operation to completion, advancing at most 30 simulated seconds. The runner uses it for the server shutdown hook. A stalled operation, unconsumed server timers, suspended work or exceeding 4,096 queued or 16,384 executed callbacks makes the run incomplete. Ending a client session discards that session’s tasks. Virtual shutdown retires clients before running the yielding server hook, so client heartbeats cannot enqueue requests during shutdown.
- `playerServices = true` supplies an isolated `Players` service, deterministic GUIDs and initial connected player objects. Set `ctx:presence(index, state)` or call `ctx:leave(index)` to model loading and departure. With queued delivery, `ctx:restart(index)` removes the old player and boots a new client with the same user ID and a fresh object. `ctx:signal()` makes a fixture-owned signal with `Connect`, `fire` and `empty`.
- Both options affect only this runner. A real place still uses Roblox services, scheduling and entropy.

## Replay an adversarial delivery schedule

Use the [checked driver](../tools/linked.py) for scripted runs. It sets an external deadline, launches a fresh Lune process and checks the ordered transcript independently. The [qualification command](../tools/benchmarks/delivery.py) assembles the server with the frozen lease function in the evidence directory. It leaves the original source files alone.

```sh
cargo build --locked --release -p pristine
python3 tools/benchmarks/delivery.py target/release/pristine target/delivery --quick
f=crates/pristine/tests/fixtures/delivery
python3 tools/linked.py target/delivery/control/release-2.rbxlx 2 \
  "$f/scripted.luau" "$f/schedules.json" save
```

Omit `--quick` to compare all six configurations. The [fixture](../crates/pristine/tests/fixtures/delivery/scripted.luau) exposes pure state projections after each action. The original seven [schedules](../crates/pristine/tests/fixtures/delivery/schedules.json) cover late replies, a readiness burst and reconnect, failed and confirmed saves, a dropped receipt, teardown and both lease completion orders.

Two [recovery schedules](../crates/pristine/tests/fixtures/delivery/recovery.json) add a persisted write whose caller observes failure and a worker that reacquires its own expired job. The first requires silence until storage is read again, then one credit and one reply after redelivery. The second rejects the old attempt and a different worker presenting the current epoch. The harness checks 12 expected failures from 11 distinct faults per configuration. Each must fail at its designated instruction. Two change private copies of the simulated transport. The others change one Pristine decision each.

To replay the deliberately misrouted receipt, use the argument vector from the trusted local report. This particular example should exit with status 1 both times and identify `recipient` in `error.instruction.label`.

```sh
python3 - <<'PY'
import json, subprocess
from pathlib import Path
row = json.loads(Path("target/delivery/last_caller/release-2-drop.json").read_text())
run = subprocess.run(row["replay"]["argv"], capture_output=True, timeout=20)
again = json.loads(run.stdout)
assert run.returncode == 1 and again["replay"]["matches"]
print(again["error"]["instruction"])
PY
```

The fingerprint covers the place, scenario, entire schedule file, checked driver, Luau runner, Lune binary, case name, level and deadline. Edited inputs fail with `stale_replay` before launch. A different observation on identical inputs yields `outcome: "diverged"` and the one-based `replay.first_divergence.index`. A summary mismatch identifies `operation: "summary"` even when the run ended early. A successful run requires a zero exit, `completed`, `shutdown`, no pending or omitted events and at least one passing expectation. A matching replay of an intended failure remains a failure.

### Define a script

Each case has a `steps` array of at most 256 instructions. Each instruction is an array starting with an operation name followed by strings, booleans or exact integers. The selected case must fit in 64 KiB. The runner caps transport actions at 512. The default timeout is ten seconds. Use `--timeout` to select a positive number of seconds up to 120.

Set `queued = true` and supply `start(ctx, case)` in place of `run`. Return a table with these entries.

- `actions` maps an operation name to a fixed-arity function. It may send a request or capture a simulated completion. Keep all queue manipulation in explicit instructions.
- `observe()` returns a new nonempty JSON-compatible state snapshot. The driver records it after every instruction.
- `checks` maps an expectation name to a function of that state. It returns an array of scalar observations. For example, `["expect", "latest", 20, 0]` requires the projection named `expect` to return `{20, 0}`. The label identifies the intended checkpoint.
- Optional `restart(index, newClient)` attaches fresh fixture state to the replacement client.

Built-in instructions are `["deliver", id, remote, userId, optionalLabel]`, `["delay", id, ticks]`, `["duplicate", id]`, `["drop", id]`, `["restart", index]` and `["shutdown"]`. For a host completion omit both user ID and label. The simulated transport disconnects the retiring client's endpoints on restart and at scripted shutdown. The production client runtime has no native shutdown hook. An isolated server, two simulated clients and deterministic storage responses cannot establish live network or storage behavior.
