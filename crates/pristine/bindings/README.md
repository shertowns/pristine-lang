# Roblox binding catalog

Generate the reviewed catalog or inspect a single operation offline.

```sh
cargo run --locked --offline -- bindings generate
cargo run --locked --offline -- bindings inspect DataStore UpdateAsync call
cargo run --locked --offline -- bindings inspect AudioPlayer IsPlaying write
cargo test --locked --offline -p pristine --lib bindings::tests
cargo test --locked --offline -p pristine --test bindings
```

The catalog carries raw Studio parameter names and types alongside the checked signatures. Each overload lists every required argument and its ordered returns. The timeout overload requires finite, strictly positive seconds. A timeout produces an optional handle. Clone produces an optional owned handle. A native wrapper must check dynamic receiver classes, filter protected traversal results, and enforce ownership and protected-object restrictions for clones. The internal native WaitForChild helper validates the timeout before dispatch and applies the adapter’s handle predicate to both receiver and result. [Instance.WaitForChild](https://create.roblox.com/docs/reference/engine/classes/Instance#WaitForChild) and [Instance.Clone](https://create.roblox.com/docs/reference/engine/classes/Instance#Clone)

GlobalDataStore declares UpdateAsync and DataStore inherits it. A native call can yield and throw. The version-pinned store adapter handles engine errors, validates and copies stored values, and keeps raw key-info handles internal. Its transform receives the current value and key information on each attempt. A nil return cancels the write. A successful transform can also return user IDs and metadata. Pristine requires a pure, no-yield transform for retry safety. Optional tuple slots accommodate nil or absent results. [GlobalDataStore.UpdateAsync](https://create.roblox.com/docs/reference/engine/classes/GlobalDataStore#UpdateAsync) and [Creator Hub data stores](https://create.roblox.com/docs/cloud-services/data-stores)

AudioPlayer.IsPlaying has public read security and engine-only write security. The catalog preserves the dump's exact write label. Object.ClassName also denies writes through its ReadOnly tag. Instance.Name supplies a writable control. [AudioPlayer.IsPlaying](https://create.roblox.com/docs/reference/engine/classes/AudioPlayer#IsPlaying) and [Object.ClassName](https://create.roblox.com/docs/reference/engine/classes/Object#ClassName)

## Pin and reproduction

Studio for Windows 64-bit build `0.749.0.7491426`, deployment `version-7f4fdf0456f844a4`, was identified by Roblox's live channel response. The full API dump has SHA-256 `87d2254558b271f700130cceaf05d77486a7821c6b1c5504997eaa0253bbb50d`. The offline build embeds eighteen class headers and the complete selected member records. [Roblox build endpoint](https://clientsettingscdn.roblox.com/v2/client-version/WindowsStudio64/channel/LIVE) and [pinned official dump](https://setup.rbxcdn.com/version-7f4fdf0456f844a4-API-Dump.json)

```sh
curl -fsSL https://setup.rbxcdn.com/version-7f4fdf0456f844a4-API-Dump.json -o /tmp/pristine-api.json
python3 crates/pristine/bindings/extract.py /tmp/pristine-api.json --check
```

To review a new deployment, update the upstream identity in the extractor, reproduce the excerpt, check the selected member records and inheritance against the documentation, and update the review and its digest in the compiler. Every build of the catalog checks both input digests.

The same extractor reproduces both the [enum item catalog](enum_items.txt) and the [property catalog](properties.txt) from that deployment. Each enum row gives the family, integer value, canonical spelling, and legacy aliases that are valid source identifiers. For example, `Enum.Material.Aluminum` resolves to the native `Enum.Material.Foil`. Each property row gives the declaring class, property identifier, mapped Pristine type (`bool`, `int`, `number`, `string`, `Color3`, `Vector2`, `Vector3`, `CFrame`, `UDim`, `UDim2`, `Font`, or pinned `Enum.*`), and `rw`/`ro` writability derived from `Security`, `ReadOnly` tags, and ordinary script capabilities.

When building `pristine` online (without `cargo --offline` or `PRISTINE_API_DUMP_OFFLINE=1`), [build.rs](../build.rs) automatically fetches the newest live Studio API dump from Roblox's CDN (caching downloads under `target/pristine-api-cache/` by Studio version hash) and regenerates the enum and property catalogs into `OUT_DIR`. Offline builds and network failures fall back cleanly to the checked-in catalogs. Set `PRISTINE_API_DUMP=/path/to/API-Dump.json` to extract from a specific local dump, or `PRISTINE_FETCH_API_DUMP=require` to fail if the live fetch cannot run. [Property assignment fixture](../../../examples/native-ui-defaults/defaults.pr)

A UIStroke factory can return `Enum.ApplyStrokeMode.Border` and `Enum.BorderStrokePosition.Inner` for the corresponding native properties. Each property uses its own enum family.

## Compiler interface and native admission

`pristine::bindings::lookup(receiver, member, access)` returns a reviewed description. Access is one of `call`, `read`, `write`, `connect`, or `install`. Callback installation is reserved for its reviewed adapter. Unknown classes and members fail lookup. `Binding::contract()` and `Callback::contract()` return the compiler's shared effect and context types. Callback authority contributes to the call's authority bound. `Binding::check_ordinary(realm)` checks static wrapper eligibility, including property security and the adapter requirement inherited by every operation on a protected receiver.

Raw members are internal to native implementations. A package name, an effect annotation, or a scalar Luau extern signature supplies no native authority. Using a datastore row requires a separately reviewed and pinned native store adapter. The catalog does not implement native dependency admission or expose raw calls as Pristine source functions.

## Source handles

Ordinary source accepts nominal `Instance`, `Folder` and `AudioPlayer` handles. A native host passes an object through the emitted module's `["$engineHandle"]` function. It returns an opaque handle for an eligible concrete class or nil. The handle registry is shared across linked packages within a realm. Native identities are checked on each property access and method dispatch. Unreviewed and protected traversal results produce `None`.

```pristine
pub fn find(root: Folder, name: string) -> Option<Instance> uses reads, yields {
    Engine.waitForChild(root, name, 1)
}

pub fn playing(h: Instance) -> bool uses reads in no_yield {
    if Engine.isAudioPlayer(h) { Engine.isPlaying(h) } else { false }
}

pub fn copyAndDispose(h: Instance) -> bool uses reads, writes in no_yield {
    match Engine.clone(h) { Some(owner) => Engine.dispose(owner), None => false }
}
```

`Engine.name`, `Engine.setName` and `Engine.className` access reviewed properties. `Engine.asInstance` upcasts an ordinary handle. An AudioPlayer class check applies to the checked local value. Assignment and passing the place as an `inout` argument invalidate the check. Bind an incoming `inout` value to a local before narrowing it.

In a generated place, a yielding binding consults the realm scheduler for the running coroutine, including calls through imported functions. During a task's `WaitForChild`, only the engine can resume the coroutine. A pending cancellation takes effect when the engine returns, before source execution continues. Standalone native modules participating in a managed scheduler receive its host through `["$setTaskHost"]`.

A successful clone arm must immediately consume the owner with `Engine.dispose(owner)` or `parent_to(owner, parent)`. Bind the destination to an ordinary local handle before cloning. The reviewed `Instance.Parent` write accepts a Folder or AudioPlayer destination, including one held as an Instance. Success returns a borrowed Instance with the same identity seen by child lookup. If the setter throws, the wrapper attempts to destroy the clone before propagating the error. A nil clone acquires nothing. For example:

```pristine
pub fn copyTo(src: Folder, parent: Folder) -> Instance uses reads, writes in no_yield {
    match Engine.clone(src) {
        Some(owner) => parent_to(owner, parent),
        None => Engine.asInstance(parent)
    }
}
```

The reference module's `resource_counts()["OwnedInstance"]` and generated module's `["$engineCounts"]()` expose acquired clones, attempted disposals (`released`) and successful transfers (`transferred`) separately. The reference interpreter uses an in-memory engine tree with immediate lookup and timeout outcomes. Run `cargo test --locked --offline -p pristine --test engine_source` for the source diagnostics, package capability checks, reference execution, strict Luau analysis and emitted mock-host execution.

## Validation scope

The offline Lune suite calls mock Instances and a mock store through the generated catalog. It covers timeout and clone nils, successful handles, input arity, rejected writes, successful scalar reads and writes, retried transforms and cancellation. The Rust suite checks metadata integrity, unknown members, inheritance, contexts and protected receivers.

Targeted Studio Edit-mode probes on temporary, unparented Folders found the existing child with a positive 0.02-second timeout, returned nil on timeout, and raised an error for zero even with an existing child. Clone returned nil with Archivable disabled and a distinct tree with it enabled. Play-mode client/server coverage and property-security validation under ordinary script identity remain separate. For UpdateAsync, use an explicitly authorized test universe and isolated key, exercise contention from independent servers, and capture the callback arguments and returned tuple. The offline suite makes no Studio or live DataStore calls.

## Server Players adapter

Server source can enumerate a snapshot with `for p in Engine.getPlayers() { ... }` or receive the snapshot as `Array<Player>`. `Engine.userId(p)` checks that the native int64 fits Pristine's exact integer range. `Engine.underPlayers(p)` calls `IsDescendantOf` with the server's Players service on every evaluation. Its boolean records the observation at that instant. `Engine.kick(p, message)` requires `writes`. These operations run in `no_yield` and the three queries require `reads`.

`Engine.playerAdded(owner, handler)` and `Engine.playerRemoving(owner, handler)` take an open `Scope` or the realm's `AppScope`. Registration requires `writes`. A named function or `|p| { ... }` handler can read and write in `no_yield`. Its authority is charged to the registering crate. Inline handlers can capture a copyable channel sender. The binding catalog retains both raw removal parameters, including `reason: PlayerExitReason`. Source receives the opaque player handle. Closing the owner disconnects the native connection once and blocks later callback entry. A callback already on the stack runs to completion.

The realm's linked server host resolves Players. Ordinary child traversal and upcasts cannot turn these handles into general Instance authority. The model accepts a host-provided roster, records kicks and can deliver a scripted host notification during enumeration. App-owned delivery uses the linked place. These two Players helpers register directly on the supplied owner. The removal handler receives only the `Player`. If setup also enumerates the roster, deduplicate additions by player instance as in the [session coordinator](../../../docs/player-sessions.md#admission-and-publication).

Run `cargo test --locked --offline -p pristine --test players` to build the fixture place, check every generated script with the pinned strict analyzer and run the offline host schedules. [Server source](../tests/fixtures/bindings/players.pr) and [fake host](../tests/fixtures/bindings/players.luau)

### Player identity in a server-side payout ledger

Use the generated module’s `["$engineHandle"]` hook for both Player and Model inputs. Repeated imports of the same instance yield the same handle while it is retained. A rejoining Player gets a distinct handle even with the same name and UserId. Each standalone ModuleScript owns its registry. Dependencies linked into one realm share the root’s registry. Declaring a Player field in a record is enough to emit the hook.

Keep a reverse association in the server Luau code that admits players. For example, given Pristine exports `credit(player: Player, target: Model) -> Credit` and `recipient(c: Credit) -> Player`:

```luau
local players = game:GetService("Players")
local wrap = ledger["$engineHandle"]
local playerByHandle = {}

local function admit(player)
    if player.Parent == players then playerByHandle[assert(wrap(player))] = player end
end
players.PlayerAdded:Connect(admit)
players.PlayerRemoving:Connect(function(player)
    playerByHandle[assert(wrap(player))] = nil
end)
for _, player in players:GetPlayers() do admit(player) end

local credit = ledger.credit(assert(wrap(attacker)), assert(wrap(targetModel)))
-- When settling this credit:
local payee = playerByHandle[ledger.recipient(credit)]
if payee and payee.Parent == players then award(payee) end
```

This example pays only admitted sessions. Removal retires that exact Player’s entry, so a late payout cannot reach a replacement session. Typed Pristine parameters reject raw instances, handles of the wrong class and handles from another registry. [Executable host example](../tests/fixtures/bindings/ledger_host.luau)

## Relationship guards

`Engine.under(child, ancestor)` checks strict, transitive ancestry between ordinary handles. Both operands can have type `Instance`, `Folder` or `AudioPlayer`. In a server crate, `Engine.character(player)` reads the pinned `Player.Character` property and returns an `Option<Model>`. The adapter accepts exact native Model identities. Nil and other classes produce `None`. Model handles are copyable and stay outside ordinary property access, upcasts, clone and child lookup.

```pristine
pub fn labelCurrent(p: Player, candidate: Model, label: string) uses reads, writes {
    if Engine.currentCharacter(p, candidate) {
        Engine.renameCharacter(p, candidate, label)
    } else { () }
}
```

`Engine.renameUnder(child, ancestor, label)` likewise requires a successful `Engine.under(child, ancestor)` guard. Both rename operations set the reviewed Name property and verify the relationship again at dispatch. A direct positive guard proves the ordered pair of named locals for its branch. A saved boolean, a copy into another binding or a field access carries no proof. Bind incoming `inout` values to locals before guarding them. Rebinding either operand, passing it as `inout`, calling a function with `writes`, `yields` or `awaits`, or entering a callback requires a fresh check. Loop bodies start with fresh relationship checks for each iteration. A guarded rename itself uses `writes`. Immutable class checks survive intervening writes and suspension.


## Reviewed remote and analytics adapters

A client package can declare `native net(BuyItem) fn submit(item: u32, request_id: int) uses io(remotes);` after importing the shared `BuyItem` schema. The scalar parameter names, order and types must match its request fields. The reviewed Luau function receives those values and a final zero-argument callback. Calling the callback requests one send of the original values when the native function returns successfully. The generated wrapper dispatches through the typed sender and its bounded codec. A callback retained beyond that invocation has no transport authority.

The root `native-review.json` pins the Pristine interface and every Luau module as usual. For a net package, set `net_modules_sha256` to the SHA-256 of the UTF-8 compact JSON serialization of the review's `modules` array with recursively sorted object keys. Preserve module order. This also pins the literal import mappings and the empty initialization authority.

Server games can depend on the optional analytics package and call `emit(player, name, value)` from their typed game event helper. The package and its callers need `io(analytics)`. The linked adapter unwraps the Player inside the engine boundary and calls the reviewed `AnalyticsService.LogCustomEvent` overload. A delivery exception is absorbed there. Standalone emitted modules expose the local recorder through `["$analyticsEvents"]()`, and the reference interpreter exposes `recorded_analytics()`. [Package source](../../../std/analytics/src/lib.pr)

### Marketplace receipts

`pristine bindings inspect MarketplaceService ProcessReceipt install` shows the pinned callback dictionary and decision enum from Studio. The server store descriptor binds this callback to a pure Pristine grant transition. The generated adapter confirms both grant and receipt on the same player key before returning `PurchaseGranted`. [Runnable project and redelivery semantics](../../../examples/marketplace-receipts/README.md)

### Spatial values, streamed models and frame callbacks

A game can receive numeric pose samples, convert them into a local rigid transform, sweep a hull in world space, and move its model when the path is clear. The checked source fixture exercises this sequence. [Steering fixture](../tests/fixtures/spatial/steering.pr)

| Source operation | Behavior |
|---|---|
| `Engine.vector(x,y,z)`, `Engine.x/y/z(v)`, `Engine.delta(to,from)` | Construct a finite `Vector3`, read a component, or subtract positions. |
| `Engine.pose(position,rx,ry,rz)`, `Engine.position(pose)` | Construct a `CFrame` using XYZ Euler angles in radians, or read its translation. |
| `Engine.toWorld(base,relative)`, `Engine.toLocal(base,world)` | Compose a pose with its base or express a world pose relative to that base. |
| `Engine.pointToWorld`, `pointToLocal`, `directionToWorld`, `directionToLocal` | Each takes `(base:CFrame,v:Vector3)`. Translation applies to points. Directions only rotate. |
| `Engine.nativePointToLocal(base, worldPoint) -> Vector3` | Calls the host's `CFrame:PointToObjectSpace` for a gameplay rule that depends on native rounding. Both arguments are values. The call is synchronous and needs no service capability. |
| `Engine.pivot(m)`, `Engine.pivotTo(m,pose)` | Read or set a `Model` pivot. These require `reads` and `writes`, respectively. |
| `Engine.blockcast(start,size,direction,exclude)` | Sweep a box through Workspace, excluding the supplied `Model` and its descendants. Returns `Option<SpatialHit>` and requires `reads`. Hit accessors are `Engine.hitDistance`, `Engine.hitPosition` and `Engine.hitNormal`. |
| `Engine.findModel(root,path)`, `Engine.findFolder(root,path)` | Read the current children relative to a `Model` or `Folder`. Each call retries the full `Array<string>` path. Missing or ambiguous names, empty paths, and incorrect classes return `None`. Intermediate nodes must be models or folders. |
| `Engine.findModelRef(root,path)`, `Engine.hullSize(root)` | Follow a unique session-relative `ObjectValue` to its current `Model` under Workspace, or read the current `HullSize` Vector3 attribute from a Folder or Model. Both return options and require `reads`. Each hull axis must be finite, positive, and at most 512 studs. |
| `Engine.heartbeat(owner,handler)`, `Engine.renderStep(owner,priority,handler)` | Register a nonyielding `in frame` callback with one finite elapsed-seconds argument. Render registration is client-only and accepts a signed 32-bit priority. A `Scope` or `AppScope` owns the connection. Closing it suppresses queued callbacks and unbinds that registration. |

Source arithmetic uses finite binary64 components. Roblox geometry uses engine precision at the call boundary. Box dimensions are positive and at most 512 studs per axis. The direction is a displacement of at most 1,024 studs. Zero displacement produces `None`. Rust public arguments and engine-returned CFrames require finite components and a right-handed orthonormal rotation, with tolerance 1e-4 for engine rounding.

The Rust reference host accepts scripted collision results through `Module::set_model_blockcast`, with an empty world by default. `queue_model_frame(render,dt)` scripts one pulse per successful source sleep. The linked-place regression runs native Lune CFrame/Vector3 conversions, with simulated collision, streaming, and render services at three optimization levels. [Regression](../tests/spatial.rs)

### Choosing transform precision at a tile seam

`Engine.pointToLocal(frame, point)` subtracts the translation and applies the transposed rotation using binary64 arithmetic. Importing native geometry copies its components with their existing precision. Subsequent portable arithmetic can land on either side of a native gameplay threshold.

For example, rotate a frame at `(4, -3, -7)` by `1/129` radians about Y. Use the host's `PointToWorldSpace` to place a point at local `(100, 0, 20)`. On pinned Lune, the portable inverse gives X = `99.99999889490341`. Native `PointToObjectSpace` gives X = `100`, Z = `20`. Rounding to the nearest 200-stud ring selects 0 and 1 respectively. [Executable seam and neighboring points](../tests/fixtures/spatial/native_seam.luau)

Use `let localPoint = Engine.nativePointToLocal(frame, point)` when the game uses the native result. The emitted call uses the original native operands for geometry imported through `$fromCFrame` and `$fromVector3`. For geometry constructed in Pristine, it creates native datatypes from the stored components first. This conversion occurs at the call site. Earlier portable transforms keep their own rounding. Inputs must fit the finite binary32 range and the result must be finite.

`pristine run` and `pristine test` with `--backend lune` supply the native constructors. A standalone Lune module needs constructors in its environment when an operand was constructed in Pristine. Rust embedders provide the same deterministic, nonyielding transform via `Module::set_model_native_point_to_local`. The reference CLI reports `E0301` when execution reaches the operation without a native host.

### Converting geometry in a Luau host

Standalone modules and linked root ModuleScripts that use spatial operations or types export the following conversion functions. A geometry type in a callback or aggregate signature also enables the exports. Use the same module API to convert arguments for its functions and callbacks.

| Luau call | Result |
|---|---|
| `api["$fromVector3"](native)` | A frozen Pristine `Vector3` for a native Vector3 with finite components. |
| `api["$fromCFrame"](native)` | A frozen Pristine `CFrame` for a native CFrame with finite components and a right-handed orthonormal rotation within the tolerance above. |
| `api["$toColor3"](value)` | Converts a color from this runtime to native `Color3.fromRGB(r, g, b)`. Author a `Color3` with pure `Engine.rgb(r: int, g: int, b: int)`. Each channel must be in the inclusive range 0–255. |
| `api["$toVector3"](value)` | A native Vector3 constructed from a Pristine `Vector3` belonging to this runtime. |
| `api["$toCFrame"](value)` | A native CFrame constructed from a Pristine `CFrame` belonging to this runtime. |

Each helper returns `nil` for the wrong kind. Inbound conversion also returns `nil` for invalid components or rotation. Outbound conversion returns `nil` if any component exceeds the finite binary32 range. Conversion to native precision leaves the original Pristine value intact. Public entries check the runtime brand, including when a host passes geometry inside an array.

For example, given a Pristine function `move(p: CFrame) -> CFrame`, a Roblox host can pass a model pivot through it:

```luau
local pose = assert(api["$fromCFrame"](model:GetPivot()))
model:PivotTo(assert(api["$toCFrame"](api.move(pose))))
```

In an ordinary Luau signal handler, convert the native argument before calling a Pristine export. For a returned Pristine callable, call its `invoke` field with the converted argument. For example, if `api.callback()` returns a function from `Vector3` to `Vector3`:

```luau
local transform = api.callback()
local function onDirection(nativeDirection)
    local v = api["$fromVector3"](nativeDirection)
    if v == nil then return nil end
    return api["$toVector3"](transform.invoke(v))
end
```

In standalone Lune, inbound conversion works with values from `@lune/roblox` through the built-in `typeof`. For outbound conversion, provide the constructors in the generated module's environment when loading it:

```luau
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local fs = require("@lune/fs")
local api = luau.load(fs.readFile("api.luau"), {
    environment = {Vector3 = rbx.Vector3, CFrame = rbx.CFrame, Color3 = rbx.Color3},
    injectGlobals = true,
})()
```
