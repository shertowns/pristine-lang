# Roblox bindings

The offline catalog comes from Roblox’s [Full API dump](https://setup.rbxcdn.com/version-f5b76192db064e09-Full-API-Dump.json). It covers 983 classes, 9,294 declarations and 682 enum families. Native calls run in Roblox and headless `r-engine`. `pristine run` and `pristine test` default to `r-engine` for native Roblox code, and `--backend lune` remains for compatibility. The reference interpreter reports `E0301` for them.

## Inspect and generate

Start with the embedded catalog. These commands need neither Python nor network access.

```sh
pristine bindings stats
pristine bindings inspect Model GetBoundingBox call
pristine bindings inspect Part Touched connect
pristine bindings inspect Script Source write
pristine bindings props Humanoid --json
pristine bindings enums PlaybackState
pristine bindings generate > api.json
pristine bindings generate Part > part.json
pristine bindings luau > RobloxAPI.luau
pristine bindings luau Plugin --plugin > PluginAPI.luau
pristine bindings generate --reviewed > engine.json
```

| Query | What to check |
|---|---|
| `Model GetBoundingBox call` | `native.returns` lists `CFrame` and `Vector3`. Check `native.effects` and `native.realm` before calling. |
| `Part Touched connect` | `declared_on` identifies `BasePart`. A class filter includes inherited members. |
| `Script Source write` | `scriptable` is false. Use `restriction` and `plugin_scriptable` to distinguish game and plugin access. |

`generate` includes the hierarchy, enums, defaults, tags, thread safety and a separate row for each access. Property reads and writes have independent permissions. Use `generate --reviewed` to preserve the 0.6.0 Engine JSON format.

`luau` produces a ModuleScript that makes no engine calls when loaded. A class filter omits enum tables. Reserve `--plugin` for Studio plugins. Roblox still checks [script capabilities](https://create.roblox.com/docs/scripting/capabilities) and execution context.

Place the generated `RobloxAPI` module beside the calling script.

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

Pass Roblox’s `Enum.Material.Neon` to setters. The generated `api.enums.Material.Neon` holds the integer code. For a callback, use `api.classes.BindableFunction.install.OnInvoke(instance, handler)` and pass `nil` to clear it.

## Native calls from Pristine

Add `"roblox"` to `capabilities` in `pristine.toml` and declare `io(roblox)` on functions making native calls. This capability grants broad access. For narrower permissions and reference tests, use [Engine handles](#source-handles--dump-driven-properties).

Save these functions in `round.pr`, then run `pristine check round.pr` and `pristine emit round.pr -o round.luau`.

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

pub fn roundLabel(life: Lifetime, parent: Roblox.Folder) uses reads, writes, io(roblox) {
    let label = Roblox.newIn(life, "StringValue")
    label.setName("Round")
    label.setParent(parent)
}
```

| Operation | Rule |
|---|---|
| `Roblox.game()`, `Roblox.getService("Lighting")`, `Roblox.new("Part")` | Use literal class names. Only creatable classes support construction. The caller manages each new instance’s lifetime. |
| `Roblox.newIn(owner, "Part")`, `Roblox.cloneIn(owner, source)` | A `Scope`, `AppScope` or `Lifetime` destroys the instance at cleanup, even after reparenting. A clone returns `Option<Roblox.Instance>`. Registration on an ended lifetime destroys the instance immediately and reports an error. |
| `Roblox.cast(x, "Part")`, `Roblox.fromHandle(h)` | A cast returns `Option<Roblox.Part>`. A bridged handle retains Engine destruction restrictions, including when a parent is cleared or destroyed. Clone it with `Roblox.cloneIn` or `Engine.clone`. |
| `part.Material`, `part.setMaterial(Enum.Material.Neon)` | Declare `reads` or `writes` respectively. Instance reads and returns use `Option`. Setters accept subtypes or `None`. |
| `m.GetBoundingBox()` | Methods require `reads, writes`. Check `native.effects` for `yields` and service capabilities. |
| `part.onTouched(handler)`, `f.setOnInvoke(handler)` | These handlers cannot yield. Dispose the returned `Connection` or transfer it to a scope. |
| Signals and method registrations | Signals expose `.Connect(handler)` and `.Wait()`. Methods returning an RBXScriptConnection, including `SubscribeAsync`, now return `Connection`. Use `dispose(c)` or `owner.own(c)`. Only borrowed host connections use `.Connected` and `.Disconnect()`. |

For a name collision use `Roblox.read`, `write`, `call`, `connect` or `install` with a literal member name, as in `Roblox.write(part, "Name", "Spawn")`. The same static checks apply.

Headless `r-engine` (pinned 0.41.0, see [Tool setup](../../../CONTRIBUTING.md#tool-setup)) is the default backend for native Roblox code. On `r-engine`, `BasePart.CurrentPhysicalProperties`, setting or clearing `CustomPhysicalProperties`, `BasePart` assembly velocity (`AssemblyLinearVelocity` and `AssemblyAngularVelocity`) and `Humanoid.StateChanged` subscriptions work directly. For movement tests on `r-engine`, place a rig in `Workspace` and step physics rather than testing a detached `Humanoid`. `Humanoid.MoveDirection` changes immediately on a rig after `Move`, while `GetMoveVelocity` can lag by a physics step, so check `MoveDirection` and `WalkSpeed` for immediate command tests. In client tests, read `Players.LocalPlayer` (an `Option`) instead of constructing a `Player`. `Players.simulated()` is server-only. Use Studio Play for actual gameplay validation.

Explicit `--backend lune` (Lune 0.11.2) behaves differently. Some catalog events are missing, including `Humanoid.StateChanged` on instances borrowed through `Roblox.fromHandle`, so pass state changes directly to your handler in Lune tests. Pristine's Lune test adapter initializes `AssemblyLinearVelocity` and `AssemblyAngularVelocity` to zero with readback and emulates world-space `human.Move(direction, false)` and `human.GetMoveVelocity()` without advancing physics. Under that adapter, `GetMoveVelocity` returns intended velocity from `WalkSpeed`, preserves fractional input up to `WalkSpeed` and stops on zero.

If a call requires `io(roblox)` and returns an option, bind the result before unwrapping it. Write `let part = Roblox.cast(i, "Part")` followed by `if let p = part[] { ... }`. The speculative expression inside `if let` or to the left of `??` cannot perform that effect.

### Realms and callbacks

Read `native.realm`, `native.context`, `native.effects` and any `native.restriction` in `bindings inspect`. Studio's `scriptable` flag describes host access, which may still require a Pristine adapter. Service lookups take a literal service name, including calls through `DataModel`. Checks use the statically known class. Validate raw values supplied by the host at the application boundary.

- HTTP requests run on the server or in Studio plugins. Local helpers such as `UrlEncode` remain available in client code. Rendering and local player access require a client package. See [HttpService](https://create.roblox.com/docs/reference/engine/classes/HttpService) and [RunService](https://create.roblox.com/docs/reference/engine/classes/RunService).
- Native methods with the Roblox `Consequences` capability require a server package and `io(moderation)`. Reading or changing `Sandboxed` or `Capabilities` requires `io(capability_control)`. Add the corresponding names to the package manifest alongside `roblox`. Roblox still enforces its [own permissions](https://create.roblox.com/docs/reference/engine/enums/SecurityCapability).
- Use `game.bind_to_close` for coordinated shutdown and `Parallel` workers for parallel execution. Pristine rejects direct parallel callback registration and shared table access. Serial Actor messaging is available.

When Studio gives an argument the opaque type `Function`, inspect `native.arguments` for a checked Pristine signature. Pass the original closure or named function to a checked slot.

When Luau calls a Pristine export with a `fn(...)` parameter, pass a compatible callable returned by the same emitted module. A raw Luau function or a hand-built table fails the runtime signature check with `E0301`. You can also export a function that takes data and calls the handler inside Pristine.

| Callback | Contract |
|---|---|
| [DataStore](https://create.roblox.com/docs/reference/engine/classes/GlobalDataStore#UpdateAsync) and MemoryStore map `UpdateAsync` | Pure `fn(Roblox.Tuple) -> Roblox.Tuple in no_yield`. The transform can run repeatedly. It cannot acquire resources. A direct `Roblox.callback(...)` is rechecked. An opaque `Roblox.Function` or an unknown function parameter loses the information needed for this check. |
| RunService frame events and `BindToRenderStep`, `BindToSimulation`, `BindToAnimation` | Use `in frame`. The three methods take a handler with a `number` time step. Each returns a `Connection`. Disposing a render binding unbinds its name. Use unique names across scripts. |
| [MarketplaceService](https://create.roblox.com/docs/reference/engine/classes/MarketplaceService#BindReceiptHandler) `BindReceiptHandler` and `ProcessReceipt` | Server handlers can yield. They receive `Roblox.Dictionary` and return `Enum.ReceiptDecision` or `Enum.ProductPurchaseDecision` respectively. The registering package needs the callback's capabilities. |

Frame handlers can read and write native properties and call selected local methods such as `GetPivot`, `SetAttribute` and `Raycast`. Check `native.context` for each operation. Acquire services, create or destroy instances and register handlers outside the frame. Transfer each returned `Connection` to its owner with `life.own(c)`.

For an atom named `state`, read the latest snapshot with `state.get()` in the frame handler. Atom writes require `in no_yield` or `in serial`. For example, update cursor state when focus changes and apply it on each render step.

Disposal suppresses queued deliveries and leaves an invocation already in progress free to finish. A queued receipt whose handler was removed returns `NotProcessedYet`. Keep grants idempotent.

This pure transform reads the current integer from slot zero. Pass it to `store.UpdateAsync("balance", increment)` in a server package. Use a schema-specific policy for malformed or missing data.

```pristine
pub fn increment(args: Roblox.Tuple) -> Roblox.Tuple in no_yield {
    match Roblox.asInt(args.get(0)) {
        Some(balance) => Roblox.tuple(balance + 1),
        None => Roblox.tuple(None)
    }
}
```

### Native values

- `Roblox.value(v)` boxes a variant. `Roblox.asBool`, `asInt`, `asNumber`, `asString`, `asArray` and `asDictionary` return options. The last two accept plain tables with dense positive integer keys or string keys respectively. An empty table fits either shape. Check nested values separately.
- `Roblox.array(...)` and `Roblox.tuple(...)` use zero-based `.get(i)` and `.len()`. Tuples preserve nil slots and expand in the final variadic position. `Roblox.dictionary("k", v)` uses `.get("k")`. Use `Roblox.callback(|args| { args })` for a packed-tuple callback.
- `Instances` maps to `Array<Roblox.Instance>`. Scalars, binary strings and supported spatial values convert directly. Host datatypes such as `Roblox.TweenInfo` stay opaque. `Enum.Font` and `Font` are distinct.
- `Roblox.physicalProperties(...)` produces `Roblox.PhysicalProperties` from `Enum.Material` or 3, 5 or 6 numeric arguments (density, friction, elasticity, friction weight, elasticity weight, acoustic absorption). Its read-only fields are `Density`, `Friction`, `Elasticity`, `FrictionWeight`, `ElasticityWeight` and `AcousticAbsorption`. Inspect the constructor with `pristine bindings inspect PhysicalProperties new call`.
- Native `Roblox.*` values such as `Roblox.Dictionary` and `Roblox.Motor6D` cannot live inside `atom<T>`, even wrapped in `Option` (`E0232`). Capture native `Roblox.Motor6D` handles in closures and store copyable transform data such as `CFrame`, `Vector3` or plain records in atoms.

Packing, unpacking and reading local collections are pure. In a retryable transform, decode the snapshot on each invocation and construct a fresh value from it. For instance, `Roblox.asDictionary(args.get(0))` checks the saved record. If it returns `Some(record)`, use `Roblox.asArray(record.get("items"))` to check the item list.

This function reads `part.CurrentPhysicalProperties` and keeps `Density`, `Friction`, `FrictionWeight` and `AcousticAbsorption` while setting elasticity to 0 and elasticity weight to 100. Reset custom properties with `part.setCustomPhysicalProperties(None)`.

```pristine
pub fn setZeroElasticity(part: Roblox.Part) uses reads, writes, io(roblox) {
    let current = part.CurrentPhysicalProperties
    let props = Roblox.physicalProperties(
        current.Density,
        current.Friction,
        0,
        current.FrictionWeight,
        100,
        current.AcousticAbsorption
    )
    part.setCustomPhysicalProperties(Some(props))
}
```

`r-engine` supplies `part.CurrentPhysicalProperties` and supports setting or clearing `CustomPhysicalProperties`. Under `--backend lune`, Lune 0.11.2 has no default for `part.CurrentPhysicalProperties`. Use `Roblox.physicalProperties(Enum.Material.Ice)` for material defaults there.

## Choosing a catalog

An installed CLI uses its embedded snapshot by default. Choose one override per invocation. Both the CLI and Cargo read local Studio JSON directly in Rust, without Python or a network connection. LIVE refresh requires Python 3.9+.

| Scope | Studio LIVE | Local JSON |
|---|---|---|
| One bindings command | `pristine bindings stats --latest` | `pristine bindings stats --dump studio.json` |
| Compilation or source build | `PRISTINE_API_DUMP=latest` | `PRISTINE_API_DUMP=/path/to/studio.json` |

Use the same local file for repeatable checks and builds. The loader accepts standard and Full Studio API dumps up to 64 MiB. It validates the hierarchy, member types and access metadata before selecting the catalog. A standard dump may refer to a class it omits. That class stays opaque. Invalid files fail the command.

Explicit LIVE requests check the [current deployment](https://clientsettingscdn.roblox.com/v2/client-version/WindowsStudio64/channel/LIVE) and fail if it cannot refresh. The CLI caches validated dumps by deployment.

When Cargo runs [the build script](../build.rs) without an override, it tries LIVE, caches under `target/pristine-api-cache/` and warns before falling back to checked-in catalogs. Use `PRISTINE_FETCH_API_DUMP=require` to fail on refresh errors. For offline builds set `PRISTINE_API_DUMP_OFFLINE=1` or `CARGO_NET_OFFLINE=true`. Cargo’s `--offline` flag alone does not set those variables.

```sh
PRISTINE_API_DUMP="$PWD/studio.json" pristine check round.pr
env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo build --locked --release -p pristine
```

Downloads use [Python's verified TLS context](https://docs.python.org/3/library/ssl.html#ssl.create_default_context) and load the system CA bundle when Python's default store is empty. Set `SSL_CERT_FILE` or `SSL_CERT_DIR` for custom roots. Certificate and hostname verification stay enabled.

## Pin and reproduction

Verify deployment `version-f5b76192db064e09` against [the pinned hashes](pins.json). The [maintainer extractor](extract.py) writes [catalog.json](catalog.json), [enum_items.txt](enum_items.txt) and [properties.txt](properties.txt) together. The [reviewed Engine adapters](review.json) keep a separate pin.

```sh
curl -fsSL https://setup.rbxcdn.com/version-f5b76192db064e09-Full-API-Dump.json -o /tmp/pristine-api.json
python3 crates/pristine/bindings/extract.py /tmp/pristine-api.json --check
python3 crates/pristine/bindings/extract.py --fetch --check
python3 -m unittest discover -s tools -p test_bindings.py
PRISTINE_API_DUMP_OFFLINE=1 cargo test --locked -p pristine --test roblox_api --test bindings
```

Run `extract.py --fetch` to update the checked-in native snapshot, `--allow-unpinned` for an unpinned local dump, or `--emit-dir DIR` to write the three compiler catalogs to another directory.

## Source handles & dump-driven properties

[Engine handles](../../../docs/llm-reference.md#6-roblox-engine-client-enums-properties-and-ui) support `h.Prop` with `reads` and `h.setProp(v)` with `writes`. The compiler checks read-only tags and permissions against [properties.txt](properties.txt).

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

- `Engine.waitForChild` requires a finite positive timeout. A cloned owner must be consumed once by `Engine.dispose` or `parent_to`. Tree, tag and hit queries filter protected and unreviewed classes.
- `Engine.datastoreUpdate` may retry a pure, non-yielding transform. `None` cancels. Successful transforms preserve user IDs and metadata. `Engine.datastoreUpdateUser` associates a positive user ID. Include it in the key for [deletion templates](https://create.roblox.com/docs/cloud-services/data-stores/right-to-be-forgotten).
- `Engine.datastoreGetFresh` spends read budget on an uncached read. `Engine.datastoreSet` overwrites metadata and user IDs. `Engine.guid()` needs `io(entropy)` and is deterministic in tests.
- Engine, UI and remote callbacks run in `no_yield` or `frame`. Use `spawn(app)` or `detach(app)` for asynchronous work. Declare the callback’s effects in the registering package.
- Inspect owners with `api["$engineCounts"]()` in Luau or `resource_counts()["OwnedInstance"]` in the interpreter. Linked packages share a handle registry per realm.

### Player identity in a Luau host

Keep a reverse map from each wrapped `Player` handle to the current player. Verify membership before awarding credit.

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

## Spatial queries & geometry limits

Pristine computes in finite binary64. Native precision applies at the engine boundary. Box dimensions must be positive and at most 512 studs per axis. Blockcasts allow 1,024 studs and raycasts 15,000. Zero displacement yields `None`. Use `Module::set_model_blockcast` and `Module::queue_model_frame` for scripted reference tests.

The last argument of `Engine.raycast` and `Engine.blockcast` accepts an Engine `Model` or a native `Roblox.Model`. With `reads` and `io(roblox)`, you can pass an unwrapped `player.Character` directly to exclude that character even when another model has the same name. This works only for exclusions. Native calls still require a Luau host.

## Converting geometry in a Luau host

Standalone modules and linked roots using spatial types expose these helpers. Wrong types and values outside finite binary32 return `nil`.

| Luau call | Result |
|---|---|
| `api["$fromVector3"](native)` | Frozen Pristine `Vector3` for finite components |
| `api["$fromCFrame"](native)` | Frozen Pristine `CFrame` for finite components and right-handed orthonormal rotation (1e-4 tolerance) |
| `api["$toColor3"](value)` | Native `Color3.fromRGB(r, g, b)` from Pristine `Color3` |
| `api["$toVector3"](value)` | Native `Vector3` from Pristine `Vector3` belonging to this runtime |
| `api["$toCFrame"](value)` | Native `CFrame` from Pristine `CFrame` belonging to this runtime |

```luau
local pose = assert(api["$fromCFrame"](model:GetPivot()))
model:PivotTo(assert(api["$toCFrame"](api.move(pose))))
```

For outbound conversions in Lune, inject the constructors from `@lune/roblox`.

```luau
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local fs = require("@lune/fs")
local api = luau.load(fs.readFile("api.luau"), {
    environment = {Vector3 = rbx.Vector3, CFrame = rbx.CFrame, Color3 = rbx.Color3},
    injectGlobals = true,
})()
```

For long movement tests in Lune, keep the running transform in a Pristine `CFrame` and check native `Part.CFrame` at selected points. In Lune 0.11.2, repeatedly rotating a `Part` by reading `Part.CFrame` and writing the result back each step can accumulate enough drift to fail the 1e-4 rigid rotation check. Reading such an invalid rotation from a typed property reports `R0001: invalid CFrame rotation`, while `$fromCFrame` returns `nil` on invalid inputs.
