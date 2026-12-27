# Predicting game commands

Use this for discrete actions such as moving along a track or steering a boat between lanes. The client can animate the expected result immediately. The server reads a command, checks the game rules and sends a correction. Currency, rewards and outcomes stay authoritative. Roblox physics simulation and [engine server authority](https://create.roblox.com/docs/projects/server-authority) are separate game decisions.

## Share a simulation

Build a shared protocol with a [derived schema](roblox-schemas.md) for the public state and a second one for inputs. The last argument of `simulation` is a pure local predictor. It can run repeatedly during correction.

```toml
[crate]
name = "race"
version = "1.0.0"
realm = "shared"
capabilities = []

[dependencies]
predict = { std = "roblox/prediction" }
```

```pristine
use predict::{Simulation,simulation};

record Boat { tile:int }
record Paddle { strength:int }
pub type State = Boat
pub type Input = Paddle
derive Boat as boat version 1
derive Paddle as paddle version 1

pub fn at(tile:int) -> State { Boat { tile:clamp(tile,0,100) } }
pub fn stroke(strength:int) -> Input { Paddle { strength } }
pub fn position(state:State) -> int { state.tile }
pub fn strength(command:Input) -> int { command.strength }

fn preview(state:Boat, command:Paddle) -> Boat {
    at(state.tile + clamp(command.strength,0,3))
}
pub fn course() -> Simulation<State,Input> in no_yield {
    simulation<State,Input>("boat",1,16,
        (boat_encode,boat_decode),(paddle_encode,paddle_decode),preview)
}
```

Use a distinct topic and bump the simulation version when the two sides become incompatible. A single simulation supports 1–64 pending inputs. Each encoded command must fit in 1,024 UTF-8 bytes. The entire correction, including escaped state and space for growing counters, must fit in the [replica snapshot budget](roblox-replication.md).

## Connect a game

Place `PristineCommand` beside `PristineReady` and `PristineReplica` in `ReplicatedStorage.Remotes`. Use the same capabilities as the [replication drivers](roblox-replication.md#connect-the-endpoints). No handwritten Luau sender, receiver or retry worker is needed.

- On the [server](../crates/pristine/tests/fixtures/prediction/server.pr), import `roblox/prediction_server` and call `host_game(app,course(),decide)`. Supply a non-yielding `decide(player,state,command)` function. It may read server state, including cooldowns and elapsed time. Validate input ranges, ownership and legal movement. Reject an action by returning the old state. Its sequence will still be acknowledged. Apply game-specific rate limits independently of transport throttling.
- To stage progress synchronously, use `host_observed_game(app,sim,decide,observe)` or `listen_observed_game(life,sim,decide,observe)`. The non-yielding `observe(player,before,command,after)` callback runs once immediately after accepting an encodable decision, including one that returns the original state. Check for the specific transition you reward. A duplicate, a gap, a stale controller, an oversized result or a separate correction does not invoke it. A callback failure cannot roll back the consumed sequence. Queue or stage durable work before returning and handle save failures separately.
- Call `admit_player(game,p,at(0))` for each player. Keep the returned lifetime to end a round early. Use `authoritative(game,p)` for server decisions. `correct_player(game,p,state)` handles changes caused by collisions or other players. A new tick can legitimately acknowledge the same input prefix. Check the result of `correct_player` for rejection. If an input produces an oversized state, the server acknowledges the sequence, keeps the previous state and reports the reason via `correction_issue(game,p)` until the next successful update.
- On the [client](../crates/pristine/tests/fixtures/prediction/client.pr), import `roblox/prediction_client` and call `play_game(app,course())`. Feed `display(controller)`, an `atom<Option<State>>`, into a [reactive HUD](roblox-ui.md). An [action handler](roblox-input.md) can call `submit_input(controller,stroke(3))` with only `reads,writes`. Success returns a sequence number and immediately updates the preview. Errors such as `"not ready"` or `"input window full"` do not apply the command locally.
- The automatic client pumps every 50 ms, transmitting at most two inputs per pass and waiting at least 250 ms before retrying each unconfirmed input. The transport admits at most 60 command messages per second per sender across topics. Use `pending_inputs` for backpressure. `leave_game` and `close_game` explicitly end the client and server drivers.

For manual stepping, use `listen_game` and `watch_game` with a parent `Lifetime`. Call `flush_game` on the server and `pump_inputs` on the client regularly. `reconcile_player` applies the most recent correction without transmitting. `resync_player` requests a new snapshot. The display is hidden while waiting, then restored with pending commands replayed even if the server tick is unchanged. A controller started halfway through a round resumes at the confirmed sequence. A fresh round discards predictions from the previous one.

Run `env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo test --locked --offline --test replica`. The [queued scenario](../crates/pristine/tests/fixtures/prediction/queued.luau) delivers command 2 before 1, drops the last correction, replaces the controller while a command is in flight, then reuses sequence 1 in a fresh round. The [automatic scenario](../crates/pristine/tests/fixtures/prediction/auto.luau) covers a full queue, rejected state, server corrections and teardown for two clients. The [timing scenario](../crates/pristine/tests/fixtures/prediction/timing.luau) checks individual retry deadlines, recovery at the same tick and a new player instance.
