# Use an existing ProfileStore session from Pristine

The server that owns the existing ProfileStore instance binds it once during startup. Pass the same profile key the game already uses. For example, an account with user ID 42 in daily rewards uses `Player_42`.

```luau
local root = game:GetService("ServerStorage"):WaitForChild("Profiles")
local profiles = require(root)["$bindHost"]({ProfileStore = initializedStore})

local session = profiles.open_profile("Player_42")
local updated = profiles.mark_tutorial_complete(session)
```

`mark_tutorial_complete` consumes the session. It sets an existing boolean `profile.Data.tutorialCompleted` to true and returns true. A failed load, session loss, or missing or incompatible field returns false. Call `profiles.close_profile(session)` to release a session without changing it. Keep one owner per loaded key. When porting an existing loader, give it this acquisition path so two loaders never compete for the same key.

The adapter passes the key directly to `store:StartSessionAsync(key, {Cancel = ...})`. It keeps the profile and its existing `Data` table by identity. ProfileStore owns persistence, including serialization, metadata, session locks and the final save. A successful update means the in-memory field was set and the adapter requested release. ProfileStore's `EndSession()` schedules its final save asynchronously.

Pristine callers can use `open_guarded(key, predicate)` to combine their own nonyielding cancellation condition with task cancellation. A failing predicate cancels the load and lets ProfileStore run its normal bookkeeping. Game code can keep departure, shutdown and timeout decisions in its existing loader while migrating its consumers.

The source also provides `profiles.monitor(key)` to hold a session while waiting for external loss. Consume the returned monitor with `profiles.join_monitor(m)` to wait for session end, or `profiles.stop_monitor(m)` to cancel. A blocked acquisition receives task cancellation through the ProfileStore callback. A late successful acquisition gets released before the task finishes. The adapter checks `IsActive()` before each data access and disconnects its `OnSessionEnd` handler on all terminal paths.

## Run the offline example

From the repository root, install Rojo on PATH and the pinned analyzer and Lune with the setup scripts under `tools/`, then run

```sh
cargo test --locked --offline --test profile_store_interop
```

The test checks the example's pinned source and adapter, adds test-only callers to a temporary copy, then builds a Rojo place, analyzes its linked Luau, and runs its bootstrap under Lune. A deterministic store double drives blocked calls, late returns, local and external release, an already-closed receiver, nil and throwing loads, and setup errors. The test checks the original key, method receiver identity, access after loss, preservation of legacy data and the exact disconnect and release counts.

To repeat the test with your installed library, set `PRISTINE_PROFILE_STORE_DIR` to its package directory, such as `$PWD/node_modules/@rbxts/profile-store` in the game checkout. The extra Lune run exercises version 1.0.3's real profile objects, signals and final-save code using its in-memory stores. It reopens the same key and checks the tutorial flag, legacy inventory and user IDs. That version's `.Mock:StartSessionAsync(key)` forwards only the key. The cancellation check therefore uses the ordinary store method with simulated Studio API access disabled.
