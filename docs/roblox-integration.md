# Roblox integration, remotes, and native UI

Back to the [CLI and guide index](compiler-cli.md).

## Building a local Roblox place

When a project runtime check reports a source location, the generated Luau identifies it by realm, root package name, dependency aliases, and source file. For example, `shared/save_inventory_rules/protocol/src/lib.pr:20:46 at byte 1091` identifies an expression in the root's `protocol` dependency. Lines and character columns start at one. UTF-8 byte offsets start at zero. Moving the same package graph to another checkout preserves these strings in both standalone project output and linked ModuleScripts. Compiler diagnostics on the build machine still identify the physical file.

`pristine check PROJECT --rojo FILE.project.json` compiles the package graph, runs Rojo locally, and checks the physical link. `pristine build PROJECT --rojo FILE.project.json -o PLACE.rbxlx` performs the same link and atomically publishes the resulting XML place. Both accept paths relative to the working directory. Install Rojo 7 on PATH or set `PRISTINE_ROJO` to its executable. The integration fixture uses Rojo 7.7 and the project's Lune runner.

For a development server place, add `--dev-blocked-wait-ms 250` to the build command. If a registered shutdown handler is still awaiting an app task after 250 milliseconds, the server warns once for that await. The warning identifies the handler and task, includes both stacks, and explains that root close is waiting for the handler. Inspect the task stack for the wake source, such as a lease watch. The timer only observes the wait. Ordinary builds omit the timer and warning code.

Run `cargo test --offline --test placement blocked_shutdown_wait_uses_development_clock` to exercise the generated place with a virtual clock. The fixture checks a fast wake, a healthy lease across the threshold, and the eventual ownership-loss wake followed by handler completion and root cleanup. It also runs the same waits in a production build.

Set `[crate].realm` to `server`, `client`, `shared`, or `plugin`. Omission defaults to `shared`. Every dependency must be shared or match its importer's realm, including plugin dependencies. A place build accepts a single realm root or a server and client root together. Each root has its own dependency graph and runtime.

To link both realms into one place, use `pristine build SERVER --client CLIENT --rojo layout.project.json -o game.rbxlx`. The matching `check` command omits the output flag. Mark the boot scripts `-- pristine:bootstrap server` and `-- pristine:bootstrap client`. Mark each package copy `-- pristine:module server/PACKAGE` or `-- pristine:module client/PACKAGE`, including a separate copy for each realm that imports a shared dependency. Same-named remotes in the two graphs must agree on the ordered wire fields, payload types, and limits. Both link against the same resolved place, and the destination is replaced after both pass. The [dive steering example](../examples/dive-steering/README.md) runs one server and two client sessions from that output.

For a single realm, use normal Rojo mapping to place a source file containing exactly `-- pristine:module PACKAGE_NAME` for each crate, and one containing exactly `-- pristine:bootstrap` for the startup script. An inline Rojo `$properties.Source` works too. Names refer to declared crate names. The linker replaces these markers in Rojo's resolved place. Each package gets a separate ModuleScript containing its checked functions, with direct dependency loads targeting the resolved service and child names. The bootstrap requires the root module. A graph with a [host-supplied library](host-interop.md#using-an-initialized-luau-library) starts when the game calls `$bindHost`. Other graphs start on first load. Each package installs its functions after its dependencies and calls its optional `fn init(app: AppScope)` once. The root then calls its existing optional `pub fn start()` with no arguments and discards the result. Both entries must be non-generic and cannot fail or await. An initializer takes its handle by value and returns unit. The root creates one realm coordinator and shares the task runtime with every dependency.

Trusted Luau adapters can require the generated root ModuleScript and read `module["$realm"]`. Its copyable `app` exposes `spawn(work)`, `detach(work)` and `own(dispose)`. Work follows the task ABI below. Rejection returns `{tag = "Err", work = work}` with the original captures. Pass a disposer closure to transfer a resource to the root. On the server, `realm.bindToClose(handler)` registers a yieldable callback and returns `{tag = "Ok"}`. Once shutdown begins, registration returns `{tag = "Err", handler = handler}`. The server bootstrap registers one native callback, waits for all handlers, closes the root, and reports task and cleanup failures. The client keeps its root for the realm lifetime and rejects shutdown registration.

The place target supports these source forms. The ordinary source checker verifies their types, effects and crate realm. Runtime execution of realm operations requires the linked place.

