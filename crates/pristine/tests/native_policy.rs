mod support;

use pristine::bindings::api::{embedded, Access};
use pristine::project::{compile_input, InputError};
use pristine::Module;

fn checked(realm: &str, source: &str, extras: &[&str]) -> Result<Module, String> {
    let mut caps = vec!["reads", "writes", "yields", "roblox"];
    caps.extend_from_slice(extras);
    let manifest =
        format!("[crate]\nname='app'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities={caps:?}\n");
    let project = support::temp_project(&manifest, source);
    compile_input(project.path()).map_err(|error| match error {
        InputError::Source(d) => format!("{}: {}", d.code, d.message),
        InputError::Load(e) => panic!("test setup: {e}"),
        InputError::Verification(_) => panic!("unexpected verification"),
    })
}

fn reject(realm: &str, source: &str, reason: &str) {
    let actual = checked(
        realm,
        source,
        &[
            "http",
            "datastore",
            "marketplace",
            "moderation",
            "capability_control",
        ],
    )
    .err()
    .unwrap_or_else(|| panic!("accepted {source} in {realm}"));
    assert!(
        actual.contains(reason),
        "{source}: expected {reason}, got {actual}"
    );
}

#[test]
fn service_acquisition_and_inherited_access_respect_realms() {
    for (realm, class) in [
        ("server", "ServerStorage"),
        ("server", "ServerScriptService"),
        ("server", "AnalyticsService"),
        ("server", "IntegrityService"),
        ("client", "UserInputService"),
    ] {
        let other = if realm == "client" {
            "server"
        } else {
            "client"
        };
        for body in [
            format!("Roblox.getService(\"{class}\")"),
            format!("Roblox.game().GetService(\"{class}\")"),
            format!("Roblox.call(Roblox.game(), \"FindService\", \"{class}\")"),
        ] {
            let source = format!("fn f() uses reads, writes, io(roblox) {{ let _ = {body} }}");
            checked(realm, &source, &[]).unwrap();
            reject(other, &source, &format!("{realm} crate"));
            reject("shared", &source, &format!("{realm} crate"));
        }
        let inherited =
            format!("fn f(s: Roblox.{class}) -> string uses reads, io(roblox) {{ s.Name }}");
        reject(other, &inherited, &format!("{realm} crate"));
        for use_site in [
            "let _ = Roblox.cast(s, \"Instance\")",
            "let _ = Roblox.value(s)",
            "p.setParent(s)",
            "p.setParent(Some(s))",
            "let owner = Scope.new() let _ = Roblox.cloneIn(owner, s) dispose(owner)",
        ] {
            let source = format!("fn f(p: Roblox.Part, s: Roblox.{class}) uses reads, writes, io(roblox) {{ {use_site} }}");
            reject(other, &source, &format!("{realm} crate"));
        }
    }
    reject(
        "server",
        "fn f(s:string) uses reads, writes, io(roblox) { let _ = Roblox.game().GetService(s) }",
        "literal",
    );
    reject(
        "client",
        "fn f(p:Roblox.Instance) uses io(roblox) { let _ = Roblox.cast(p, \"ServerStorage\") }",
        "server crate",
    );
}

