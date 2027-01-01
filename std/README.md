# Pristine standard library

Pristine bundles 40 portable packages and 13 Roblox packages inside the CLI. Run `pristine std` to list them or `pristine std NAME` to read exact source and inline tests offline. For full symbol lists, see the [language reference](../docs/llm-reference.md#7-bundled-standard-library).

## Start a project

Run `pristine init report` and add these dependencies to `report/pristine.toml`. Keys become import names. Choose one source per dependency from `std`, `path` or `git`.

```toml
[dependencies]
seq = { std = "arrays" }
stats = { std = "stats" }
```

Replace `report/src/lib.pr` with this function and test.

```pristine
use seq::{filter, map};
use stats::mean;

pub fn average(xs: Array<int>) -> Option<number> {
    let accepted = filter(xs, |x| x >= 0)
    mean(map(accepted, |x| to_number(x)))
}

test "ignore missing measurements" {
    assert average([2, -1, 5]) == Some(3.5)
    assert average([-1]) == None
}
```

```sh
pristine resolve report
pristine test report --json=v1 --root-only --fail-empty
pristine run report average '[2,-1,5]'
pristine test report --release
```

Expect `Some(3.5)`. `--root-only` skips dependency tests and `--fail-empty` rejects empty selections. Install [r-engine](../CONTRIBUTING.md#tool-setup) for `--release`.

- Commit `pristine.lock`. It pins versions, source hashes and transitive dependencies such as `stats` → `math`. Check with `pristine resolve report --offline`. When a compiler update changes a hash, inspect the source, resolve again and review the diff.
- Use `-- pristine:module <pkg>` markers for your Rojo modules. Reachable standard functions embed in the realm root before initializers. For a separate slot use `-- pristine:module std/<name>`, adding a realm prefix in dual builds, as in `server/std/roblox/leaderboard`.
- Arrays start at zero. Inputs are snapshots unless marked `inout`. Wrap generic helpers in concrete functions for Luau. Declare capabilities for direct calls and dependency initializers.

## Choose a package

### Roblox services

See [Reef Relay](../examples/reef-relay/README.md) for working [shared](../examples/reef-relay/protocol/pristine.toml), [server](../examples/reef-relay/server/pristine.toml) and [client](../examples/reef-relay/client/pristine.toml) manifests.

| Package | Realm | Use |
|---|---|---|
| [roblox/lifecycle](roblox/lifecycle/src/lib.pr) | Server | [Player and character lifetimes](../docs/roblox-lifecycle.md) |
| [roblox/entities](roblox/entities/src/lib.pr) | Shared | Tagged instance watchers and ECS entity binding |
| [roblox/input](roblox/input/src/lib.pr) | Client | [Keyboard, controller and touch actions](../docs/roblox-input.md) with focus-loss release |
| [roblox/ui](roblox/ui/src/lib.pr) | Client | [Reactive screens](../docs/roblox-ui.md), responsive sizing, keyed rows and fades |
| [roblox/replica](roblox/replica/src/lib.pr) | Shared | Versioned [owner projections](../docs/roblox-replication.md) over [derived schemas](../docs/roblox-schemas.md) |
| [roblox/replica_server](roblox/replica_server/src/lib.pr) | Server | Per-player bindings, coalesced snapshots and deltas |
| [roblox/replica_client](roblox/replica_client/src/lib.pr) | Client | Owner subscription and gap resynchronization |
| [roblox/prediction](roblox/prediction/src/lib.pr) | Shared | [Simulation codec](../docs/roblox-prediction.md), pure predictor and pending window |
| [roblox/prediction_server](roblox/prediction_server/src/lib.pr) | Server | Ordered command authority, observer hooks and corrections |
| [roblox/prediction_client](roblox/prediction_client/src/lib.pr) | Client | Local prediction, retries and replay over corrections |

### Server persistence and purchases

| Package | Server use |
|---|---|
| [roblox/profile](roblox/profile/src/lib.pr) | [Open a session](../docs/roblox-profiles.md), migrate data and save receipts with the player’s balance. |
| [roblox/commerce](roblox/commerce/src/lib.pr) | Prompt purchases, check passes and [handle receipts](../docs/roblox-profiles.md#receipt-decisions). |
| [roblox/leaderboard](roblox/leaderboard/src/lib.pr) | Call `submit_best("depth_v1", user_id, score, false)` for high scores. `top_scores` returns up to 100 rows with ties ordered by key. |

Leaderboards require `datastore` and `yields`. Derive scores on the server. Keep `lowest_first` fixed per [OrderedDataStore](https://create.roblox.com/docs/reference/engine/classes/OrderedDataStore). Worse scores cancel the update. Cache the last good page for read failures.

### Collections and typed errors

| Package | What to use | Behavior and limits |
|---|---|---|
| [arrays](arrays/src/lib.pr) | `filter`, `zip`, `binary_search_by` | `zip` stops at the shorter input. Search sorted inputs with a negative, zero or positive comparator. |
| [collections](collections/src/lib.pr) | `index_by`, `group_by`, `sorted_keys` | Reject duplicate keys when indexing. Group in encounter order. |
| [options](options/src/lib.pr) | `collect_options`, `flatten_option` | Collection stops at `None`. Flattening removes one option layer. |
| [results](results/src/lib.pr) | `collect_results`, `partition_results` | Return the first error or split successes from errors. |
| [priority_queue](priority_queue/src/lib.pr) | `enqueue`, `pop_min` | Use a min-heap of 1–1,048,576 entries. Ties are FIFO. Draining resets the serial. |

### Text, numbers and statistics

| Package | What to use | Behavior and limits |
|---|---|---|
| [text](text/src/lib.pr) | `char_count`, `lines`, `parse_int` | Count Unicode scalars. Split LF, CRLF or CR. Trim whitespace before parsing integers. |
| [csv](csv/src/lib.pr) | `parse_delimited`, `write_csv` | Use a single-scalar delimiter. Errors report logical rows. Output uses CRLF. |
| [format](format/src/lib.pr) | `fixed_units`, `compact_int` | `fixed_units(-5, 2)` gives `Some("-0.05")`. `compact_int` truncates to three significant digits. |
| [math](math/src/lib.pr) | `checked_add`, `saturating_add`, `ceil_div` | Choose an optional result for overflow or saturate at the integer limits. |
| [stats](stats/src/lib.pr) | `mean`, `sample_variance`, `quantile` | Sample variance needs two values. Quantiles interpolate over `[0, 1]`. Empty sums return zero. |
| [localization](localization/src/lib.pr) | `catalog`, `message`, `rich_message` | Supply defaults, use `{name}` placeholders and double literal braces. [RichText escaping](https://create.roblox.com/docs/ui/rich-text#escape-forms) still requires separate user text filtering. |

### Time, sampling, networking and state

| Package | What to use | Behavior and limits |
|---|---|---|
| [time](time/src/lib.pr) | `utc_day`, `until_next`, `elapsed` | Use whole UTC seconds. Boundaries point forward. `elapsed` rejects clock rollback. |
| [random](random/src/lib.pr) | `seed`, `fork`, `derive` | Resume with `seed(state(r))`. Forking advances the parent. Deriving leaves it unchanged. |
| [rate_limit](rate_limit/src/lib.pr) | `bucket`, `try_take` | Keep one bucket per caller. Use monotonic milliseconds and a positive integer rate per second. |
| [retry](retry/src/lib.pr) | `start_attempt`, `finish_attempt`, `cancel` | Attempt tickets are single-use. Check storage before repeating a timed-out write. |
| [replication](replication/src/lib.pr) | `cursor`, `restart`, `patch` | Restart bumps the generation. Request a snapshot on a revision gap. |
| [netcode](netcode/src/lib.pr) | `receive_command`, `reconcile`, `resend` | Use a fresh positive generation per session. Accept contiguous IDs and replay only pending commands. |

### Simulation, entities and navigation

| Package | What to use | Behavior and limits |
|---|---|---|
| [simulation](simulation/src/lib.pr) | `fixed_clock`, `advance`, `alpha` | Convert milliseconds to capped fixed steps. Keep the remainder for interpolation. |
| [cooldown](cooldown/src/lib.pr) | `charges`, `spend`, `refill` | Use monotonic milliseconds. A full pool banks no time. |
| [timers](timers/src/lib.pr) | `schedule`, `drain_due` | Read `(ticket, deadline_ms, tag)` by deadline, then FIFO. Invoke handlers in caller code. |
| [state_machine](state_machine/src/lib.pr) | `advance`, `send`, `entry_id` | Advance before sending so timeouts win ties. Reject old callbacks by entry ID. Catch up at most 1,024 transitions per call. |
| [ecs](ecs/src/lib.pr) | `query_pair`, `destroy`, `compact` | Iteration follows slot order. Reuse changes generation. Compact stale components. |
| [grid](grid/src/lib.pr) | `neighbors`, `flow_field` | Use four-way paths on up to 65,536 cells. Share multi-goal fields across agents. |
| [graph](graph/src/lib.pr) | `route`, `distances`, `full_budget` | Dijkstra supports 65,536 vertices and 262,144 nonnegative edges. `-1` means unreachable. |
| [worldgen](worldgen/src/lib.pr) | `chunk_address`, `heightmap`, `scatter` | Use up to eight octaves and 4,096 height samples per call. Terrain repeats every 2³² cells. |
| [proximity](proximity/src/lib.pr) | `point_index`, `within`, `closest` | Rebuild when points move. Limit queries to 4,096 buckets. Lowest ID wins ties. |

### Geometry, motion and UI

| Package | What to use | Behavior and limits |
|---|---|---|
| [geometry](geometry/src/lib.pr) | `direction`, `segment_rect` | Edges count as contact. A zero direction gives `None`. |
| [projectiles](projectiles/src/lib.pr) | `intercept`, `sweep_spheres` | Use `Vector3` for ballistics and moving spheres. Impossible interceptions yield `None`. |
| [motion](motion/src/lib.pr) | `spring_step`, `turn_toward`, `sample_track` | Use seconds for springs, radians for angles and increasing milliseconds for keyframes. |
| [input](input/src/lib.pr) | `stick`, `consume_press`, `clear_action` | Normalize stick dead zones. Forward releases and clear held actions on focus loss. |
| [layout](layout/src/lib.pr) | `layout_grid`, `slot`, `visible_rows` | Index slots from zero. Gaps and right or bottom edges fall outside. Row ranges are half-open. |
| [palette](palette/src/lib.pr) | `from_hex`, `hsv`, `contrasting_text` | Use `#RRGGBB`, linear-light blends and [opaque contrast](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html). |

### Combat, rewards and persistence

| Package | What to use | Behavior and limits |
|---|---|---|
| [combat](combat/src/lib.pr) | `reduced`, `revive` | Apply armor, resistance in basis points, shield and then HP. Revive defeated targets explicitly. |
| [effects](effects/src/lib.pr) | `advance_effects`, `apply_effect` | Advance before events. Refresh extends every stack. At the deadline the new effect starts fresh. |
| [inventory](inventory/src/lib.pr) | `exchange`, `trade` | Pay before adding. A trade validates both bags atomically. |
| [loot](loot/src/lib.pr) | `draw`, `draw_pity` | Use weights totaling 1–2,147,483,646. Save misses with RNG state. A forced draw consumes no random value. |
| [progression](progression/src/lib.pr) | `track`, `earn`, `level` | Start cumulative XP thresholds at zero and levels at one. Cap gains at the maximum. |
| [leaderboard](leaderboard/src/lib.pr) | `submit_score`, `rank_of` | Keep top scores in memory. For time trials use `lowest_first`. Ties share competition ranks (1, 1, 3). |
| [leases](leases/src/lib.pr) | `acquire`, `renew`, `holds` | Store lease and protected data together. Check the generation and exclusive expiry in the same conditional update. |
| [receipts](receipts/src/lib.pr) | `remember`, `lookup`, `grant_credit` | Persist the original input and reply with the grant. Confirm retries and handle capacity explicitly. |

See the [example index](../examples/README.md) for runnable projects combining these packages.
