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
    let player = "fn f(p:Roblox.Players) uses reads, io(roblox) { let _ = p.LocalPlayer }";
    checked("client", player, &[]).unwrap();
    reject("server", player, "client crate");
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
