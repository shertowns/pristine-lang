# Run linked places with two clients

[The linked runner](../tools/linked-runner.luau) loads an `.rbxlx` place into a fresh Lune process. Two clients and one server have isolated environments, module caches and player identities. RemoteEvents use emitted wire codecs and deliver immediately unless queued.

## Replication at startup

[`ReplicatedFirst`](https://create.roblox.com/docs/reference/engine/classes/ReplicatedFirst) can start before replication completes. Before initialization the client waits for `ReplicatedStorage.Remotes` and every used `RemoteEvent`. A wrong class or exceeding the shared [30-second wait](https://create.roblox.com/docs/reference/engine/classes/Instance#WaitForChild) fails startup.

Unused remotes need no instance. After startup, send and subscribe stay `no_yield`. The runner mounts the tree immediately. [Startup tests](../crates/pristine/tests/fixtures/remotes/place.luau) cover the wait paths.

## Run the steering scenario

Run from the repository root with Rojo 7 and [Lune 0.11.2](../tools/setup-lune.sh).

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

In `lune run tools/linked-runner.luau PLACE.rbxlx LEVEL SCENARIO.luau [ARG ...]`, match `LEVEL` to `--optimize`. Expect four blockcasts, separate corrections for players 17 and 23 and none after shutdown.

For the [purchase scenario](../crates/pristine/tests/fixtures/transactions/linked/place.luau), append [`purchase.pr`](../crates/pristine/tests/fixtures/transactions/purchase.pr) to a temporary copy. Expect balances of 2 and 20.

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

Run `cargo test --locked --test dive_steering --test linked_runner` (with the [pinned analyzer](../tools/setup-luau-analyze.sh)) to verify dev/release across `-O0/-O1/-O2`.

## Test delayed messages and reloads

Reuse `$scratch/shop.rbxlx` above. With queued delivery, expect balances of 6 and 20.

```sh
tools/.bin/lune run tools/linked-runner.luau "$scratch/shop.rbxlx" 2 \
  "$fixtures/linked/queued.luau"
```

Set `queued = true` to snapshot wire bytes at send time. IDs start at 1. Delivery advances to the due tick, breaking ties by lower ID. Callbacks run synchronously.

| Call | Effect |
|---|---|
| `ctx.queue:peek()` | Return the next `{id, remote, userId, generation}` or `nil`. |
| `ctx.queue:delay(id, ticks)` | Defer by a positive integer. Use `duplicate(id)` for a copy due now or `drop(id)` to discard. |
| `ctx.queue:deliver(id, remote, userId)` | Verify the next ID, remote and recipient before delivery. |
| `ctx.queue:completion(name, fn)` | Queue a host completion. Deliver with `(id, name)`. |
| `ctx:restart(index)` | Restart the client. Delayed replies still target its old session. |

A transcript's `schedule` records actions, payload hashes, client generations, tick, pending count and action digest. On failure check `pending_ids`. Unknown IDs, wrong recipients, out-of-order delivery, overflow and pending work at exit fail the run.

For `run(ctx, args)`, `scheduleLimit` defaults to 512 actions and allows 4,096. Catching overflow cannot make a run pass. Scripted JSON rejects this override and caps at 256 instructions and 512 actions. `traceLimit` caps reported events at 64 by default. Zero disables event recording.

## Consume a transcript

Require exit `0` and one JSON object with `schema_version == 1`, `outcome == "passed"`, `completed == true`, `shutdown == true` and the expected `name` and `result`.

On failure read `error.message` and optional `realm`, `player`, `script`, `line` and `precision`. Locations refer to emitted Luau with precision `generated_luau`, `generated_stack` or `unavailable`. Logs go to stderr up to 64 KiB.

## Add a scenario

Return a table with `name` and synchronous `run(ctx, args)`. Both `ServerScriptService.Boot` and `ReplicatedFirst.Boot` must require their root modules first. Extra arguments start at `args[1]`.

1. Optionally set `players` to two distinct integer IDs. The default is `{1, 2}`.
2. Before bootstrap, use `setup(ctx, args)` to populate `ctx.services`, `ctx.globals` and `ctx:instance(obj)` with the `roblox` library.
3. Before client bootstrap or restart, `client(ctx, index, player)` can return local `services` and `globals`. The runner owns `game`, `task`, `require`, `typeof` and module caches.
4. Use `ctx.server`, `ctx.clients[1..2]` and `ctx.players[1..2]`. Inject raw payloads with `ctx:send(index, remoteName, buffer)`.
5. Call `ctx:shutdown()` once to drain the close hook and verify listener cleanup. Return a nonempty JSON-compatible table.

Keep runner, scenario and assertions outside untrusted workspaces and set external process timeouts. Live transport, Studio scheduling, real client teardown and persistence require separate validation.

### Virtual time and player sessions

Set `virtualTime = true` for [deterministic timers](../crates/pristine/tests/fixtures/replica/auto.luau), cancellation, `detach` and close handlers. Clients retire before the server close hook.

- `ctx:clock()` supplies `os.clock`. `ctx:advance(seconds)` drains callbacks by deadline then FIFO. `ctx:wait(seconds)` suspends one virtual task.
- `ctx:runTask(fn, ...)` drives a yielding call or shutdown for up to 30 simulated seconds. Call `advance` and `runTask` only outside virtual tasks.
- Allow 4,096 queued and 16,384 executed callbacks. Stalls or leftover server timers fail the run.

Set `playerServices = true` for isolated `Players`, deterministic GUIDs, `ctx:presence(index, state)`, `ctx:leave(index)` and `ctx:signal()` with `Connect`, `fire` and `empty`. Restarting replaces the player.

## Replay an adversarial delivery schedule

[The replay driver](../tools/linked.py) checks transcript order and enforces a deadline of 10 seconds by default. Set `--timeout` up to 120 seconds. Build the [delivery fixtures](../tools/benchmarks/delivery.py) first.

```sh
cargo build --locked --release -p pristine
python3 tools/benchmarks/delivery.py target/release/pristine target/delivery --quick
f=crates/pristine/tests/fixtures/delivery
python3 tools/linked.py target/delivery/control/release-2.rbxlx 2 \
  "$f/scripted.luau" "$f/schedules.json" save
```

Omit `--quick` to check six optimization profiles, [base](../crates/pristine/tests/fixtures/delivery/schedules.json) and [recovery](../crates/pristine/tests/fixtures/delivery/recovery.json) schedules and 12 injected faults. The following replay should exit `1` with `instruction.label == "recipient"`.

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

Changes to the place, scenario, schedule, driver, runner, Lune binary, case name, level or timeout produce `stale_replay`. If behavior changes, check `outcome == "diverged"` and the one-based `replay.first_divergence.index`. A matching failure still exits nonzero.

### Define a script

Put instructions in `steps` as arrays of `[op, ...args]` with strings, booleans or exact integers. Each selected case allows 64 KiB, 256 instructions and 512 transport actions.

Set `queued = true`. Return these fields from `start(ctx, case)`.

| Field | Role |
|---|---|
| `actions` | Fixed-arity functions send requests or queue completions. Keep queue operations in instructions. |
| `observe()` | Return a nonempty JSON-compatible snapshot after each step. |
| `checks` | Read state and return scalar arrays for `["expect", "label", v1, v2]`. |
| `restart(index, newClient)` | Optionally reattach fixture state after restart. |

Use `["deliver", id, remote, userId, optionalLabel]`, `["delay", id, ticks]`, `["duplicate", id]`, `["drop", id]`, `["restart", index]` and `["shutdown"]`. Omit the user ID and label for host completions. Simulated restart and shutdown disconnect client endpoints. The production client runtime has no native shutdown hook.