#[test]
fn restrictions_are_per_operation_and_visible_in_inspection() {
    for name in ["LocalPlayer", "localPlayer"] {
        let player =
            format!("fn f(p:Roblox.Players) uses reads, io(roblox) {{ let _ = p.{name} }}");
        checked("client", &player, &[]).unwrap();
        reject("server", &player, "client crate");
        let (_, m) = embedded().lookup("Players", name).unwrap();
        assert_eq!(
            m.signature("Players", "Players", Access::Read).realm,
            "client"
        );
    }
    let http = "fn f(p:Roblox.HttpService) uses reads, writes, yields, io(roblox), io(http) { let _ = p.GetAsync(\"https://example.com\", false, None) }";
    checked("server", http, &["http"]).unwrap();
    checked("plugin", http, &["http"]).unwrap();
    reject("client", http, "server crate");
    reject("server", &http.replace(", io(http)", ""), "io(http)");
    checked("client", "fn f(p:Roblox.HttpService) uses reads, writes, io(roblox), io(http) { let _ = p.UrlEncode(\"round 1\") }", &["http"]).unwrap();
    for (cls, method, mode, realm) in [
        ("HttpService", "RequestAsync", Access::Call, "server"),
        (
            "HttpService",
            "CreateWebStreamClient",
            Access::Call,
            "plugin",
        ),
        ("RunService", "PreRender", Access::Connect, "client"),
        ("RunService", "Heartbeat", Access::Connect, "any"),
        ("BadgeService", "AwardBadgeAsync", Access::Call, "server"),
        ("BadgeService", "GetBadgeInfoAsync", Access::Call, "any"),
        ("TeleportService", "TeleportAsync", Access::Call, "server"),
        (
            "TeleportService",
            "GetLocalPlayerTeleportData",
            Access::Call,
            "client",
        ),
    ] {
        let (owner, member) = embedded().lookup(cls, method).unwrap();
        assert_eq!(
            member.signature(cls, &owner.name, mode).realm,
            realm,
            "{cls}.{method}"
        );
    }
}

#[test]
fn privileged_operations_need_explicit_authority() {
    for (class, member, cap) in [
        (
            "RemoteCommandService",
            "GetExecutingPlayer",
            "RemoteCommand",
        ),
        ("BranchService", "CancelMerge", "Assistant"),
    ] {
        let m = embedded().lookup(class, member).unwrap().1;
        assert_eq!(m.restriction(Access::Call), Some(cap));
        assert_eq!(m.plugin_restriction(Access::Call), Some(cap));
    }
    for (cap, declaration) in [
        (
            "moderation",
            "fn f(p:Roblox.Player) uses reads, writes, io(roblox) { p.Kick(\"round ended\") }",
        ),
        (
            "capability_control",
            "fn f(p:Roblox.Part) uses reads, writes, io(roblox) { let _ = p.Sandboxed }",
        ),
    ] {
        reject("server", declaration, &format!("io({cap})"));
        let source = declaration.replace("io(roblox)", &format!("io(roblox), io({cap})"));
        let error = checked("server", &source, &[]).err().unwrap();
        assert!(
            error.contains("lacks capability") && error.contains(cap),
            "{error}"
        );
        checked("server", &source, &[cap]).unwrap();
    }
}

#[test]
fn parallel_callbacks_and_shutdown_use_pristine_adapters() {
    let (owner, name) = embedded().lookup("SharedTableRegistry", "Name").unwrap();
    assert!(name
        .signature("SharedTableRegistry", &owner.name, Access::Read)
        .restriction
        .unwrap()
        .contains("Parallel"));
    reject(
        "server",
        "fn f(s: Roblox.SharedTableRegistry) -> string uses reads, io(roblox) { s.Name }",
        "Parallel",
    );
    for body in [
        "p.BindToMessageParallel(\"topic\", f)",
        "Roblox.call(p, \"BindToMessageParallel\", \"topic\", f)",
        "Roblox.getService(\"SharedTableRegistry\")",
    ] {
        reject("server", &format!("fn f1(p: Roblox.Actor, f: Roblox.Function) uses reads, writes, io(roblox) {{ let _ = {body} }}"), "Parallel");
    }
    for (cls, name) in [
        ("Actor", "BindToMessageParallel"),
        ("RunService", "BindToSimulationParallel"),
        ("RunService", "BindToAnimationParallel"),
        ("Animator", "RegisterEvaluationParallelCallback"),
        ("SharedTableRegistry", "GetSharedTable"),
    ] {
        let (_, m) = embedded().lookup(cls, name).unwrap();
        assert!(m
            .signature(cls, cls, Access::Call)
            .restriction
            .unwrap()
            .contains("Parallel"));
    }
    let shutdown =
        "fn f(cb:Roblox.Function) uses reads, writes, io(roblox) { Roblox.game().BindToClose(cb) }";
    reject("client", shutdown, "server crate");
    reject("server", shutdown, "game.bind_to_close");
}

