# Roblox binding catalog

From the repository root, generate the reviewed catalog or inspect a single operation or property offline. Fetch the locked Cargo dependencies before disconnecting.

```sh
unset PRISTINE_API_DUMP
export PRISTINE_API_DUMP_OFFLINE=1
cargo run --locked --offline -- bindings generate
cargo run --locked --offline -- bindings inspect DataStore UpdateAsync call
cargo run --locked --offline -- bindings inspect AudioPlayer IsPlaying write
cargo run --locked --offline -- bindings props Humanoid --json
cargo test --locked --offline -p pristine --lib bindings::tests
cargo test --locked --offline -p pristine --test bindings
```

The catalog carries raw Studio parameter names and types alongside the checked signatures. Each overload lists every required argument and its ordered returns. The timeout overload requires finite, strictly positive seconds. A timeout produces an optional handle. Clone produces an optional owned handle. The internal `WaitForChild` helper validates the timeout before dispatch and applies the handle predicate to both receiver and result. [Instance.WaitForChild](https://create.roblox.com/docs/reference/engine/classes/Instance#WaitForChild) and [Instance.Clone](https://create.roblox.com/docs/reference/engine/classes/Instance#Clone)

`GlobalDataStore` declares `UpdateAsync` and `DataStore` inherits it. `Engine.datastoreUpdate(store, key, |cur| ...)` runs a pure, `no_yield` transform so Roblox retries on contention stay side-effect free. Returning `None` cancels the write. A successful transform carries through each attempt's user IDs and metadata. Use `Engine.datastoreGetFresh(store, key)` for a [verification read after an ambiguous write](https://create.roblox.com/docs/cloud-services/data-stores/versioning-listing-and-caching#disable-caching). This opts out of the local cache and consumes read budget. `Engine.datastoreSet` replaces the value and supplies no metadata or user IDs. Use it only when that is intended. [GlobalDataStore.UpdateAsync](https://create.roblox.com/docs/reference/engine/classes/GlobalDataStore#UpdateAsync)

`AudioPlayer.IsPlaying` has public read security and engine-only write security. The catalog preserves the dump's exact write label. `Object.ClassName` also denies writes through its `ReadOnly` tag. `Instance.Name` supplies a writable control. [AudioPlayer.IsPlaying](https://create.roblox.com/docs/reference/engine/classes/AudioPlayer#IsPlaying) and [Object.ClassName](https://create.roblox.com/docs/reference/engine/classes/Object#ClassName)

## Pin and reproduction

Studio for Windows 64-bit build `0.751.0.7511605`, deployment `version-f5b76192db064e09`, was identified by Roblox's live channel response. The full API dump has SHA-256 `a54aff836124321fd6d4d5d8083a2113848e66b15c678eca0b0aa7a0a8b121b3`. The offline build embeds the reviewed class headers and member records. [Roblox build endpoint](https://clientsettingscdn.roblox.com/v2/client-version/WindowsStudio64/channel/LIVE) and [pinned official dump](https://setup.rbxcdn.com/version-f5b76192db064e09-API-Dump.json)

```sh
curl -fsSL https://setup.rbxcdn.com/version-f5b76192db064e09-API-Dump.json -o /tmp/pristine-api.json
python3 crates/pristine/bindings/extract.py /tmp/pristine-api.json --check
```

To review a new deployment, update the upstream identity in the extractor, reproduce the excerpt, check the selected member records and inheritance against the documentation, and update the review and its digest in the compiler. Every build of the catalog checks both input digests.

The same extractor reproduces both the [enum item catalog](enum_items.txt) and the [property catalog](properties.txt) from that deployment. Each enum row gives the family, integer value, canonical spelling, and legacy aliases that are valid source identifiers (for example, `Enum.Material.Aluminum` resolves to `Enum.Material.Foil`). Each property row gives the declaring class, property identifier, mapped Pristine type (`bool`, `int`, `number`, `string`, `Color3`, `Vector2`, `Vector3`, `CFrame`, `UDim`, `UDim2`, `Font`, or pinned `Enum.*`), and `rw`/`ro` writability derived from `Security`, `ReadOnly` tags, and ordinary script capabilities.

## Choosing a catalog

[The build script](../build.rs) selects enum and property catalogs in this order.

1. If `PRISTINE_API_DUMP` is set, extract from that local file with Python. This override also applies during offline builds.
2. With no override, `PRISTINE_API_DUMP_OFFLINE=1` or `CARGO_NET_OFFLINE=true` copies the checked-in catalogs. Cargo's `--offline` flag alone does not set either variable for the build script.
3. Otherwise, try the current Studio API dump with Python and cache downloads by version under `target/pristine-api-cache/`. If extraction fails or Python is unavailable, use the checked-in catalogs. Set `PRISTINE_FETCH_API_DUMP=require` to make such failures fatal in this mode.

To select the checked-in catalogs for a single build without changing your shell settings, run `env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo build --locked --release -p pristine`.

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