- Pass or copy an `AppScope` by value, including into a task or shutdown closure. `app.own(local_owner)` transfers a lexical scope or resource's cleanup to the root. Root cleanup cannot await. Only the bootstrap can drain the root.
- Submit work with an immediate exhaustive `match spawn(app) { ... } { Ok(finished) => { ... }, Err(work) => dispose(work) }`. `detach(app)` has the same admission contract. Submission requires `writes`. A successful arm may copy the completion into the shutdown closure. The rejection arm must dispose the returned work immediately.
- A server crate can call `game.bind_to_close(|| { ... })` with `writes`. The source result is `Result<(), ()>` with `Err` indicating that registration has sealed. The handler may yield or await. Its calls charge latent authority to the registering function and must fit the crate capability manifest.
- `finished.await()` produces an exhaustive match with `Done(value)`, `Cancelled`, and `Panicked(panic)`. A task returning a concrete, copyable `T` produces `Completion<T>`. A statement-only body produces `Completion<()>`. Resource owners, including owners nested in records or options, cannot be task results. Copies observe the same settled outcome on every await. Observing `Panicked` leaves the failure for the owner’s join or close. Helpers, including generic callable helpers, declare `uses awaits`. Calls from a spawned task are rejected. The panic payload is opaque in source.

An immediate app admission match in the endpoint's declaring block can move a receiver or a oneshot sender into the task. For example, `match detach(app) { run_sessions(rx) } { Ok(_) => (), Err(work) => dispose(work) }` transfers `rx` at work construction. Its separate copyable sender remains available to setup and callbacks. The task must consume the captured endpoint on its normal path. Rejection, cancellation before entry and panic all release any remaining captured handles through the same work disposer. Both submission forms enforce the same restrictions through a copied AppScope. Receivers of close-only payloads, mutable places and captured TaskScope owners are rejected. Dropping an unsent oneshot sender is synchronous regardless of its payload type. Sending a resource still requires its cleanup effects. The reference interpreter has no realm host. Realm operations require a linked place. Inline event handlers are supported in callback position.

For a local `TaskScope`, `let handle = tasks.spawner()` borrows the open owner long enough to obtain a copyable handle. A helper can take or return `Spawner`, or `Spawner<reads, writes>` for a scope with that cleanup bound. The bound travels with every copy and must match the helper signature. As with owned tasks, the checker charges submitted work and its cleanup at the submission site. Both the reference interpreter and emitted Luau accept an immediate admission match using `spawn(handle) { ... }` or `detach(handle) { ... }`. The successful arm receives a completion for the work body’s result. The `Err(work)` arm must call `dispose(work)` immediately. A handle remains usable after the owner leaves its block and returns rejected work once join or close starts.

A task can capture a copied spawner for a provably distinct local scope. Immutable direct copies retain the scope identity across owner moves. For helper parameters, returned handles and handles inside aggregates, the checker conservatively rejects a capture that could refer to the submission target. The check follows imported record and enum fields. Spawner submissions support the same endpoint moves as app submissions, including a oneshot sender or a receiver with synchronously disposable payloads. Scope owners and close-only receivers cannot be captured.