#[test]
fn retryable_transforms_are_pure_known_and_non_acquiring() {
    for (class, tail) in [
        ("DataStore", ""),
        ("MemoryStoreHashMap", ", 60"),
        ("MemoryStoreSortedMap", ", 60"),
    ] {
        let source = |transform: &str| {
            format!(
                r#"
            resource Token {{ deinit {{}} }}
            fn identity(args: Roblox.Tuple) -> Roblox.Tuple in no_yield {{ args }}
            fn acquire(args: Roblox.Tuple) -> Roblox.Tuple in no_yield {{
                let t = Token.new() dispose(t) args
            }}
            fn f(store: Roblox.{class}, erased: Roblox.Function, unknown: fn(Roblox.Tuple) -> Roblox.Tuple in no_yield)
                uses reads, writes, io(roblox), io(datastore), yields {{
                let _ = store.UpdateAsync("balance", {transform}{tail})
            }}
        "#
            )
        };
        for body in [
            "identity",
            "|args| { args }",
            "Roblox.callback(|args| { args })",
            r#"|args| {
                let prev = match Roblox.asDictionary(args.get(0)) {
                    Some(d) => d, None => Roblox.dictionary()
                }
                let items = match Roblox.asArray(prev.get("items")) {
                    Some(xs) => xs, None => Roblox.array()
                }
                Roblox.tuple(Roblox.dictionary("count", items.len(), "first", items.get(0)))
            }"#,
        ] {
            checked("server", &source(body), &["datastore"]).unwrap();
        }
        for (transform, reason) in [
            ("erased", "pure fn(Roblox.Tuple)"),
            ("unknown", "non-acquiring"),
            ("acquire", "non-acquiring"),
            (
                "|args| { let t = Token.new() dispose(t) args }",
                "acquire resources",
            ),
            ("|args| { sleep(1) args }", "yield"),
            (
                r#"|args| { Roblox.tuple(Roblox.dictionary("live", Roblox.game().Name)) }"#,
                "undeclared effect",
            ),
            (
                "Roblox.callback(|args| { let _ = Roblox.getService(\"Lighting\") args })",
                "undeclared effect",
            ),
        ] {
            reject("server", &source(transform), reason);
        }
        reject(
            "server",
            &source("|args| { acquire(args) }")
                .replace("store.UpdateAsync(", "Roblox.call(store, \"UpdateAsync\", "),
            "acquire resources",
        );
    }
}

#[test]
fn changed_catalog_slots_do_not_downgrade_to_unchecked_callbacks() {
    for (class, name, index) in [
        ("RunService", "BindToRenderStep", 2),
        ("RunService", "BindToSimulation", 0),
        ("GlobalDataStore", "UpdateAsync", 1),
        ("MarketplaceService", "BindReceiptHandler", 1),
    ] {
        let (_, m) = embedded().lookup(class, name).unwrap();
        let mut changed: pristine::bindings::api::Member =
            serde_json::from_value(serde_json::to_value(m).unwrap()).unwrap();
        assert!(changed
            .signature(class, class, Access::Call)
            .restriction
            .is_none());
        changed.parameters[index].ty.name.push('?');
        assert!(changed
            .signature(class, class, Access::Call)
            .restriction
            .is_some());
        changed.parameters.remove(index);
        assert!(changed
            .signature(class, class, Access::Call)
            .restriction
            .is_some());
    }
}

#[test]
fn frame_slots_reject_serial_callbacks_and_unowned_render_bindings() {
    for expr in [
        "r.BindToRenderStep(\"hud\", 10, tick)",
        "Roblox.call(r, \"BindToRenderStep\", \"hud\", 10, tick)",
        "r.BindToSimulation(tick)",
        "r.BindToAnimation(tick)",
        "r.onHeartbeat(tick)",
        "r.onPreRender(tick)",
    ] {
        let source = format!(
            r#"
            fn tick(dt: number) in frame {{ assert dt > 0.0 }}
            fn register(r: Roblox.RunService) -> Connection uses reads, writes, io(roblox) {{
                {expr}
            }}
        "#
        );
        checked("client", &source, &[]).unwrap();
        reject(
            "client",
            &source.replace("in frame", "in no_yield"),
            "frame context",
        );
        reject(
            "client",
            &source.replace("tick)", "|dt| { sleep(1) })"),
            "yield",
        );
    }
    reject("client",
        "fn f(r:Roblox.RunService) uses reads,writes,io(roblox) { let c = r.BindToRenderStep(\"lost\", 1, |dt| {}) }",
        "consume");
}

