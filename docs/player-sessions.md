# Player sessions

The runnable Pristine server project loads, publishes and saves player profiles against a reviewed offline lease adapter. A coordinator deduplicates player identity and gives each departing or remaining session its own saver scope. A failed saver retains its original panic while other players can still leave and save. Shutdown waits for outstanding save attempts and lease cleanup before the handler observes the coordinator's outcome. [Runnable example](../examples/player-sessions/README.md)

The binding fixture exercises roster enumeration, removal before and after unparenting, ancestry changes across suspended calls and cleanup of scoped player connections. [Executable binding fixture](../crates/pristine/tests/fixtures/bindings/players.pr) and [supported operations and limits](../crates/pristine/bindings/README.md#server-players-adapter)

The [owned-session fixture](../crates/pristine/tests/fixtures/records/sessions.pr) constructs a session from a user ID, a TaskScope and a oneshot lease receiver. Passing a session to a consuming helper or returning it transfers ownership. Within a block, `let next = move session` transfers it to another binding. A helper can unpack every field with `let Session { user, tasks, lease } = session` or release the whole session with `close(session)`.

For a local `Map<Player, Session>`, `contains(player)` tests instance identity. `insert(player, session)` returns the displaced session as an Option and `take(player)` returns the removed session as an Option. `try_insert(player, session, limit)` returns `Ok(())` on insertion and `Err(session)` when the key already exists or the current entry count meets the supplied limit. `for (player, session) in sessions.drain()` consumes the map in insertion order. Each returned owner must be handled. Panic cleanup releases the remaining entries in reverse insertion order.

This example uses the [ownership and cleanup rules](language-design.md#resources-and-cleanup). The [concurrency rules](language-design.md#concurrency-and-failure) define cancellation during a join. Stage 2 of the [acceptance tests](acceptance-tests.md) exercises the lease schedules.

The following sketch shows the ownership transfers for a load, a departure and a reconnect during saving. It abbreviates saver supervision. The executable project isolates each saver and reaps completed saves through the event queue.

```rust
enum SessionEvent { Joined(Player), Left(Player), Shutdown }

// Close-only: it holds a TaskScope and the receiving end of a oneshot carrying a close-only Lease.
resource record Session { user: UserId, tasks: TaskScope, profile: atom<Option<Profile>>, lease: OneshotReceiver<Lease> }

fn run_sessions(events: Receiver<SessionEvent>, departing: atom<Set<Player>>)
    uses reads, writes, yields, io(datastore)
{
    var savers = TaskScope.new()
    var sessions: Map<Player, Session> = Map.new()
    for event in events {                        // consumes the receiver
        match event {
            SessionEvent.Joined(p) => {
                // Ignore a second join for the same player, or one for a player already marked as leaving.
                if sessions.contains(p) || departing.get().contains(p) { continue }
                if let _ = under[p, Players] {} else { continue }
                let user = p.user_id
                let profile: atom<Option<Profile>> = atom(None)
                let (lease_tx, lease_rx) = oneshot<Lease>()
                var tasks = TaskScope.new()
                spawn(tasks) { load_profile(p, departing, profile, lease_tx) }   // moves the oneshot sender
                match sessions.insert(p, Session { user, tasks, profile, lease: lease_rx }) {
                    Some(old) => detach(savers) { end_session(old) },   // unreachable after the check; handled anyway
                    None => {},
                }
            }
            SessionEvent.Left(p) => {
                // The removal callback marked p before sending Left. Drop marks for players already unparented.
                let gone = departing.get().filter(|q| if let _ = under[q, Players] { false } else { true })
                departing.update(|s| s.remove_all(gone))
                match sessions.take(p) {
                    Some(s) => detach(savers) { end_session(s) },
                    None => {},
                }
            }
            SessionEvent.Shutdown => break,
        }
    }
    for (_, s) in sessions.drain() { detach(savers) { end_session(s) } }
    join(savers)                                 // waits for every save, cancels none
}

fn load_profile(p: Player, departing: atom<Set<Player>>, profile: atom<Option<Profile>>,
                out: OneshotSender<Lease>)
    uses reads, writes, yields, io(datastore)
{
    let user = p.user_id
    // Lease is close-only: its async close releases the account's session lock.
    // Acquiring waits for an earlier session's release, or takes over an expired lock.
    let lease = match acquire_lease(user) {
        Ok(l) => l,
        Err(e) => { dispose(out); fail_load(p, e); return },   // nothing held, nothing published
    }
    let data = match read_profile(user) {        // cancelled here: unwinding closes the lease
        Ok(d) => d,
        Err(e) => { close(lease); dispose(out); fail_load(p, e); return },
    }
    if !lease.is_active() {                      // synchronous; if active, nothing suspends until send
        close(lease); dispose(out); fail_load(p, StoreError.LeaseLost); return
    }
    if departing.get().contains(p) {             // the removal callback ran: publish nothing
        close(lease); dispose(out); return
    }
    if let _ = under[p, Players] {} else {       // unparented, so its mark may already be pruned
        close(lease); dispose(out); return
    }
    let ownership = lease.ownership()            // copyable; a loss is sticky, so a later await still sees it
    profile.set(Some(data))
    match out.send(lease) {
        Ok(()) => {},
        Err(lease) => { close(lease); return },
    }
    match ownership.await() {                    // lasts until the lease is lost or closed
        LeaseEnd.Lost => {
            profile.set(None)                    // game code sees no profile from here on
            p.kick("Your data session ended. Please rejoin.")
        },
        LeaseEnd.Released => {},
    }
}

fn end_session(s: Session) uses reads, writes, yields, io(datastore) {
    let Session { user, tasks, profile, lease } = s
    close(tasks)                                 // the loader has returned, or unwound and closed its lease
    match lease.finish() {                       // seals the oneshot and returns its lease, if one was sent
        Some(l) => match profile.get() {
            Some(data) => match save_and_release(user, data, l) {   // closes the lease either way
                Ok(()) => {},
                Err(e) => report_save_failure(user, e),   // retries ran out, or the token check failed
            },
            None => close(l),                    // ownership was lost: nothing to save, release is fenced
        },
        None => {},                              // never loaded: nothing to save, nothing held
    }
}
```

Setup creates the event channel and a shared `departing` atom. The session task owns the receiver. The `PlayerAdded` and `PlayerRemoving` callbacks share the copyable sender. The removal callback marks the player in `departing` synchronously, before it sends `Left`. With immediate signals that is also before the engine unparents the player; with deferred delivery the callback can run after unparenting, and the loader's ancestry check covers that gap. After the session task is admitted, setup connects the callbacks and sends `Joined` for players already in the server, as the reference service does. The session loop ignores a second `Joined` for a player who already has a session or is already marked as leaving, and each `Left` drops marks for players already unparented, so the set stays small without an event of its own. Setup runs in the crate's `init`, so the root scope behind `app` owns the connections and the session task, and the bootstrap closes it only after this handler settles (see Entry points). `BindToClose` is one of the few callbacks allowed to yield, and its handler decides what each outcome of that task means:

```rust
let (tx, rx) = channel<SessionEvent>()
let departing: atom<Set<Player>> = atom(Set.new())
let finished = match detach(app) { run_sessions(rx, departing) } {
    Ok(completion) => completion,
    Err(work) => { dispose(work); return },      // releases the captured receiver before init exits
}
app.own(Players.player_removing.connect(|p| {
    departing.update(|s| s.insert(p))            // synchronous, before Left is queued; ancestry covers deferred delivery
    match tx.send(SessionEvent.Left(p)) { Ok(()) => {}, Err(_) => {} }
}))
app.own(Players.player_added.connect(|p| {
    match tx.send(SessionEvent.Joined(p)) { Ok(()) => {}, Err(_) => {} }
}))
for p in Players.get_players() {
    match tx.send(SessionEvent.Joined(p)) { Ok(()) => {}, Err(_) => {} }
}
let registered = game.bind_to_close(|| {
    match tx.send(SessionEvent.Shutdown) {
        Ok(()) => {},
        Err(_) => {},                            // the session task already ended; `finished` says how
    }
    match finished.await() {                     // settled however run_sessions ended
        TaskOutcome.Done(()) => {},
        TaskOutcome.Cancelled => warn("player sessions were cancelled before shutdown"),
        TaskOutcome.Panicked(panic) => report_panic("player sessions", panic),   // keeps the original panic
    }
})
if let Err(_) = registered {                      // registry already sealed
    match tx.send(SessionEvent.Shutdown) { Ok(()) => {}, Err(_) => {} }
}
```

The handler chooses how to respond to the observed panic. Even if it logs and returns normally, root close still raises the task's original panic after cleanup.

The lease has an owner from acquisition on: the loader, then the session's oneshot receiver, then the saver, which saves with a bounded number of retries and then closes it. A loader cancelled after acquiring the lease releases it as it unwinds. The adapter's calls each retry a bounded number of times and then return `Err`: `acquire_lease(user) -> Result<Lease, StoreError>`, `read_profile(user) -> Result<Profile, StoreError>`, and `save_and_release(user, data, lease) -> Result<(), StoreError>`, which closes the lease either way. A failed acquire publishes nothing, and a failed read closes the lease first; both then kick the player through `fail_load`, as the reference service does.

The example uses an optional session library above the pinned store adapter. Its ProfileStore-style lease policy needs fresh inputs on every engine retry. The adapter samples the clock and the current lease guard for that attempt and supplies them as immutable inputs to the pure transformation. The session library never receives a DataStore handle. The adapter's own test suite checks the contract, and stage 2 runs the example against a mock that implements it.

1. **Acquisition:** `acquire_lease` installs a fresh owner token with an expiry. Each invocation of the store adapter's `UpdateAsync` callback, including the engine's retries, succeeds only if the record is unlocked or its stored expiry plus a takeover margin has passed. Otherwise it waits and tries again within its retry budget. The acquisition transaction also reads the profile, and `read_profile(user)` returns that snapshot, so it includes every commit made before the acquisition and never an older cached value.
2. **Holder writes:** the holder's deadline `D` is the last acknowledged expiry minus the same margin. Each invocation of a save, renewal or release callback authorizes only if the acquisition isn't latched lost, the holder's clock is before `D`, the stored token is its own and the stored expiry hasn't passed. A write authorized before `D` may commit later; if a successor committed first, `UpdateAsync` runs the callback again, and it refuses.
3. **Renewal:** while the lease is open, the adapter renews it before each deadline, whichever task holds it and including during a final save. When a renewal's acknowledgement arrives, the adapter checks the previous deadline and the loss latch before advancing either. At `now >= D`, it latches loss and notifies watchers even though the renewal committed remotely; such a renewal can only delay a successor.
4. **Terminal loss:** once the clock reaches `D` without an acknowledged renewal, or a check finds another token, the acquisition is latched lost, and every later save, renewal and release for it is refused locally, even with no successor. `lease.is_active()` makes the same strict comparison synchronously and latches loss before returning. `lease.ownership()` returns a copyable watch; awaiting it returns `LeaseEnd.Lost`, at once if the loss already happened, or `LeaseEnd.Released` once the lease is closed.
5. **Release and clock skew:** closing the lease stops renewals and releases the lock under the holder rule. A failed release delays the next session until the expiry plus the margin. A holder stops at the expiry minus the margin and a successor starts at the expiry plus it, so clock skew smaller than the margin can't give two owners write access.

The loader checks `is_active()` after the read. If the lease was lost meanwhile, it publishes nothing, closes the lease and kicks. It then checks the player's `departing` mark, which the removal callback sets before it queues `Left`. If the mark is set, it publishes nothing and closes the lease, and the `Left` ends the session with nothing to save. Pruning drops a mark only once the player is unparented, so the loader also checks ancestry; that check covers deferred signal delivery too, where the removal callback can run after unparenting. The synchronous lease check is the authorization instant for publishing the profile. No scheduler handoff occurs before publication and send, but the clock can reach `D` in that interval. A check before `D` permits a transient `Some(data)`. Sticky loss then wakes the loader to clear the profile and kick. Every subsequent save, renewal and release attempt, including callback retries, still checks the holder rule. The reference service checks `IsActive()` and that its load is still current before publishing in the same way.

After publication, a loss makes the loader clear the profile so game code stops using it, then kick the player, as the reference service's `OnSessionEnd` handler does. If the loss surfaces only during the final save, that save fails its check and is reported instead of overwriting newer data.

Cancelling `run_sessions` before `join(savers)` starts closes everything it holds and cancels pending saves without leaking; once the join has started, cancellation waits for it (rule 9). Roblox gives `BindToClose` handlers 30 seconds in total and can shut the server down before a join completes, which is why retries are bounded.
