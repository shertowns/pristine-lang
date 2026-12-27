# Pristine standard library

Pristine bundles 40 portable packages and 13 Roblox packages. Run `pristine std` to list them or `pristine std roblox/leaderboard` to read a package’s source, including signatures and executable examples. Shared game logic has no service requirements. Check each Roblox package’s realm and capabilities before importing it.

## Start a project

Run `pristine init report`. Add the following dependencies to `report/pristine.toml`, using the existing `[dependencies]` section if present.

```toml
[dependencies]
seq = { std = "arrays" }
stats = { std = "stats" }
```

Replace `report/src/lib.pr` with this program. The manifest key is the import name.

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

The call returns `Some(3.5)`. The release test requires Lune. By default `test` includes dependency tests. Use `--root-only` to select your tests and `--fail-empty` to reject an empty selection.

Emitted application modules include only reachable bundled functions and generic instances, including callbacks and transitive helpers. Test builds also include the bundled tests and their instances.

Commit `pristine.lock`. Bundled packages resolve locally, even on first use. The lock records each package’s version, source digest and dependencies. For example, `stats` imports `math`. Run `pristine resolve report --offline` to check an existing lock. After a compiler upgrade changes a digest, inspect the packaged source, resolve again and review the lock diff. A dependency selects one of `std`, `path` or `git`.

For Rojo builds, give the server or client root and each path or Git package a module marker by **package name**. The linker includes reachable bundled functions in the realm root before running dependency initializers. The example needs only its own module and bootstrap. To place a bundled package separately, use `-- pristine:module std/math`. Legacy markers such as `-- pristine:module math` still work when no authored package owns that name. Prefix markers with `server/` or `client/` in two-realm builds, as in `-- pristine:module server/std/math`.

## Choose a package

All array indices start at zero. Array and map operations preserve input snapshots. Pass a `var` as `inout` only where a signature requests it. Generic helpers for options, results, tuples and map values compile to the concrete layouts used by Pristine callers. To call such a helper from a Luau host, export a concrete wrapper like `average` above.

### Roblox services

Use `rank = { std = "roblox/leaderboard" }` in a server manifest and `use rank::{submit_best, top_scores};` in code. The optional module marker is `-- pristine:module server/std/roblox/leaderboard` in a two-realm place. The linker includes reachable bundled functions in the root when no separate marker exists. Applications must declare capabilities for imported calls and for all dependency initializers that run at startup.

[Reef Relay](../examples/reef-relay/README.md) has working [shared](../examples/reef-relay/protocol/pristine.toml), [server](../examples/reef-relay/server/pristine.toml) and [client](../examples/reef-relay/client/pristine.toml) manifests. Use the shared realm for wire formats and game rules. Put actual service access on the appropriate side.

| Package | Realm | Use |
|---|---|---|
| [roblox/lifecycle](roblox/lifecycle/src/lib.pr) | Server | Attach a [lifetime](../docs/roblox-lifecycle.md) to a connected player and a child lifetime to each character. |
| [roblox/entities](roblox/entities/src/lib.pr) | Shared | Watch tagged instances, bind an instance to an ECS entity and retire it on cleanup. |
| [roblox/input](roblox/input/src/lib.pr) | Client | Bind [buttons and directional actions](../docs/roblox-input.md) to keyboard, controller and touch with automatic release on focus loss. |
| [roblox/ui](roblox/ui/src/lib.pr) | Client | Mount [reactive screens](../docs/roblox-ui.md), measure the safe area, reconcile keyed rows and animate departures. |
| [roblox/replica](roblox/replica/src/lib.pr) | Shared | Define a versioned [projection](../docs/roblox-replication.md) using [derived codecs](../docs/roblox-schemas.md). |
| [roblox/replica_server](roblox/replica_server/src/lib.pr) | Server | Bind each projection to its player, coalesce changes and flush snapshots or patches. |
| [roblox/replica_client](roblox/replica_client/src/lib.pr) | Client | Subscribe to owner state and request a replacement snapshot after a gap. |
| [roblox/prediction](roblox/prediction/src/lib.pr) | Shared | Define a [simulation](../docs/roblox-prediction.md), state and command codecs, a pure predictor and a pending input limit. |
| [roblox/prediction_server](roblox/prediction_server/src/lib.pr) | Server | Admit a player, check commands in order, send corrections and observe accepted state. |
| [roblox/prediction_client](roblox/prediction_client/src/lib.pr) | Client | Predict input locally, resend unconfirmed commands and replay them over a correction. |