#[test]
fn frames_allow_local_property_updates_and_queries_but_not_registration_or_destruction() {
    let register = |body: &str| {
        format!(
            r#"
        fn register(r: Roblox.RunService, p: Roblox.Part, camera: Roblox.Camera) -> Connection
            uses reads, writes, io(roblox) {{
            r.BindToRenderStep("view", 1, |dt| {{ {body} }})
        }}
    "#
        )
    };
    checked(
        "client",
        &register(
            r#"
        camera.setCFrame(p.GetPivot())
        Roblox.write(p, "Name", concat(p.Name, "!"))
        p.SetAttribute("dt", dt)
    "#,
        ),
        &[],
    )
    .unwrap();
    for bad in [
        "p.Destroy()",
        "let _ = Roblox.new(\"Part\")",
        "let c = r.onHeartbeat(|n| {}) dispose(c)",
        "let _ = p.Clone()",
        "let _ = Roblox.getService(\"Lighting\")",
    ] {
        reject("client", &register(bad), "frame context");
    }
    reject(
        "client",
        "fn f(p:Roblox.Part) -> string uses reads in frame { p.Name }",
        "io(roblox)",
    );
    for (receiver, name, mode, context) in [
        ("Camera", "CFrame", Access::Write, "frame"),
        ("Part", "GetPivot", Access::Call, "frame"),
        ("RunService", "PreRender", Access::Connect, "no_yield"),
        ("Part", "Destroy", Access::Call, "no_yield"),
        ("Part", "WaitForChild", Access::Call, "serial"),
    ] {
        let (owner, member) = embedded().lookup(receiver, name).unwrap();
        assert_eq!(
            member.signature(receiver, &owner.name, mode).context,
            context
        );
    }
}

#[test]
fn receipt_handlers_may_yield_but_charge_their_authority() {
    for expr in [
        "m.BindReceiptHandler(Enum.ReceiptType.DeveloperProduct, |info| { sleep(1) Enum.ReceiptDecision.NotProcessedYet })",
        "m.setProcessReceipt(|info| { sleep(1) Enum.ProductPurchaseDecision.NotProcessedYet })",
    ] {
        let source = format!("fn register(m: Roblox.MarketplaceService) -> Connection uses reads, writes, io(roblox), io(marketplace) {{ {expr} }}");
        checked("server", &source, &["marketplace"]).unwrap();
        reject("client", &source, "server crate");
        reject("server", &source.replace("io(marketplace) {", "io(marketplace) authority(reads,writes,io(roblox),io(marketplace)) {"), "omits 'yields'");
        let notify = source
            .replace("m: Roblox.MarketplaceService", "m: Roblox.MarketplaceService, event: Roblox.RemoteEvent")
            .replace("sleep(1)", "event.FireAllClients(1)");
        checked("server", &notify, &["marketplace", "remotes"]).unwrap();
        let error = checked("server", &notify, &["marketplace"]).err().unwrap();
        assert!(error.contains("lacks capability") && error.contains("remotes"), "{error}");
    }
}