The supported module locations are folder hierarchies under ReplicatedFirst, ReplicatedStorage, ServerScriptService and ServerStorage. Server source must be in one of the latter two. A server bootstrap runs in ServerScriptService. A client bootstrap may be a LocalScript in ReplicatedFirst or a supported starter container (StarterGui, StarterPack, StarterPlayerScripts, StarterCharacterScripts), or a Script with Client RunContext in ReplicatedFirst or ReplicatedStorage. Sandboxed paths, ambiguous child names and unsupported ancestry produce build errors. The `build` command writes the linked scripts into its place artifact. [Custom placement fixture](../crates/pristine/tests/fixtures/placement/custom.project.json) · [Rojo project format](https://rojo.space/docs/v7/project-format/) · [Roblox script types and locations](https://create.roblox.com/docs/scripting/locations)

### Live sync into an existing Studio place

`pristine emit-tree` writes linked Luau directly into the script files mapped by your Rojo project. Keep the project's existing service mounts, `servePlaceIds`, and `$ignoreUnknownInstances` settings for Studio-authored content. The command uses Rojo locally to validate the mounted tree. A declared remote or scene path must be present in that tree for the linker to check it. Studio-only objects outside those contracts can stay in the open place.

1. Mount one dedicated `.lua` or `.luau` file per bootstrap and package copy. Either an explicit `$path` or a directory mount works. Put only the slot comment in each new file. For a server and client built together, a server boot file contains `-- pristine:bootstrap server` and its root module contains `-- pristine:module server/PACKAGE`. Use `client` for the other realm. Give each realm its own file for shared dependencies. For a single realm use `-- pristine:bootstrap` and `-- pristine:module PACKAGE`.
2. Run the two commands below from the game repository. Substitute your server and client Pristine package directories, or omit `--client CLIENT_PROJECT` for a single realm.

   ```sh
   pristine emit-tree SERVER_PROJECT --client CLIENT_PROJECT --rojo default.project.json
   rojo serve default.project.json
   ```

3. Connect the Rojo Studio plugin to that server in the already-open place. After editing Pristine, rerun `emit-tree` while Rojo serves. It skips unchanged files and preserves their timestamps. Restart the Studio play session to exercise newly required modules or a changed bootstrap.

Edit the `.pr` inputs. Generated Luau has a slot identifier and checksum. The next emission rejects hand edits to a generated file. To regenerate it deliberately, replace its contents with its original slot comment and rerun. Each target must map to a distinct physical source file. Inline `$properties.Source` markers work for place builds. Live sync needs file-backed slots with the file controlling `Source`.

The command resolves and checks both realms before writing, then asks Rojo to read back the generated sources. Each file replacement is atomic. Rojo can observe individual updates during a multi-file rebuild. If the process is interrupted, rerun the command before playtesting. The [file-backed client layout](../crates/pristine/tests/fixtures/placement/custom.project.json) shows how to mount the scripts. The [two-realm regression](../crates/pristine/tests/emit_tree.rs) runs the steering harness from the same files that Rojo serves.


## Shared remote requests

A shared crate declares the request and its limits. A client crate imports the remote, declares the `remotes` capability in its manifest, and sends a request from a function with the `io(remotes)` effect.

In the shared schema package, declare the wire fields in order.

```pristine
remote BuyItem {
    request: { item: u32, request_id: int }
    limits: { depth: 1, elements: 2, bytes: 12, rate: 5 per 10 s }
}

```

In the client package, declare the shared package as the `schema` dependency, then import the endpoint.

```pristine
use schema::BuyItem;
pub fn buy(item: u32, id: int) uses io(remotes) {
    BuyItem.send(BuyItem.Request { item, request_id: id })
}
```

For a linked place, install a `RemoteEvent` at `ReplicatedStorage.Remotes.BuyItem` and make it available before the first send. The generated client adapter resolves it on first use. For a standalone emitted client module, the trusted host calls `api["$remotes"].BuyItem.installSender(event)` before invoking game code. The adapter also supplies `sender(event)`, which returns a typed send function.

For a server root with the `remotes` capability, `api["$remotes"].BuyItem.receiver(event, clock, accept)` returns the event connection. Supply a monotonic clock in seconds. The adapter takes the player from the engine callback and calls `accept(player.UserId, request, player)` after rate admission and full validation. The third argument is the originating engine Player instance, so a reply can remain bound to that session after a reconnect. Each connection tracks a sliding window per user ID. An in-budget buffer with malformed contents consumes one admission. Oversized buffers, non-buffers and calls with extra arguments are dropped before admission. The host owns the connection and disconnects it when finished.

All roots can call `encode(request)` and `decode(buffer)` on the generated endpoint for local computation. Both raise an error on invalid input. The reference module provides `encode_remote`, `decode_remote` and `take_remote_frames` for deterministic hosts. The request layout uses declaration order, little-endian i32/u32, binary64 for finite numbers and exact integers, one byte for a boolean, and a u32 length before each UTF-8 string or dense array. The decoder enforces numeric refinements. The root record has depth one. Every record field and array slot consumes one element, including a slot containing another aggregate. String lengths count bytes. The decoder checks the complete frame before constructing records, arrays or strings.

### Targeted messages and owned subscriptions

A server sends to the original `Player` handle with `Correction.sendTo(player, request)`. `Trail.onServer(handle)` invokes a named `fn handle(player: Player, request: Trail.Request)` after validating the frame and admitting its sender. A client subscribes with `Correction.onClient(handle)` or a capturing `|request| { ... }`. Both return an affine `Connection` that can be explicitly disposed or transferred to a scope.

```pristine
// Client startup can retain the subscription on its app scope.
fn track(app: AppScope, latest: atom<Option<Correction.Request>>) uses writes, io(remotes) {
    let c = Correction.onClient(|r| { latest.set(Some(r)) })
    app.own(c)
}
```

Sending requires `io(remotes)`. Registering also requires `writes` and the handler's latent authority. The callback must be nonyielding. The receiving server can address two successive sessions of the same UserId independently. For standalone hosts, `api["$remotes"].Correction.installEvent(event)` supplies the simulated event. On the reference host, `deliver_remote` admits and dispatches a frame and `take_targeted_remote_frames` returns the endpoint, exact recipient instance, and frame.

Wire schemas also support `Option<T>`, `Result<T,E>`, declared enums, and maps keyed by `bool`, `string`, `int`, `i32` or `u32`. Options and results use a one-byte discriminant. Enums use a little-endian u32 variant index followed by the declared payload fields. Unit is a zero byte. Every selected payload field consumes one element. Maps carry a u32 count and charge two elements per entry. Keys must be in strictly ascending order (false before true, numeric order, or UTF-8 byte order). Both decoders reject unknown tags, duplicate or out-of-order keys, truncation, and exceeded budgets during preflight. Reordering an enum's variants changes its wire format.

The shared replication library tracks a generation and revision per owner stream. Register the client listener, start a generation with `restart(inout cursor)`, and send that generation in the refresh request. Inspect cursor state with `generation`, `revision`, and `is_waiting`, or request a same-generation refresh with `mark_stale(inout cursor)`. The server echoes the generation in the snapshot and every patch targeted to that requester. `snapshot` and `patch` return a decision. Apply data only when `should_apply` holds, request another snapshot when `needs_snapshot` holds, and ignore stale or duplicate packets when `is_ignored` holds. A packet from an earlier generation or a duplicate patch leaves the current state intact. The linked steering example uses the transport directly. [Cursor package](../std/replication/src/lib.pr) · [Client and restart schedule](../crates/pristine/tests/fixtures/remotes/replication-client.pr) · [Two-realm example](../examples/dive-steering)

### Serving a remote in a checked place

Import the shared endpoint before declaring its binding in the server root. For an atom, declare the `remotes` and `writes` capabilities.

```pristine
use schema::BuyItem;
serve BuyItem { state: open_shop, authorize: authorize, commit: commit }
```

The root calls `open_shop() -> atom<Shop>` once per state initializer and shares that atom across bindings naming it. The receiver calls `authorize(sender: int, req: BuyItem.Request, shop: Shop) -> Result<Purchase,Deny>` inside the transaction. An `Ok` passes its server-local nominal grant directly to `commit(p: Purchase, shop: inout Shop)`. Both callbacks must be private, pure, nonyielding source functions. Only the binding may invoke them. Source code may use the grant type within these two functions. Other signatures and expressions reject it, including through records, containers and function values. For example, a helper can compute affordability from a balance or calculate a price from the item. A helper taking the grant itself is rejected. The checker also recursively excludes the grant from the published state and denial. A successful commit publishes once and replies on the same event with `("Ok", true)`. Denial replies with `("Err", denial)`. A panic discards the draft. [Atom source fixture](../crates/pristine/tests/fixtures/serve/atom.pr)

An atom binding can carry `requires` and `ensures` clauses immediately after its closing brace. Clauses refer to `state` (the transaction draft), `sender` (the authenticated user ID), `req`, and, in postconditions, `result` and `old(state.field)`. The compiler builds a private transition from the bound callbacks and passes that function to the atom runtime. Preconditions describe the inputs covered by the proof. Other requests still reach the authorizer.

Run `pristine verify PROJECT` to prove the declared clauses. The purchase fixture covers success, the exact debit and inventory map updates, and insertion of the sender-scoped receipt. `pristine guarantees PROJECT` identifies the linked schema, callbacks, clause helpers and evidence. `guarantee-diff` compares that evidence across versions. A plain binding reports its transition as unestablished. Sender identity and the atom runtime’s rollback and publication behavior are trusted runtime guarantees.

For durable storage, declare `remotes`, `datastore`, and `yields`, configure the project’s `[store]` schema, and name its pure transition in the binding.

```pristine
use schema::BuyItem;
serve BuyItem { store: accounts, key: sender.user_id, transition: purchase }
```

Here `accounts` names the Roblox DataStore. The adapter formats the authenticated user ID as a decimal key and submits the update to the server app scope. The compiler checks that the schema selects `purchase` and that its second argument is the imported request type. Each store attempt runs the transition against that attempt’s decoded account. The transition implements receipt lookup, payload conflict detection, authorization and commit. The example records the outcome with the debit and inventory change. Only `Confirmed` sends `("Confirmed", outcome)` to the originating player session. A client can retry an ambiguous update with the same request ID. [Durable source fixture](../crates/pristine/tests/fixtures/serve/durable.pr)

Both `check PROJECT --rojo FILE` and `build PROJECT --rojo FILE -o PLACE.rbxlx` require one `RemoteEvent` named for each endpoint used by a serve binding or a source transport operation in the `ReplicatedStorage.Remotes` folder. The generated bootstrap owns and disconnects each listener. The client calls `BuyItem.send(request)`. Only the pinned server adapter receives the engine player and accesses the Store handle.


## Marketplace receipts and multi-key promos

A server store project can add `"marketplace_receipts": {"datastore":"wallets","request":"receipt"}` to its schema descriptor. The linked place installs the engine callback and returns a marketplace grant decision after confirming the product and purchase ID in the same update as the wallet. The project requires the `marketplace`, `datastore` and `yields` capabilities. [Checked receipt example](../examples/marketplace-receipts/README.md)

The promo example coordinates a limited-stock campaign key with a player key. A persisted reservation list lets a fresh server find incomplete grants and resume idempotently after an uncertain commit or a lost compensation reply. [Recovery protocol and schedules](../examples/promo-redemption/README.md)

## Client camera overrides

`Engine.cameraOverride(scope, priority, |dt| pose)` registers a render callback that returns a checked `CFrame`. The client function needs `reads` and `writes`. Its callback runs in the frame context and can read a published atom snapshot with `.get()`. The scope may be an ordinary `Scope` or the realm's `AppScope`.

The newest live override controls the camera. On each render, the adapter samples `Workspace.CurrentCamera`, saves that instance's original `CameraType` and `CFrame`, sets the mode to `Scriptable`, and applies the supplied pose. It restores a displaced camera and waits through frames where the current camera is absent. Disposal unbinds that session. Removing the active override resumes the preceding live pose or restores the saved camera state. Camera subject, zoom, avatar and input policy stay under game control. [Executable provider](../crates/pristine/tests/fixtures/spatial/camera.pr)

## Native camera subjects and authored client objects

A client package can import typed handles and operations from `std/client`. Add `client = { path = "../../std/client" }` under `[dependencies]`, adjust the path to your checkout, and declare the `reads` and `writes` capabilities.

```pristine
use client::BasePart;
use client::partSubject;
use client::followCameraSubject;

pub fn follow(hull: BasePart) -> Connection uses reads,writes {
    followCameraSubject(partSubject(hull))
}
pub fn stop(following: Connection) uses writes { dispose(following) }
```

The connection switches the current camera to Roblox's native `Custom` behavior and follows the hull. A camera replacement restores the displaced camera's saved subject and type, then captures the replacement's baseline. Disposing the last follow restores that baseline. A saved subject that has left the tree falls back to the local character's current Humanoid when available. Lexical scopes and the client app can own the connection.

In an existing LocalScript, pass a checked engine handle to the generated module. `pristine emit CLIENT_PROJECT -o Dive.luau` produces a standalone ModuleScript. A linked Rojo client uses the same source API.

```luau
local dive = require(script.Parent.Dive)
local hull = assert(dive["$clientHandle"]("BasePart", hullInstance))
local following = dive.follow(hull)
-- On exit:
dive.stop(following)
```

Each standalone module owns its handle registry. Import the raw instance through the module receiving it. In a linked client realm, packages share the registry. `child(node,name)` returns an optional unique, reviewed child, and `childPath`, `findGui`, `findButton`, `findTextLabel`, `findTextButton`, and `findPart` traverse multi-segment paths. Use `asPart`, `asHumanoid`, `asGui`, `asButton`, `asTextLabel`, or `asTextButton` for class checks.

Safe public Roblox properties on both sealed client handles (`ClientNode`, `BasePart`, `Humanoid`, `Camera`, `GuiObject`, `GuiButton`, `TextLabel`, `TextButton`) and engine handles (`Instance`, `Folder`, `AudioPlayer`, `Model`, including `Engine.isAudioPlayer` narrowing) are driven directly from the official Studio API dump catalog ([properties.txt](../crates/pristine/bindings/properties.txt)): read with `h.<Prop>` (`uses reads in no_yield`, e.g., `h.Health`, `h.MaxHealth`, `cam.FieldOfView`, `part.Material`, `label.Text`) and write writable properties with `h.set<Prop>(value)` (`uses writes in no_yield`, e.g., `h.setWalkSpeed(24.0)`, `cam.setFieldOfView(90.0)`, `part.setAnchored(true)`, `label.setText("Ready")`). The compiler rejects read-only, deprecated, hidden, and capability-restricted properties at compile time, and the runtime verifies handle brand, `Workspace` / local `PlayerGui` ancestry, finite numbers, valid UTF-8, and datatype/enum conversions. Authored GUI operations check that the target still belongs to the local PlayerGui. `onChildrenChanged`, `onCameraChanged`, `onActivated`, `onMouseEnter`, `onMouseLeave`, `onMouseButton1Down`, `onMouseButton1Up`, `onInputBegan`, and `onInputEnded` return disposable connections. Input callbacks receive the input type name, key code name and processed flag.

The compiler checks every `native client fn` against its built-in catalog and executes the embedded implementation in Roblox client Luau. Project authors can add ordinary Pristine wrappers. Extending the set of native events or lifecycle functions requires a compiler change, while online compiler builds automatically refresh the enum and property catalogs from the newest official Studio API dump ([build.rs](../crates/pristine/build.rs)). [Client catalog](../std/client/src/lib.pr) · [Cross-package example](../crates/pristine/tests/fixtures/client_adapter/consumer.pr) · [Roblox camera reference](https://create.roblox.com/docs/reference/engine/classes/Camera#CameraSubject)

## Native client UI

Client packages can build styled, reactive Roblox interfaces directly with `std/ui`, without a third-party UI framework or raw `Instance` access. `std/ui` is pure (`capabilities = []`) and provides widget constructors (`box`, `row`, `column`, `scroll`, `text`, `button`, `spacer`), pure layout/color/font helpers (`rgb`, `udim`, `udim2`, `px`, `fill`, `radius`, `anchor`, `center`, `font`), and `rim` for named inner `UIStroke` borders.

```pristine
use ui::builder;
use ui::button;
use ui::px;
use ui::radius;
use ui::rgb;
use ui::rim;

record BtnState { hovered: bool, pressed: bool, clicks: int }

fn render(state: atom<BtnState>, s: BtnState) -> UiView in no_yield authority(reads, writes) {
    let transparency = if s.pressed { 0.52 } else if s.hovered { 0.0 } else { 0.35 }
    rim(
        button("Tap")
            .name("ActionButton")
            .size(px(120, 36))
            .background(rgb(52, 92, 180), 0.1)
            .corner(radius(8))
            .text_color(rgb(255, 255, 255))
            .on_hover(|over| { state.update(|c| BtnState { ..c, hovered: over }) })
            .on_press(|down| { state.update(|c| BtnState { ..c, pressed: down }) })
            .on_click(|| { state.update(|c| BtnState { ..c, clicks: c.clicks + 1 }) }),
        "RimStroke",
        rgb(255, 255, 255),
        if s.pressed { 1.5 } else { 2.0 },
        transparency
    )
}

pub fn mount_button(state: atom<BtnState>) -> Connection uses reads, writes {
    let surface = builder().surface_named("Controls").display_order(10).reset_on_spawn(false)
    surface.mount_state(state, |s| render(state, s))
}
```

Views support layout and appearance chaining (`name`, `child`, `keyed_rows`, `padding`, `padding_xy`, `padding_edges`, `gap`, `size`, `position`, `anchor`, `visible`, `z_index`, `clips`, `background`, `corner`, `stroke`, `stroke_name`, `text_color`, `text_size`, `font`, `text_align`, `text_wrapped`, `text_transparency`) and non-yielding event handlers (`on_input`, `on_click`, `on_hover`, `on_press`) using either named functions or inline closures (`|| { ... }` and `|flag| { ... }`) that capture immutable bindings such as `atom<T>` handles.

A `UiSurface` owns the live `ScreenGui` mount and supports manual updates (`surface.mount()` + `surface.update(view)`) or synchronous atom-driven reconciliation (`surface.mount_state(atom, |snapshot| view)`), plus `display_order`, `reset_on_spawn`, and `is_mounted`. Reconciliation preserves node identity across updates, updates `UIStroke` properties in place without recreating instances, disconnects removed handlers automatically, and releases every instance, signal connection, and atom watcher when the returned affine `Connection` is disposed. [Standard UI library](../std/ui/src/lib.pr) · [Interactive native HUD example](../examples/native-ui/README.md) · [Keyed scoreboard example](../examples/keyed-ui/README.md) · [UI integration tests](../crates/pristine/tests/ui.rs)

