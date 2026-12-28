# Predicting game commands

Preview each paddle stroke locally. The server validates the command and sends corrections. Let the server decide rewards, balances and results. For physics see [Roblox server authority](https://create.roblox.com/docs/projects/server-authority).

## Share a simulation

[Derive codecs](roblox-schemas.md) for the public state and command. Keep `preview` pure so the client can replay pending strokes after a correction.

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

Bump the version on breaking changes. Allow 1–64 pending inputs. Each encoded command must fit in 1,024 UTF-8 bytes and the full correction in the [32,768-byte replica budget](roblox-replication.md).

## Connect a game

Add `PristineCommand` beside `PristineReady` and `PristineReplica` in `ReplicatedStorage.Remotes`. Use the same [capabilities as replication](roblox-replication.md#connect-the-endpoints).

### [Server](../crates/pristine/tests/fixtures/prediction/server.pr) · `roblox/prediction_server`

1. Call `host_game(app, course(), decide)`. In `no_yield`, `decide(player, state, cmd)` can reject a stroke by returning the unchanged state. The server still acknowledges its sequence. Enforce game-specific rate limits here.
2. Call `admit_player(game, p, initial)` to start a round and retain its `Lifetime`. Read `authoritative(game, p)` and check the result of `correct_player(game, p, state)`. Oversized decisions consume the sequence but keep the prior state. Inspect `correction_issue(game, p)`.

To stage progress synchronously, use `host_observed_game` or `listen_observed_game`. The callback `observe(player, before, cmd, after)` runs once per accepted, encodable sequence, even if the state stayed the same. It skips duplicates, gaps, stale sessions, oversized results and `correct_player`. It cannot roll back a sequence.

### [Client](../crates/pristine/tests/fixtures/prediction/client.pr) · `roblox/prediction_client`

Call `play_game(app, course())` and render `display(controller)`, an `atom<Option<State>>`, in a [HUD](roblox-ui.md). Call `submit_input(controller, cmd)` from an [input handler](roblox-input.md) with `reads, writes`. Errors such as `"not ready"` and `"input window full"` leave local state unchanged.

Monitor `pending_inputs`. The client sends up to two inputs every 50 ms and waits at least 250 ms before retrying an input. The transport caps each sender at 60 commands per second across topics. End with `leave_game` and `close_game`.

For manual loops use `listen_game` and `watch_game` with `flush_game`, `pump_inputs` and `reconcile_player`. Calling `resync_player` hides the display until a snapshot arrives, then replays pending commands.

Run `env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo test --locked --offline --test replica` to exercise [queued](../crates/pristine/tests/fixtures/prediction/queued.luau), [automatic](../crates/pristine/tests/fixtures/prediction/auto.luau) and [timing](../crates/pristine/tests/fixtures/prediction/timing.luau) prediction fixtures across dev/release Luau.
