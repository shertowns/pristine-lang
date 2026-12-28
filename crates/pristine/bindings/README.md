# Roblox bindings

Pristine generates its native bindings from the [Studio LIVE channel](https://clientsettingscdn.roblox.com/v2/client-version/WindowsStudio64/channel/LIVE) and Roblox's [Full API dump](https://setup.rbxcdn.com/version-f5b76192db064e09-Full-API-Dump.json). The checked-in snapshot has 983 classes, 4,433 properties, 3,674 functions, 1,166 events, 21 callbacks and 682 enum families with 3,877 items. It includes classes and declarations missing from the standard dump.

## Inspect and generate

These commands use the same snapshot as the compiler. Add `--latest` to fetch the current Studio deployment or `--dump FILE` to read a local Roblox JSON dump. The latter two options require Python 3.9 or newer. The embedded snapshot works offline without Python.

```sh
pristine bindings stats
pristine bindings inspect Model GetBoundingBox call
pristine bindings inspect Part Touched connect
pristine bindings inspect Script Source write
pristine bindings props Humanoid --json
pristine bindings enums PlaybackState
pristine bindings generate > api.json
pristine bindings generate Part --latest > part.json
pristine bindings luau --latest > RobloxAPI.luau
pristine bindings luau Plugin --plugin > PluginAPI.luau
pristine bindings generate --reviewed > engine.json
```

`generate` emits JSON with the deployment, SHA-256, class hierarchy, enum items and one row per declared access. An individual property has separate read and write rows, each with its own `security` and `engine_capabilities`. Metadata also includes engine types, parameter defaults, property defaults, tags, thread safety and multiple returns. The `native` field gives the Pristine arguments, return types, effects and any statically required realm. Check `scriptable`, `plugin_scriptable` and `restriction` before using a row. The filter in `generate Part` resolves inherited members on that receiver. For an audited dump, the unfiltered output also retains inherited reviewed adapters for existing JSON consumers.

`luau` generates an importable module with native Roblox values. It includes constructors, service lookups and wrappers for permitted members. Loading it makes no engine calls. The class filter includes inherited operations and omits the enum table contents. Use `--plugin` only for a Studio plugin. The host still enforces the active [script capabilities](https://create.roblox.com/docs/scripting/capabilities), execution context and service availability.

```luau
local api = require(script.Parent.RobloxAPI)
local parts = api.classes.Part
local part = parts.new(Instance)
parts.write.Name(part, "Spawn")
parts.write.Material(part, Enum.Material.Neon)
parts.write.Parent(part, api.classes.Workspace.getService(game))
local connection = parts.connect.Touched(part, function(other)
    print(parts.read.Name(part), other.Name)
end)
connection:Disconnect()
parts.call.Destroy(part)
```

A callback uses `api.classes.BindableFunction.install.OnInvoke(instance, handler)`. Pass `nil` to clear it. The module's `api.enums.Material.Neon` is the integer code. Pass Roblox's own `Enum.Material.Neon` to a native setter.

## Native calls from Pristine

Use `Roblox.ClassName` for raw Roblox instances and `Enum.Family.Item` for enum literals. Add `"roblox"` to the crate's `capabilities` and declare `io(roblox)` on functions doing native work. This grants broad access to the scriptable Roblox API. Reserve it for trusted packages. The narrower [Engine handles](#source-handles--dump-driven-properties) retain their ownership checks and modeled behavior.

```pristine
pub fn label(parent: Roblox.Folder) -> Roblox.StringValue uses writes, io(roblox) {
    let v = Roblox.new("StringValue")
    v.setName("Round")
    v.setValue("Ready")
    v.setParent(parent)
    v
}

pub fn find(parent: Roblox.Folder) -> Option<Roblox.Instance> uses reads, writes, io(roblox) {
    parent.FindFirstChild("Round")
}

pub fn bounds(m: Roblox.Model) -> (CFrame, Vector3) uses reads, writes, io(roblox) {
    m.GetBoundingBox()
}

pub fn watch(signal: Roblox.BindableEvent) -> Connection uses writes, io(roblox) {
    signal.onEvent(|args| { assert args.len() == 1 })
}
```

- `Roblox.game()` returns the DataModel. `Roblox.getService("Lighting")` selects a service. `Roblox.new("StringValue")` requires a creatable class. Class and member names must be string literals. `Roblox.cast(instance, "Part")` returns `Option<Roblox.Part>`. `Roblox.fromHandle(h)` accepts a borrowed Engine handle.
- Read `part.Material` with `reads` and call `part.setMaterial(Enum.Material.Neon)` with `writes`. A class-valued property accepts a subtype or `None`. Class-valued properties and function results return `Option` because the dump often omits nilability. Native instances are mutable references. The caller manages their lifetime.
- Methods require both `reads` and `writes` because the dump does not describe purity. A `Yields` or `CanYield` tag additionally requires `yields`. Service calls may also require `http`, `datastore`, `messaging`, `analytics`, `marketplace` or `remotes`. Use `bindings inspect` to see the exact signature. Roblox may enforce further runtime restrictions.
- Event subscriptions such as `part.onTouched(handler)` and callback installations such as `fnObject.setOnInvoke(handler)` return a `Connection`. Transfer it to a scope or consume it with `dispose`. Handlers must be non-yielding. Signal-returning methods support `.Connect(handler)` and `.Wait()`. A raw `Roblox.RBXScriptConnection` supports `.Connected` and `.Disconnect()`.
- For names that clash with source syntax, use `Roblox.read(x, "Name")`, `Roblox.write(x, "Name", value)`, `Roblox.call(x, "Destroy")`, `Roblox.connect(x, "Touched", handler)` or `Roblox.install(x, "OnInvoke", handler)`. These forms use the same static member and permission checks.
- Roblox integers, floating-point numbers, booleans, strings, binary strings and supported spatial values convert to Pristine values. `Enum.Font` and the `Font` datatype are distinct. An `Instances` result becomes `Array<Roblox.Instance>`. Other datatypes such as `Roblox.TweenInfo` are opaque native values supplied by the host or returned by another operation. The Studio dump does not describe constructors or methods for general Luau datatypes.
- `Roblox.value(v)` boxes a variant. `Roblox.asBool`, `asInt`, `asNumber` and `asString` return options. Construct native collections with `Roblox.array(...)`, `Roblox.dictionary("key", value, ...)` and `Roblox.tuple(...)`. Use zero-based `.get(i)` and `.len()` on arrays and tuples, and `.get("key")` on dictionaries. A tuple preserves nil slots and expands in the final variadic argument. `Roblox.callback(|args| { args })` wraps a function with unspecified argument and return types as a packed-tuple callback.
- Native operations run in emitted Luau with a Roblox host. The reference interpreter reports `E0301` for these operations. The dump supplies signatures and permissions, without emulating Roblox services, predicting feature availability or describing every undocumented overload.

## Choosing a catalog

[The build script](../build.rs) refreshes the full catalog, enum index and Engine property index together when Cargo runs it. An unchanged build can reuse Cargo's output without checking the network. The compiler uses a single immutable snapshot per invocation.

1. `PRISTINE_API_DUMP=/absolute/path/to/dump.json` selects a local dump for a source build or an installed compiler. This also works offline.
2. With no override, `PRISTINE_API_DUMP_OFFLINE=1` or `CARGO_NET_OFFLINE=true` copies the checked-in catalogs during a build. Cargo's `--offline` flag alone does not set either variable for the build script.
3. Otherwise a source build tries LIVE, caches validated downloads under `target/pristine-api-cache/`, and warns before falling back to the checked-in catalogs if a download fails or Python is unavailable. Use `PRISTINE_FETCH_API_DUMP=require` to make failure fatal in this mode.
4. An installed compiler uses its embedded snapshot by default. Set `PRISTINE_API_DUMP=latest` to check LIVE for each invocation, with a deployment-keyed user cache. An explicit live request fails if it cannot refresh. Explicit `bindings --latest` and `--dump` options select the input for that command only.

```sh
PRISTINE_API_DUMP=latest pristine check game/server
PRISTINE_API_DUMP=latest pristine emit game/server -o game.luau
PRISTINE_API_DUMP="$PWD/studio.json" pristine bindings stats
env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo build --locked --release -p pristine
```

The downloader uses [Python's verified TLS context](https://docs.python.org/3/library/ssl.html#ssl.create_default_context). When Python has no default trusted CAs, it loads the system CA bundle when available. Set `SSL_CERT_FILE` or `SSL_CERT_DIR` to use your own trusted roots. Verification and hostname checks remain enabled.

## Pin and reproduction

Deployment `version-f5b76192db064e09` has Full API SHA-256 `5f6076a8db5f6bf5c4469fef1ed9a03c2d4ee05d82dcaddd092b28630672b0de`. The [normalized catalog](catalog.json), [enum index](enum_items.txt) and [property index](properties.txt) are generated together. The original [standard API dump](https://setup.rbxcdn.com/version-f5b76192db064e09-API-Dump.json) has SHA-256 `a54aff836124321fd6d4d5d8083a2113848e66b15c678eca0b0aa7a0a8b121b3`. Both files reproduce the same audited Engine excerpt. The reviewed adapters stay pinned until their inputs and policies are reviewed separately.

```sh
curl -fsSL https://setup.rbxcdn.com/version-f5b76192db064e09-Full-API-Dump.json -o /tmp/pristine-api.json
python3 crates/pristine/bindings/extract.py /tmp/pristine-api.json --check
python3 crates/pristine/bindings/extract.py --fetch --check
python3 -m unittest discover -s tools -p test_bindings.py
PRISTINE_API_DUMP_OFFLINE=1 cargo test --locked -p pristine --test roblox_api --test bindings
```

The live check detects a change in deployment. To update the checked-in native snapshot, use `python3 crates/pristine/bindings/extract.py --fetch` and review the generated changes. To regenerate from an unpinned local input, provide `--allow-unpinned`. To write just the three compiler catalogs to a separate directory, provide `--emit-dir DIR`.

## Reviewed Engine adapters

The catalog carries raw Studio parameter names and types alongside the checked signatures. Each overload lists every required argument and its ordered returns. The timeout overload requires finite, strictly positive seconds. A timeout produces an optional handle. Clone produces an optional owned handle. The internal `WaitForChild` helper validates the timeout before dispatch and applies the handle predicate to both receiver and result. [Instance.WaitForChild](https://create.roblox.com/docs/reference/engine/classes/Instance#WaitForChild) and [Instance.Clone](https://create.roblox.com/docs/reference/engine/classes/Instance#Clone)

`GlobalDataStore` declares `UpdateAsync` and `DataStore` inherits it. `Engine.datastoreUpdate(store, key, |cur| ...)` runs a pure, `no_yield` transform so Roblox retries on contention stay side-effect free. Returning `None` cancels the write. A successful transform carries through each attempt's user IDs and metadata. Use `Engine.datastoreGetFresh(store, key)` for a [verification read after an ambiguous write](https://create.roblox.com/docs/cloud-services/data-stores/versioning-listing-and-caching#disable-caching). This opts out of the local cache and consumes read budget. `Engine.datastoreSet` replaces the value and supplies no metadata or user IDs. Use it only when that is intended. [GlobalDataStore.UpdateAsync](https://create.roblox.com/docs/reference/engine/classes/GlobalDataStore#UpdateAsync)

`AudioPlayer.IsPlaying` has public read security and engine-only write security. The catalog preserves the dump's exact write label. `Object.ClassName` also denies writes through its `ReadOnly` tag. `Instance.Name` supplies a writable control. [AudioPlayer.IsPlaying](https://create.roblox.com/docs/reference/engine/classes/AudioPlayer#IsPlaying) and [Object.ClassName](https://create.roblox.com/docs/reference/engine/classes/Object#ClassName)

## Source handles & dump-driven properties

Pristine source works directly with nominal Roblox handles (`Instance`, `Folder`, `AudioPlayer`, `Model`, `Player`, `OwnedInstance`, `BasePart`, `Part`, `MeshPart`, `Humanoid`, `Sound`, `ProximityPrompt`, `Highlight`, `Attachment`, lights, `ParticleEmitter`, and client-only `Camera`, `CameraSubject`, and GUI handles). Any typed handle supports dump-driven property reads (`h.Prop`, `uses reads`) and writes (`h.setProp(v)`, `uses writes`), validated statically against `properties.txt`.

```pristine
pub fn find(root: Folder, name: string) -> Option<Instance> uses reads, yields {
    Engine.waitForChild(root, name, 1.0)
}

pub fn playing(h: Instance) -> bool uses reads in no_yield {
    match Engine.asAudioPlayer(h) { Some(a) => a.IsPlaying, None => false }
}

pub fn copyTo(src: Folder, parent: Folder) -> Instance uses reads, writes in no_yield {
    match Engine.clone(src) {
        Some(owner) => parent_to(owner, parent),
        None => Engine.asInstance(parent),
    }
}
```

Standalone modules expose `["$engineHandle"](raw)` to wrap eligible Roblox instances for testing or Luau interop; linked packages within a realm share one handle registry. Protected and unreviewed classes are rejected at the boundary and filtered from `Engine.findChild`, `Engine.parent`, `Engine.getChildren`, `Engine.waitForChild`, `Engine.getTagged`, and `Engine.hitInstance`.

A successful `Engine.clone` `Some(owner)` arm must consume `owner` exactly once via `Engine.dispose(owner)` or `parent_to(owner, parent)` (with unwind-safe cleanup if a preceding statement panics). `resource_counts()["OwnedInstance"]` in the reference interpreter and `["$engineCounts"]()` in standalone emitted Luau expose `acquired`, `released`, and `transferred` counts.

## Server Players, Analytics & Services

Server crates have direct built-in access to `Players` (`Engine.getPlayers`, `Engine.userId`, `Engine.underPlayers`, `Engine.character`, `Engine.currentCharacter`, `Engine.kick`, `Engine.playerAdded`, `Engine.playerRemoving`), `AnalyticsService` (`Engine.logCustomEvent`), `DataStoreService` (`Engine.datastoreGet`/`GetFresh`/`Set`/`Remove`/`Update`), `HttpService` (`Engine.httpGet`/`Post`), `MessagingService` (`Engine.messagingPublish`/`Subscribe`), and `MarketplaceService` (`Engine.userOwnsGamePass`, `Engine.promptProductPurchase`/`GamePassPurchase`).

Event callbacks (`Engine.playerAdded`, `Engine.playerRemoving`, `Engine.onTouched`, `Engine.onPromptTriggered`, `Engine.onInputBegan`, `UiView.on_click`, `Remote.onServer`/`onClient`, etc.) run in `no_yield` (or `frame` for `Heartbeat`/`RenderStep`), allow any non-yielding effects (`reads`, `writes`, `io(remotes)`, `io(analytics)`, `io(marketplace)`, `io(entropy)`), and may submit async background tasks via `spawn(app)`/`detach(app)`; all used and latent effects are charged to the registering crate's capabilities.

### Player identity in a Luau host

For standalone modules or mixed Luau/Pristine hosts, keep a reverse map keyed by the wrapped `Player` handle from `["$engineHandle"]`:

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
local payee = playerByHandle[ledger.recipient(credit)]
if payee and payee.Parent == players then award(payee) end
```

## Spatial queries & frame callbacks

Source spatial arithmetic uses finite binary64 components; Roblox geometry uses native precision at the engine boundary (`Engine.pivot`, `Engine.pivotTo`, `Engine.raycast`, `Engine.raycastAll`, `Engine.blockcast`, `Engine.partsInBox`, `Engine.partsInRadius`, `Engine.hitDistance`/`hitPosition`/`hitNormal`/`hitInstance`, `Engine.heartbeat`, `Engine.renderStep`, `Engine.cameraOverride`).

Box dimensions must be positive and at most 512 studs per axis; blockcast displacement is at most 1,024 studs (raycast up to 15,000 studs). Zero displacement yields `None`. The Rust reference host supports scripted collision results via `Module::set_model_blockcast` (including an optional hit `ModelInstance` for `Engine.hitInstance`) and frame pulses via `Module::queue_model_frame`.

## Converting geometry in a Luau host

Standalone modules and linked root ModuleScripts that use spatial operations or types export conversion helpers for Luau hosts:

| Luau call | Result |
|---|---|
| `api["$fromVector3"](native)` | A frozen Pristine `Vector3` for a native Vector3 with finite components. |
| `api["$fromCFrame"](native)` | A frozen Pristine `CFrame` for a native CFrame with finite components and a right-handed orthonormal rotation within 1e-4 tolerance. |
| `api["$toColor3"](value)` | Converts a Pristine `Color3` (from `Engine.rgb(r, g, b)`) to native `Color3.fromRGB(r, g, b)`. |
| `api["$toVector3"](value)` | A native `Vector3` constructed from a Pristine `Vector3` belonging to this runtime. |
| `api["$toCFrame"](value)` | A native `CFrame` constructed from a Pristine `CFrame` belonging to this runtime. |

Each helper returns `nil` for the wrong kind or out-of-range components (exceeding finite binary32). For example, given a Pristine export `move(p: CFrame) -> CFrame`:

```luau
local pose = assert(api["$fromCFrame"](model:GetPivot()))
model:PivotTo(assert(api["$toCFrame"](api.move(pose))))
```

In standalone Lune, provide `@lune/roblox` constructors in the loaded module's environment when calling outbound converters:

```luau
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local fs = require("@lune/fs")
local api = luau.load(fs.readFile("api.luau"), {
    environment = {Vector3 = rbx.Vector3, CFrame = rbx.CFrame, Color3 = rbx.Color3},
    injectGlobals = true,
})()
```

Use `Engine.datastoreUpdateUser(store,key,user_id,transform)` to associate a positive user ID with a saved value. The adapter preserves existing IDs and metadata on each transform attempt. A cancelled write adds no user ID. Include the ID in the key itself for [Roblox deletion templates](https://create.roblox.com/docs/cloud-services/data-stores/right-to-be-forgotten). `Engine.guid()` uses [GenerateGUID](https://create.roblox.com/docs/reference/engine/classes/HttpService#GenerateGUID) under `io(entropy)` to identify an individual session. Tests receive unique deterministic IDs within a provided world.