#[test]
fn typed_callbacks_and_lightweight_connection_host_run_in_luau() {
    use pristine::{EmitOptions, EmitTarget};
    use std::{fs, path::Path};
    let client = checked(
        "client",
        r#"
        fn tick(dt: number, part: Roblox.Part) uses reads, writes, io(roblox) in frame {
            assert dt > 0.0
            part.setName(concat(part.Name, "!"))
        }
        pub fn render(r: Roblox.RunService, part: Roblox.Part) -> Connection uses reads, writes, io(roblox) {
            r.BindToRenderStep("hud", 10, |dt| { tick(dt, part) })
        }
        pub fn clear(r: Roblox.RunService) uses reads, writes, io(roblox) {
            Roblox.call(r, "UnbindFromRenderStep", "hud")
        }
        pub fn simulate(r: Roblox.RunService) -> Connection uses reads, writes, io(roblox) {
            r.BindToSimulation(|dt| { assert dt == 0.5 })
        }
        pub fn animate(r: Roblox.RunService) -> Connection uses reads, writes, io(roblox) {
            r.BindToAnimation(|dt| { assert dt == 0.1 })
        }
        pub fn heartbeat(r: Roblox.RunService, part: Roblox.Part) -> Connection uses writes, io(roblox) {
            r.onHeartbeat(|dt| { tick(dt, part) })
        }
    "#,
        &[],
    )
    .unwrap();
    let server = checked(
        "server",
        r#"
        pub fn update(store: Roblox.GlobalDataStore) -> Roblox.Tuple
            uses reads, writes, io(roblox), io(datastore), yields {
            store.UpdateAsync("balance", |args| {
                let current = match Roblox.asInt(args.get(0)) { Some(n) => n, None => 0 }
                Roblox.tuple(current + 1, args.get(1), false, args.get(3))
            })
        }
        fn merge(args: Roblox.Tuple) -> Roblox.Tuple in no_yield {
            let prev = match Roblox.asDictionary(args.get(0)) {
                Some(d) => d, None => Roblox.dictionary()
            }
            let items = match Roblox.asArray(prev.get("items")) {
                Some(xs) => xs, None => Roblox.array()
            }
            let next = Roblox.dictionary("count", items.len(), "first", items.get(0))
            Roblox.tuple(next, Roblox.array(7), Roblox.dictionary("schema", 2))
        }
        pub fn save(store: Roblox.GlobalDataStore) -> Roblox.Tuple
            uses reads, writes, io(roblox), io(datastore), yields {
            store.UpdateAsync("save", merge)
        }
        pub fn hash(store: Roblox.MemoryStoreHashMap) -> Roblox.Variant
            uses reads, writes, io(roblox), io(datastore), yields {
            store.UpdateAsync("save", |args| { Roblox.tuple(merge(args).get(0)) }, 60)
        }
        pub fn sorted(store: Roblox.MemoryStoreSortedMap) -> Roblox.Tuple
            uses reads, writes, io(roblox), io(datastore), yields {
            store.UpdateAsync("save", |args| { Roblox.tuple(merge(args).get(0), args.get(1)) }, 60)
        }
        pub fn process(m: Roblox.MarketplaceService) -> Connection
            uses writes, io(roblox), io(marketplace) {
            m.setProcessReceipt(|info| {
                assert match Roblox.asInt(info.get("PlayerId")) { Some(n) => n == 7, None => false }
                Enum.ProductPurchaseDecision.PurchaseGranted
            })
        }
        pub fn receive(m: Roblox.MarketplaceService, store: Roblox.GlobalDataStore) -> Connection
            uses reads, writes, io(roblox), io(marketplace) {
            m.BindReceiptHandler(Enum.ReceiptType.DeveloperProduct, |info| {
                assert match Roblox.asInt(info.get("PlayerId")) { Some(n) => n == 7, None => false }
                let result = store.UpdateAsync("received", |args| { Roblox.tuple(true) })
                assert match Roblox.asBool(result.get(0)) { Some(saved) => saved, None => false }
                Enum.ReceiptDecision.Processed
            })
        }
        pub fn subscribe(s: Roblox.MessagingService) -> Connection
            uses reads, writes, io(roblox), io(messaging), yields {
            s.SubscribeAsync("news", Roblox.callback(|args| { args }))
        }
    "#,
        &["datastore", "marketplace", "messaging"],
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bindings/native_callbacks.luau");
    for options in [EmitOptions::default(), EmitOptions::release()] {
        for (name, module) in [("client", &client), ("server", &server)] {
            let code = module
                .emit_with_options(EmitTarget::Module, options)
                .unwrap();
            assert!(
                code.contains(include_str!("../src/connection_host.luau")),
                "{name} switched hosts"
            );
            support::luau_analyze::check_clean(name, &code);
            fs::write(path.join(format!("{name}.luau")), code).unwrap();
        }
        for level in ["0", "1", "2"] {
            let out = support::run_lune_file(&fixture, &[path.to_str().unwrap(), level]);
            assert_eq!(out.trim(), "passed");
        }
    }
}