### Server persistence and purchases

- [roblox/commerce](roblox/commerce/src/lib.pr) adds server purchase prompts, pass queries and a single scoped handler for developer products. Read [receipt decisions](../docs/roblox-profiles.md#receipt-decisions) before installation.
- [roblox/leaderboard](roblox/leaderboard/src/lib.pr) uses `datastore` and `yields`. `submit_best("depth_v1", user_id, meters, false)` uses an atomic [OrderedDataStore](https://create.roblox.com/docs/reference/engine/classes/OrderedDataStore) update. A worse score cancels the write. Use `true` for lower-is-better time trials and keep the direction fixed within a store. `top_scores("depth_v1", 10, false)` returns up to 100 ranked rows per request. Keys break ties within the returned page. Refresh on a budget and keep the last good page on service errors. Derive scores on the server.
- [roblox/profile](roblox/profile/src/lib.pr) adds server sessions, migration, conditional saves, lease renewal, shutdown and durable receipt deduplication. See [server profiles](../docs/roblox-profiles.md) for admission, recovery and capacity limits.

### Collections and typed errors

- [arrays](arrays/src/lib.pr) preserves order through `map`, `filter`, `filter_map`, `flat_map`, `flatten`, `fold`, `partition` and `enumerate`. Use `any`, `all`, `count_where`, `find` and `find_index` for queries. `zip` stops at the shorter input. `take` and `drop_first` clamp counts. `chunks` keeps a short final chunk and returns `None` for a nonpositive width. `reverse` returns a new sequence. On sorted input, `lower_bound_by` returns the first insertion point and `binary_search_by` finds the first equal item. Compare an item with the target using a negative, zero or positive result.
- [collections](collections/src/lib.pr) works with string keys. `sorted_keys` and `sorted_entries` give deterministic order. `map_values` changes values, `merge_with` calls the resolver with the old and incoming values, and `frequencies` counts labels. `index_by` returns the first duplicate key as an error. `group_by` keeps encounter order within a group. `distinct_by` keeps the first occurrence of each key.
- [options](options/src/lib.pr) distinguishes `Some(None)` from `None`. Use `value_or` for a ready fallback or `value_or_else` for a lazy one. `map_option`, `then_option`, `filter_option`, `zip_options`, `flatten_option` and `ok_or` transform and combine values. `collect_options` returns `None` at the first missing item.
- [results](results/src/lib.pr) transforms success or error with `map_ok`, `map_err`, `and_then` and `recover`. `ok_value` and `err_value` project either side. `collect_results` reports the first error in input order. `partition_results` keeps all successes and errors in two arrays.
- [priority_queue](priority_queue/src/lib.pr) is a bounded min-heap. Enqueue an integer priority and an ID into your own table of jobs. `pop_min` returns the lowest priority, breaking ties in insertion order. IDs may repeat. The queue retains its peak storage. Capacity is 1 through 1,048,576. A full queue or an exhausted serial rejects the insertion. Draining resets the serial for the next batch.

### Text, numbers and statistics

- [text](text/src/lib.pr) counts Unicode scalar values with `char_count`, `slice_chars` and `reverse_chars`. Combining marks count separately. `pad_left` and `pad_right` require a one-scalar fill and at most 16,777,216 added characters. `strip_prefix`, `strip_suffix` and `split_once` use literal text. `lines` recognizes LF, CRLF and CR. `words` and `collapse_whitespace` handle ASCII whitespace. `parse_int` accepts an optional sign and decimal digits within the exact integer range. Trim explicitly with `str_trim` if needed.
- [csv](csv/src/lib.pr) reads and writes tables of strings with `parse_csv` and `write_csv`. `parse_delimited` and `write_delimited` take a one-scalar separator, such as a tab. Quoted cells may include separators, doubled quotes and newlines. The parser recognizes LF, CRLF and CR and reports malformed quoting by logical row. The writer separates records with CRLF and rejects rows with no columns.
- [format](format/src/lib.pr) groups integers with `grouped_int` or a custom separator via `group_digits`. `fixed_units(-5, 2)` gives `Some("-0.05")` for integer minor units with 0–16 decimal places. `compact_int` truncates toward zero to three significant digits, so `999999` displays as `999K`.
- [math](math/src/lib.pr) supplies `INT_MIN` and `INT_MAX`, `checked_add`, `checked_sub`, `checked_product`, `saturating_add`, `saturating_sub`, `ceil_div`, `gcd` and `lcm`. Checked operations return `None` for overflow or division by zero. `clamp01`, `smoothstep` and `mix` clamp their inputs or weights. `progress` accepts descending intervals and rejects equal endpoints.
- [stats](stats/src/lib.pr) provides `sum_int` with checked intermediate totals, scaled compensated `sum` and `mean`, `min_max`, population `variance`, `sample_variance`, `median` and `quantile`. Empty sums are zero. Other empty samples give `None`. Sample variance needs at least two values. Quantiles interpolate at rank `p * (n - 1)` for `p` from 0 to 1. Floating-point results are approximate.
- [localization](localization/src/lib.pr) validates offline message catalogs with a required default translation for every key. Named placeholders like `{item_id}` use ASCII letters, digits and underscores. Double braces render literal braces. Translations may reorder or repeat names. Locale lookup folds ASCII case, treats underscores as dashes and drops trailing segments before using the default. `rich_message` uses [Roblox escape forms](https://create.roblox.com/docs/ui/rich-text#escape-forms) on arguments. Use trusted patterns and apply platform text filtering separately. Maximums are 16,384 UTF-8 bytes per pattern, 128 distinct names of up to 64 bytes each, and 65,536 bytes per result.

### Time, sampling and state

- [time](time/src/lib.pr) uses whole seconds. `utc_day`, `seconds_today`, `until_midnight` and ISO `weekday` take Unix timestamps. `period_index` and `until_next` require a positive period. Boundaries point to the strictly next occurrence. `elapsed` rejects a clock rollback. `split_seconds` and `duration_text` retain hours beyond 24. `from_ymd` and `ymd` convert Gregorian dates in years 0001–9999 to and from UTC. `iso_date` and `parse_date` use strict `YYYY-MM-DD` text. `is_leap_year` and `days_in_month` validate the calendar.
- [random](random/src/lib.pr) is a deterministic MINSTD stream. `seed(state(stream))` resumes it. `fork` advances the parent, `derive` leaves it unchanged. `unit` yields a number in `[0, 1)`. `range_int` is inclusive. `index` requires 1–2,147,483,646 choices. `choose` and `shuffled` sample arrays. `weighted_index` requires nonnegative integers totaling at most 2,147,483,646. `weighted_index_real` normalizes positive weights and skips disabled entries. Both return `None` without a draw when no entry qualifies.
- [rate_limit](rate_limit/src/lib.pr) takes a burst capacity, a positive integer rate per second and monotonic milliseconds. Keep one `Bucket` per caller. `available` and `retry_after_ms` inspect it. `try_take` spends a positive cost, keeping fractional refill credit. Invalid requests and clock rollback cannot increase the balance.
- [retry](retry/src/lib.pr) models one operation per `Retry`. The host supplies nonnegative monotonic milliseconds and performs the work. `start_attempt` returns a local ticket. `finish_attempt` accepts that ticket once before the deadline. Failure backs off exponentially up to the cap. `next_action_ms` gives the next start or deadline. `cancel` is terminal. Use `succeeded` and `exhausted` to distinguish outcomes. A timeout alone cannot tell you whether an external write took effect.
- [replication](replication/src/lib.pr) tracks one `Cursor` per owner stream. `restart` advances its generation. `snapshot` and `patch` classify updates with `should_apply`, `is_ignored` and `needs_snapshot`. A revision gap requires a fresh snapshot.

### Prediction and playback

[netcode](netcode/src/lib.pr) uses one command window and server inbox per player session. Assign a fresh positive generation at every restart. Use `enqueue` before local prediction, then transmit the returned ID. A full window rejects new input. On the server, `receive_command` admits only the next contiguous command. Apply game-specific validation in the reducer. Return the unchanged state for a denied action that should consume its ID. Send a full authoritative snapshot with `(generation,tick,acknowledged(inbox))`.

`reconcile` rejects old ticks, other sessions, and regressing or impossible acknowledgements. It restores the state and replays just the unconfirmed suffix through the supplied pure reducer. Use `resend` to recover from gaps. Discard both windows on restart. For other players, keep a separate bounded `History<T>` per session. `insert_sample` accepts late frames within the window. `sample_at` interpolates at your delayed render time and clamps beyond both ends.

### Simulation and gameplay clocks

- [simulation](simulation/src/lib.pr) turns an integer millisecond delta into a bounded batch of fixed steps. Run `steps(batch)` updates, record `skipped(batch)` as dropped work and interpolate with `alpha(batch)`. The fractional remainder carries across frames.
- [cooldown](cooldown/src/lib.pr) holds one or more ability charges. Time is monotonic milliseconds. `spend` consumes at most one charge. A full pool banks no time. `available` and `wait_ms` are read-only queries.
- [timers](timers/src/lib.pr) is a capacity-limited calendar for small gameplay queues. Schedule a deadline with `schedule` or a relative delay with `after`. Cancel by ticket. `drain_due` advances the clock and returns up to its budget of `(ticket, deadline_ms, tag)` tuples in deadline and insertion order. Each queue edit copies at most one queue's worth of entries per slice. Handlers run in your code after draining.
- [state_machine](state_machine/src/lib.pr) compiles named event rules and positive timeout delays. Reuse a plan across actors. Keep a separate running state per actor. Call `advance` before `send` so a timeout wins a tie with input. Keep the entry ID with each delayed callback. IDs are local to one run and change even on re-entry. A failed operation leaves the state untouched. Catch up at most 1,024 transitions per call or use `deadline_ms` to advance to the next timeout.

### Entities and navigation

- [ecs](ecs/src/lib.pr) stores a bounded registry of entities and typed component maps. Handles are local to their world. Recycling a slot changes its generation, so even a delayed write using the old handle fails. `query` and `query_pair` visit live entities in slot order. Use `compact` to release stale component payloads in batches. Each store retains at most one value per slot when managed through the API. Registry and component updates preserve snapshots and can copy the updated collection.
- [grid](grid/src/lib.pr) provides four-way shortest paths and multi-goal flow fields on up to 65,536 equal-cost cells. Search expands right, down, left and up. A field expands outward from goals in the order supplied. In a tie, following the field can take a different shortest route from a forward search. An expansion budget caps visited work. Setup still allocates a parent slot per cell. Prefer a reusable flow field for crowds. Recompute it after changing obstacles. `paint` applies a list of changes together and leaves the board untouched if an ID is invalid.
- [graph](graph/src/lib.pr) finds weighted routes between numbered waypoints. Supply up to 65,536 vertices and 262,144 directed `(from,to,cost)` edges. Include both directions for a two-way road. Integer costs range from zero to 2³¹−1. `route` returns the cost and ordered path. Ties keep the first route discovered, with edges visited in input order. `distances` finds costs from the nearest start, with −1 for unreachable vertices. Budget one unit per queue removal and one per traversed edge. `full_budget` suffices for any query. Setup allocates two arrays the size of the vertex set. Cache repeated searches and plan large routes outside the frame loop.

### Procedural worlds and proximity

- [worldgen](worldgen/src/lib.pr) samples a world by seed and signed integer cell. `chunk_address` uses floor division for negative coordinates. `terrain` uses up to eight layers with integral spacing and halved amplitudes. Lattice coordinates repeat after 2³² cells at each scale. `heightmap` returns row-major samples, up to 4,096 per call. `scatter` keeps local minima below its density threshold. Neighbor checks cross chunk boundaries. Density one still leaves space between props.
- [proximity](proximity/src/lib.pr) indexes up to 65,536 planar points in an immutable grid. Rebuild after movement. `within` returns IDs in array order. `closest` breaks ties by the lowest ID. Set a budget for buckets and candidate points. The search pads the bucket range for rounding near cell edges and checks the original radius against each point. A query visits at most 4,096 buckets and fails if it cannot complete. Sorting the hits costs extra. Use coordinates and radii up to 10¹² in magnitude and cell widths from 0.001 to 10¹².

### Geometry, motion and input

- [geometry](geometry/src/lib.pr) works on planar pairs of finite numbers. Rectangle queries accept either order of opposite corners. Use `rect` for sorted bounds. Edges count as contact. `segment_rect` returns the interval of contact along a whole movement, including an instantaneous corner touch. Use `point_at` for the actual position. `direction` rejects a zero vector, and unrepresentable distances return `None`.
- [projectiles](projectiles/src/lib.pr) returns launch velocity and flight time for a moving point, integrates constant acceleration, reflects velocity and sweeps two moving spheres over a frame. Use a straight segment per sweep and the sum of the radii. All inputs are Pristine `Vector3` values or numbers. Use seconds from 0 to 10⁶ and vector components up to 10³⁰ in magnitude. Launch speeds and nonzero radii must be in [10⁻³⁰, 10³⁰]. Out-of-domain inputs and impossible shots return `None`. No world services are queried.
- [motion](motion/src/lib.pr) uses seconds for `damp` and `spring_step`, radians for turns and milliseconds for keyframes. A spring carries position and velocity. Its target stays fixed during a step. Invalid durations, nonpositive frequencies and inputs above 10⁶⁰ in magnitude return `None`. `sample_track` validates strictly increasing times and clamps outside the track.
- [input](input/src/lib.pr) normalizes digital directions and applies a radial dead zone. Map physical keys, touch and gamepad controls to an `Action`. Supply a stable source ID and monotonic milliseconds. Forward processed releases to avoid sticking. `consume_press` consumes a buffered tap at most once. Clear actions on focus loss or disconnection.

### HUD layout and color

- [layout](layout/src/lib.pr) computes safe areas, evenly spaced slots, hit tests and visible list rows in integer pixels. Supply the actual screen insets. Grid coordinates start at zero. Earlier columns and rows receive any leftover pixels. Right and bottom edges and gaps miss. `visible_rows` returns a half-open range with overscan applied before clipping to the item count. Scrolling far past the list returns an empty range. Pixel extents and offsets fit the nonnegative signed 32-bit range. No layout call allocates per row or per slot.
- [palette](palette/src/lib.pr) accepts `#RRGGBB`, HSV in degrees and eight-bit sRGB channels. Blend in linear light and convert to `Color3` at the display boundary. `contrasting_text` selects black or white using [WCAG relative luminance and contrast](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html). The ratio assumes opaque colors. Check the rendered result when using transparency, lighting or post-processing.

### Health and timed statuses

- [combat](combat/src/lib.pr) counts integer HP and shield points. Flat armor applies first. Resistance prevents a fraction of the rest, rounded down, in basis points from 0 to 10,000. The shield absorbs damage before HP. Inspect each `Damage` for mitigation, shield use, HP lost, overkill and a first defeat. Only `revive` restores a defeated target.
- [effects](effects/src/lib.pr) tracks capped stacks per status ID and entity. Call `advance_effects` with monotonic milliseconds before processing events. It drains expired statuses in deadline and ID order. A refresh extends all stacks together. Applying at the old deadline starts a new effect.

### Inventory, loot and progression

- [inventory](inventory/src/lib.pr) counts distinct stacks and limits their quantities. `exchange` pays costs before adding rewards. `trade` prepares both changes before replacing either bag. The caller still owns persistence across player profiles.
- [loot](loot/src/lib.pr) validates unique IDs and integer weights totaling 1 through 2,147,483,646. A zero weight disables a row. `draw` uses the caller’s random stream. `draw_pity` guarantees an enabled ID by the Nth draw without consuming a random word for a forced result. Persist the miss count with the stream.
- [progression](progression/src/lib.pr) uses strictly increasing cumulative XP thresholds starting at zero. `earn` caps the grant and returns the applied amount and number of levels gained. Levels start at one.
- [leaderboard](leaderboard/src/lib.pr) keeps each player's best integer score in a bounded top K. Use `lowest_first` for timed trials. Ties use ID byte order, including at the cutoff. `page` returns one-based competition ranks across zero-based offsets. A tie for first leaves the next player in third. Rebuild with `best_scores` for bulk imports.

### Persistence decisions

- [leases](leases/src/lib.pr) issues an increasing generation when a lease is acquired. Check `holds` with the owner, generation and authoritative time before a write. Expiry is exclusive. Release preserves the generation. Store the lease with the data it protects and check ownership inside the same conditional update. A local clock alone cannot coordinate servers.
- [receipts](receipts/src/lib.pr) binds each operation ID to its canonical input and original reply. Use one log per account and operation domain. `grant_credit` is a compact alternative for positive integer credits. Retain the receipt with the grant, confirm the matching saved value on retry and handle capacity explicitly. No old entries are silently discarded.

## Runnable projects

[Harbor ferry](../examples/harbor-ferry/README.md) chooses a weighted route, rejects a canceled voyage’s stale callback and displays a localized arrival sign.

[Reef relay](../examples/reef-relay/README.md) runs two linked clients through a prediction error, out-of-order inputs, missed replies and a reconnect. The server keeps a top-eight board.

[Reef patrol](../examples/reef-patrol/README.md) combines the entity registry, a shared route field and a capped fixed-step clock.

[Treasure haul](../examples/treasure-haul/README.md) replays a bounded chest history. A full bag rolls back the random draw, rare-item streak, XP and receipt. Retrying a confirmed request returns its original award.

The [expense report](../examples/expense-report/README.md) combines parsing, grouping, exact arithmetic and error handling. The [daily rewards](../examples/daily-rewards/README.md) combines a UTC calendar, weighted sampling, request budgets, retries and replica recovery. Both run locally from this checkout.
