mod support;

use std::{fs, path::Path};
use support::luau_analyze;

const SCHEMA: &str = include_str!("fixtures/remotes/schema.pr");

fn cli(root: &Path, command: &str) -> std::process::Output {
    support::cli(command, root, &[])
}

fn package(path: &Path, realm: &str, caps: &str, deps: &str, source: &str) {
    let name = path.file_name().unwrap().to_str().unwrap();
    support::write_package(
        path,
        &format!("[crate]\nname='{name}'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=[{caps}]\n{deps}"),
        source,
    );
}

#[test]
fn project_codecs_and_trusted_host() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    package(&path.join("schema"), "shared", "", "", SCHEMA);
    let source = "use schema::BuyItem; pub fn request()->BuyItem.Request { BuyItem.Request {item:7, request_id:-1} } pub fn id(r:BuyItem.Request)->int {r.request_id}";
    let send = "pub fn purchase() uses io(remotes) { BuyItem.send(request()) }";
    for (name, realm, caps) in [
        ("client", "client", "'remotes'"),
        ("server", "server", "'remotes'"),
        ("localonly", "client", ""),
    ] {
        let root = path.join(name);
        package(
            &root,
            realm,
            caps,
            "[dependencies]\nschema={path='../schema'}",
            &format!("{source} {}", if name == "client" { send } else { "" }),
        );
        let code = support::assert_ok(cli(&root, "emit"));
        luau_analyze::check_clean(name, &code);
        let release = support::assert_ok(support::cli("emit", &root, &["--release"]));
        luau_analyze::check_clean(name, &release);
        fs::write(path.join(format!("{name}.luau")), code).unwrap();
    }
    fs::write(
        path.join("driver.luau"),
        include_str!("fixtures/remotes/host.luau"),
    )
    .unwrap();
    support::run_lune_in(path, "driver.luau", &[]);
    let client = path.join("client");
    for backend in ["reference", "lune"] {
        support::assert_ok(support::cli(
            "run",
            &client,
            &["purchase", "--backend", backend],
        ));
    }
    let model = pristine::project::compile_input(&client).ok().unwrap();
    model.run("purchase", &[]).unwrap();
    let frames = model.take_remote_frames();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].0, "BuyItem");
    assert_eq!(
        model.decode_remote("BuyItem", &frames[0].1).unwrap(),
        model.run("request", &[]).unwrap()
    );
    for (root, bad, diagnostic) in [
        (
            "client",
            send.replace(" uses io(remotes)", ""),
            "undeclared effect",
        ),
        ("localonly", send.into(), "capability"),
        ("server", send.into(), "client crate"),
        (
            "client",
            send.replace("BuyItem.send(request())", "BuyItem.send(7)"),
            "E0201",
        ),
        (
            "client",
            format!("{send} fn indirect() {{purchase()}}"),
            "undeclared effect",
        ),
    ] {
        fs::write(
            path.join(root).join("src/lib.pr"),
            format!("{source} {bad}"),
        )
        .unwrap();
        let out = cli(&path.join(root), "check");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(diagnostic), "{err}");
    }
    for realm in ["client", "server"] {
        let root = path.join(realm);
        fs::write(root.join("src/lib.pr"), SCHEMA).unwrap();
        let out = cli(&root, "check");
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("shared crate"));
    }
}

fn probe(ty: &str, bytes: u32) -> String {
    format!("remote Probe {{ request: {{ value: {ty} }}, limits: {{ depth: 8, elements: 32, bytes: {bytes}, rate: 1 per 1 s }} }}")
}

#[test]
fn byte_limit_uses_the_smallest_encoding() {
    let declarations = "
        record Empty {}
        record Pair { a: int, b: bool }
        enum Choice { Big(p: Pair), Small(a: bool, b: u32) }
        type Score = number where 0 <= self && self <= 1
    ";
    for (ty, minimum) in [
        ("Empty", 0),
        ("()", 1),
        ("(bool, u32, i32, int, number, Score)", 33),
        ("(Pair, Pair)", 18),
        ("Choice", 9),
        ("Option<Pair>", 1),
        ("Result<Pair, ()>", 2),
        ("Result<Empty, Pair>", 1),
        ("Array<Pair>", 4),
        ("Map<string, Pair>", 4),
        ("string", 4),
        ("bytes", 4),
        ("Vector3", 24),
        ("CFrame", 96),
        ("Color3", 3),
        ("Vector2", 16),
        ("UDim", 12),
        ("UDim2", 24),
        ("Material", 4),
        ("Enum.PlaybackState", 4),
    ] {
        let source = |limit| format!("{declarations}{}", probe(ty, limit));
        pristine::compile(&source(minimum)).unwrap();
        if minimum > 0 {
            let err = pristine::compile(&source(minimum - 1)).err().expect(ty);
            assert_eq!(err.code, "E0252", "{ty}");
            assert!(
                err.message.contains(&format!("requires {minimum} byte")),
                "{ty}: {err:?}"
            );
        }
    }
}

#[test]
fn minimum_size_still_validates_every_branch_and_handles_shared_schemas() {
    for (schema, ty, message) in [
        ("record Loop { next: Option<Loop> }", "Loop", "recursive"),
        (
            "enum Choice { Fine, Bad(p: Player) }",
            "Choice",
            "unsupported",
        ),
        ("", "Result<bool, Array<Instance>>", "unsupported"),
        ("enum Never {}", "Never", "no encodable request value"),
    ] {
        let err = pristine::compile(&format!("{schema} {}", probe(ty, 4)))
            .err()
            .expect(ty);
        assert_eq!(err.code, "E0252");
        assert!(err.message.contains(message), "{ty}: {err:?}");
    }
    let schema = "enum Never {} enum Choice { Missing(x: Never), Valid }";
    let source = probe("(Option<Never>, Result<Never, bool>, Choice)", 7);
    let module = pristine::compile(&format!("{schema} {source}")).unwrap();
    let data = [0, 1, 0, 1, 0, 0, 0];
    let request = module.decode_remote("Probe", &data).unwrap();
    assert_eq!(module.encode_remote("Probe", &request).unwrap(), data);

    let mut shared = String::from("record Row0 { x: bool }\n");
    for i in 0..64 {
        shared.push_str(&format!("record Row{} {{ a: Row{i}, b: Row{i} }}\n", i + 1));
    }
    let err = pristine::compile(&(shared + &probe("Row64", u32::MAX)))
        .err()
        .unwrap();
    assert_eq!(err.code, "E0252");
    assert!(err.message.contains("exceeds"), "{err:?}");
}

#[test]
fn payload_free_enum_alias_needs_a_four_byte_tag() {
    use pristine::{compile, EmitOptions, EmitTarget, Value};

    let source = r#"
        pub enum Mode { Stand, Slide, Crouch }
        pub type Motion = Mode
        pub remote Action {
            request: { mode: Motion },
            limits: { depth: 2, elements: 2, bytes: 4, rate: 6 per 1 s }
        }
        pub fn sample(i: int) -> Action.Request {
            let mode = if i == 0 { Mode.Stand } else { if i == 1 { Mode.Slide } else { Mode.Crouch } }
            Action.Request { mode }
        }
        pub fn same(a: Action.Request, b: Action.Request) -> bool { a == b }
    "#;
    for limit in 0..4 {
        let bad = source.replace("bytes: 4", &format!("bytes: {limit}"));
        let err = compile(&bad).err().unwrap();
        assert_eq!(err.code, "E0252");
        assert_eq!(&bad[err.span.start..err.span.end], limit.to_string());
        assert!(
            err.message.contains("Action")
                && err.message.contains(&format!("byte limit {limit}"))
                && err.message.contains("requires 4 bytes"),
            "{err:?}"
        );
    }

    let module = compile(source).unwrap();
    for tag in 0..3u32 {
        let value = module.run("sample", &[Value::Int(tag.into())]).unwrap();
        assert_eq!(
            module.encode_remote("Action", &value).unwrap(),
            tag.to_le_bytes()
        );
        assert_eq!(
            module.decode_remote("Action", &tag.to_le_bytes()).unwrap(),
            value
        );
    }
    for bad in [&[][..], &[0; 3], &[0; 5], &[3, 0, 0, 0]] {
        assert!(module.decode_remote("Action", bad).is_err());
    }
    for mode in [EmitOptions::dev(Some(0)), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Module, mode).unwrap();
        let host = format!(
            r#"
            local api = (function()
            {code}
            end)()
            local codec = api["$remotes"].Action
            for i = 0, 2 do
                local wire = buffer.create(4)
                buffer.writeu32(wire, 0, i)
                assert(buffer.tostring(codec.encode(api.sample(i))) == buffer.tostring(wire))
                assert(api.same(codec.decode(wire), api.sample(i)))
            end
            for _, bad in {{buffer.create(0), buffer.create(3), buffer.create(5), buffer.fromstring("\3\0\0\0")}} do
                assert(not pcall(codec.decode, bad))
            end
            print("ok")
        "#
        );
        assert_eq!(
            support::run_lune_opt(&host, mode.optimize.unwrap()).trim(),
            "ok"
        );
    }
}

fn text_id_schema() -> String {
    SCHEMA.replace("type RequestId = int", "type RequestId = string")
}

fn batch() -> Vec<u8> {
    let mut bytes = vec![2, 0, 0, 0, 1, 0, 0, 0, b'A', 1, 2, 0, 0, 0, 0xc3, 0xa9, 0];
    bytes.extend((-2i32).to_le_bytes());
    bytes
}

#[test]
fn reference_limits_and_emitted_codec_agree() {
    let batch = batch();
    let sample = r#"pub fn sample() -> Batch.Request {
        Batch.Request {rows: [Entry {label:"A", active:true}, Entry {label:"é", active:false}], id:-2}
    }"#;
    let module = pristine::compile(&format!("{SCHEMA} {sample}")).unwrap();
    let value = module.run("sample", &[]).unwrap();
    assert_eq!(module.encode_remote("Batch", &value).unwrap(), batch);
    assert_eq!(module.decode_remote("Batch", &batch).unwrap(), value);
    let mut scalar = 7u32.to_le_bytes().to_vec();
    scalar.extend((-1f64).to_le_bytes());
    let mut cases = vec![];
    for (schema, name, valid) in [(SCHEMA, "Batch", &batch), (SCHEMA, "BuyItem", &scalar)] {
        cases.push((schema.to_owned(), name, valid.clone(), true));
        for n in 0..valid.len() {
            cases.push((schema.into(), name, valid[..n].to_vec(), false));
        }
        let mut extra = valid.clone();
        extra.push(0);
        cases.push((schema.into(), name, extra.clone(), false));
        cases.push((
            schema
                .replace("bytes: 21", "bytes: 22")
                .replace("bytes: 12", "bytes: 13"),
            name,
            extra,
            false,
        ));
    }
    for (old, new, name, data) in [
        ("depth: 3", "depth: 2", "Batch", &batch),
        ("elements: 8", "elements: 7", "Batch", &batch),
        ("bytes: 21", "bytes: 20", "Batch", &batch),
        ("depth: 1", "depth: 0", "BuyItem", &scalar),
        ("elements: 2", "elements: 1", "BuyItem", &scalar),
    ] {
        cases.push((SCHEMA.replace(old, new), name, data.clone(), false));
    }
    for (limit, ok) in [(12, true), (11, false)] {
        cases.push((
            text_id_schema().replace("bytes: 12", &format!("bytes: {limit}")),
            "BuyItem",
            b"\x07\0\0\0\x04\0\0\0test".to_vec(),
            ok,
        ));
    }
    for (index, byte) in [(0, 255), (4, 255), (16, 2), (14, 0xc0)] {
        let mut bad = batch.clone();
        bad[index] = byte;
        cases.push((SCHEMA.into(), "Batch", bad, false));
    }
    for n in [f64::NAN, f64::INFINITY, -0.0, 0.5, 9007199254740992.] {
        let mut bad = scalar.clone();
        bad[4..].copy_from_slice(&n.to_le_bytes());
        cases.push((SCHEMA.into(), "BuyItem", bad, false));
    }
    let refined = SCHEMA.replace(
        "type RequestId = int",
        "type RequestId = number where 0 <= self && self <= 1",
    );
    for (n, ok) in [
        (0f64, true),
        (1., true),
        (1f64.next_up(), false),
        (-0.1, false),
        (f64::NAN, false),
    ] {
        let mut frame = scalar.clone();
        frame[4..].copy_from_slice(&n.to_le_bytes());
        cases.push((refined.clone(), "BuyItem", frame, ok));
    }
    let dir = tempfile::tempdir().unwrap();
    let mut emitted = std::collections::BTreeMap::new();
    let mut driver = include_str!("fixtures/remotes/preflight.luau").to_owned();
    for (source, name, data, ok) in cases {
        let m = pristine::compile(&source).unwrap();
        let value = m.decode_remote(name, &data);
        assert_eq!(value.is_ok(), ok);
        if let Ok(value) = value {
            assert_eq!(m.encode_remote(name, &value).unwrap(), data);
        }
        let next = emitted.len();
        let id = *emitted.entry(source).or_insert_with(|| {
            fs::write(
                dir.path().join(format!("case{next}.luau")),
                m.emit(pristine::EmitTarget::Module, None).unwrap(),
            )
            .unwrap();
            next
        });
        let blob = data
            .iter()
            .map(|b| format!("\\x{b:02x}"))
            .collect::<String>();
        driver.push_str(&format!("do local codec = loadCodec('case{id}')['$remotes'].{name}\nlocal bytes = '{blob}'\nconstructed = 0\nlocal ok, req = pcall(codec.decode,buffer.fromstring(bytes))\nassert(ok == {ok} and (if ok then constructed > 0 else constructed == 0))\nif ok then assert(buffer.tostring(codec.encode(req)) == bytes) end end\n"));
    }
    fs::write(dir.path().join("driver.luau"), driver).unwrap();
    support::run_lune_in(dir.path(), "driver.luau", &[]);
}

#[test]
fn linked_client_sends_from_source_at_startup() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("game");
    // Batch is declared by the same schema, but unused and absent in the place.
    let schema = format!("{SCHEMA}\nremote Receipt {{ request: {{ id:int }} limits: {{ depth: 1, elements: 1, bytes: 8, rate: 1 per 1 s }} }}");
    package(&root.join("schema"), "shared", "", "", &schema);
    package(
        &root,
        "client",
        "'remotes','writes'",
        "[dependencies]\nschema={path='schema'}",
        r#"
        use schema::{BuyItem, Receipt};
        pub fn start() uses io(remotes) in no_yield {
            BuyItem.send(BuyItem.Request {item:7, request_id:-1})
        }
        pub fn listen(app:AppScope) uses writes,io(remotes) in no_yield {
            let handler = Receipt.onClient(|req| { assert req.id > 0 })
            app.own(handler)
        }
    "#,
    );
    let mut place: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/placement/custom.project.json")).unwrap();
    place["tree"]["ReplicatedStorage"]["Remotes"] = serde_json::json!({
        "$className":"Folder",
        "BuyItem":{"$className":"RemoteEvent"},
        "Receipt":{"$className":"RemoteEvent"}
    });
    fs::create_dir(root.join("slots")).unwrap();
    fs::write(root.join("slots/math.luau"), "-- pristine:module schema\n").unwrap();
    fs::write(root.join("slots/app.luau"), "-- pristine:module game\n").unwrap();
    fs::write(
        root.join("slots/boot.client.luau"),
        "-- pristine:bootstrap\n",
    )
    .unwrap();
    fs::write(root.join("place.project.json"), place.to_string()).unwrap();
    fs::write(
        root.join("place.luau"),
        include_str!("fixtures/remotes/place.luau"),
    )
    .unwrap();
    for release in [false, true] {
        let mut args = vec![
            "build",
            ".",
            "--rojo",
            "place.project.json",
            "-o",
            "client.rbxlx",
        ];
        if release {
            args.push("--release");
        }
        support::assert_ok(support::cli_in(&root, &args));
        assert!(luau_analyze::check_rbxlx("linked_remote", &root.join("client.rbxlx")) > 0);
        let output = support::run_lune_in(&root, "place.luau", &[]);
        assert_eq!(output.trim(), "verified startup");
    }
}

#[test]
fn option_map_and_variant_preflight() {
    let schema = include_str!("fixtures/remotes/sums.pr");
    let module = pristine::compile(schema).unwrap();
    let value = module.run("sample", &[]).unwrap();
    let bytes = module.encode_remote("Feed", &value).unwrap();
    assert_eq!(module.decode_remote("Feed", &bytes).unwrap(), value);
    let code = module.emit(pristine::EmitTarget::Module, None).unwrap();
    luau_analyze::check("feed", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("feed.luau"), code).unwrap();
    let hex = |b: &[u8]| b.iter().map(|b| format!("\\x{b:02x}")).collect::<String>();
    let mut driver = include_str!("fixtures/remotes/preflight.luau").to_owned();
    driver.push_str(&format!("local api=loadCodec('feed')\nlocal codec=api['$remotes'].Feed\nlocal bytes='{}'\nassert(buffer.tostring(codec.encode(api.sample()))==bytes)\nassert(api.good(codec.decode(buffer.fromstring(bytes))))\n",hex(&bytes)));
    let mut bad = Vec::new();
    for cut in 0..bytes.len() {
        bad.push(bytes[..cut].to_vec());
    }
    for (offset, byte) in [(0, 255), (9, 2), (14, b'a'), (14, b'0'), (16, 3), (25, 4)] {
        let mut frame = bytes.clone();
        frame[offset] = byte;
        bad.push(frame);
    }
    for frame in bad {
        assert!(
            module.decode_remote("Feed", &frame).is_err(),
            "accepted {frame:?}"
        );
        driver.push_str(&format!("constructed=0; assert(not pcall(codec.decode,buffer.fromstring('{}')) and constructed==0)\n",hex(&frame)));
    }
    fs::write(dir.path().join("driver.luau"), driver).unwrap();
    support::run_lune_in(dir.path(), "driver.luau", &[]);
}

#[test]
fn owned_callbacks_and_targeted_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    package(&path.join("schema"), "shared", "", "", SCHEMA);
    let common="use schema::BuyItem; pub fn request()->BuyItem.Request {BuyItem.Request {item:7,request_id:-1}} pub fn stop(c: Connection) uses writes in no_yield { dispose(c) }";
    let server = "fn echo(p: Player,r: BuyItem.Request) uses io(remotes) in no_yield { BuyItem.sendTo(p,r) } pub fn install()->Connection uses writes, io(remotes) in no_yield { BuyItem.onServer(echo) }";
    let client = "pub fn counter()->atom<int> uses writes { atom<int>(0) } pub fn count(n:atom<int>)->int uses reads {n.get()} pub fn listen(n:atom<int>)->Connection uses reads,writes,io(remotes) in no_yield { BuyItem.onClient(|req| { assert req.item==7; n.set(n.get()+1) }) }";
    for (realm, source) in [("client", client), ("server", server)] {
        let root = path.join(realm);
        package(
            &root,
            realm,
            "'reads','writes','remotes'",
            "[dependencies]\nschema={path='../schema'}",
            &format!("{common} {source}"),
        );
        let code = support::assert_ok(cli(&root, "emit"));
        luau_analyze::check(realm, &code);
        fs::write(path.join(format!("{realm}.luau")), code).unwrap();
    }
    let sr = pristine::project::compile_input(&path.join("server"))
        .ok()
        .unwrap();
    let cl = pristine::project::compile_input(&path.join("client"))
        .ok()
        .unwrap();
    let conn = sr.run("install", &[]).unwrap();
    let count = cl.run("counter", &[]).unwrap();
    let listener = cl.run("listen", std::slice::from_ref(&count)).unwrap();
    let bytes = cl
        .encode_remote("BuyItem", &cl.run("request", &[]).unwrap())
        .unwrap();
    let a = pristine::ModelInstance::player("original", 7);
    let b = pristine::ModelInstance::player("replacement", 7);
    let c = pristine::ModelInstance::player("other", 8);
    assert!(sr.deliver_remote("BuyItem", Some(&a), 0., &bytes).unwrap());
    assert!(sr.deliver_remote("BuyItem", Some(&b), 0., &bytes).unwrap());
    assert!(!sr.deliver_remote("BuyItem", Some(&b), 0., &bytes).unwrap());
    assert!(sr.deliver_remote("BuyItem", Some(&c), 0., &bytes).unwrap());
    let frames = sr.take_targeted_remote_frames();
    for ((name, player, frame), recipient) in frames.iter().zip([a, b, c]) {
        assert_eq!(name, "BuyItem");
        assert_eq!(player, &recipient);
        assert!(cl.deliver_remote("BuyItem", None, 0., frame).unwrap());
    }
    assert_eq!(frames.len(), 3);
    cl.run("stop", &[listener]).unwrap();
    assert!(!cl.deliver_remote("BuyItem", None, 0., &bytes).unwrap());
    assert_eq!(cl.run("count", &[count]).unwrap(), pristine::Value::Int(3));
    sr.run("stop", &[conn]).unwrap();
    fs::write(path.join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        path.join("driver.luau"),
        include_str!("fixtures/remotes/delivery.luau"),
    )
    .unwrap();
    support::run_lune_in(path, "driver.luau", &[]);
}

#[test]
fn owner_snapshot_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    package(
        &path.join("schema"),
        "shared",
        "",
        "",
        include_str!("fixtures/remotes/replication-schema.pr"),
    );
    let lib = support::repo().join("std/replication");
    package(
        &path.join("replication"),
        "shared",
        "",
        "",
        &fs::read_to_string(lib.join("src/lib.pr")).unwrap(),
    );
    for (realm, source) in [
        (
            "client",
            include_str!("fixtures/remotes/replication-client.pr"),
        ),
        (
            "server",
            include_str!("fixtures/remotes/replication-server.pr"),
        ),
    ] {
        let root = path.join(realm);
        package(
            &root,
            realm,
            "'reads','writes','remotes'",
            "[dependencies]\nschema={path='../schema'}\nreplication={path='../replication'}",
            source,
        );
        let code = support::assert_ok(cli(&root, "emit"));
        luau_analyze::check(realm, &code);
        fs::write(path.join(format!("{realm}.luau")), code).unwrap();
    }
    fs::write(path.join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        path.join("driver.luau"),
        include_str!("fixtures/remotes/restart.luau"),
    )
    .unwrap();
    support::run_lune_in(path, "driver.luau", &[]);
}

#[test]
fn subscriptions_charge_the_callback_and_restrict_realms() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    package(&path.join("schema"), "shared", "", "", SCHEMA);
    for (realm,source,diagnostic) in [
        ("client", "fn stop(r:BuyItem.Request) uses yields { sleep(1) } pub fn sub()->Connection uses writes,yields,io(remotes) {BuyItem.onClient(stop)}", "E0224"),
        ("client", "pub fn bad()->Connection uses writes,io(remotes) {BuyItem.onServer()}", "E0252"),
        ("client", "pub fn bad() uses io(remotes) {BuyItem.sendTo()}", "E0252"),
        ("server", "pub fn bad()->Connection uses writes,io(remotes) {BuyItem.onClient()}", "E0252"),
        ("server", "pub fn bad(p:Player,r:BuyItem.Request) {BuyItem.sendTo(p,r)}", "E0222"),
        ("server", "pub fn bad(r:BuyItem.Request) uses io(remotes) {BuyItem.sendTo(8,r)}", "E0201"),
        ("client", "pub fn bad() uses writes,io(remotes) {BuyItem.onClient(|r| { () });}", "E0232"),
        ("client", "pub fn bad(n:atom<int>)->Connection uses writes,io(remotes) authority(writes,io(remotes)) {BuyItem.onClient(|r| {assert n.get()==1;})}", "reads"),
    ] {
        let root=path.join(realm);
        package(&root,realm,"'reads','writes','yields','remotes'","[dependencies]\nschema={path='../schema'}",&format!("use schema::BuyItem; {source}"));
        let out=cli(&root,"check");
        assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains(diagnostic),"{source}: {}",String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn spatial_bytes_enum_and_tuple_remotes_match_between_reference_and_luau() {
    use pristine::placement::{link_realms, LinkOutput};
    use pristine::{compile, EmitTarget, Value};

    let source = r#"
pub remote SyncEntity {
    request: {
        pos: Vector3,
        pose: CFrame,
        tint: Color3,
        uv: Vector2,
        pad: UDim,
        rect: UDim2,
        mat: Material,
        key: KeyCode,
        blob: bytes,
        pair: (Vector3, int),
        tags: Map<bytes, int>,
        font: Enum.Font,
        playback: Enum.PlaybackState,
    },
    limits: { depth: 4, elements: 64, bytes: 512, rate: 20 per 1 s }
}

pub fn sample(raw_a: bytes, raw_b: bytes) -> SyncEntity.Request {
    var tags: Map<bytes, int> = Map.new()
    tags[raw_b] = 2
    tags[raw_a] = 1
    SyncEntity.Request {
        pos: Engine.vector(1.5, -2.25, 4.0),
        pose: Engine.pose(Engine.vector(10.0, 20.0, 30.0), 0.25, 0.5, -0.125),
        tint: Engine.rgb(12, 180, 255),
        uv: Engine.vector2(0.5, 0.75),
        pad: Engine.udim(0.25, 12),
        rect: Engine.udim2(1.0, -8, 0.5, 16),
        mat: Enum.Material.Neon,
        key: Enum.KeyCode.W,
        blob: raw_a,
        pair: (Engine.vector(3.0, 4.0, 5.0), 99),
        tags,
        font: Enum.Font.Gotham,
        playback: Enum.PlaybackState.Completed,
    }
}

pub fn same(a: SyncEntity.Request, b: SyncEntity.Request) -> bool {
    a == b
}
"#;

    let module = compile(source).expect("compile rich remote");
    let raw_a = Value::Bytes(vec![0xff, 0x00, 0xfe, 0x41]);
    let raw_b = Value::Bytes(vec![0xff, 0x01, 0x02]);
    let val = module
        .run("sample", &[raw_a.clone(), raw_b.clone()])
        .unwrap();
    let encoded = module
        .encode_remote("SyncEntity", &val)
        .expect("encode reference");
    let decoded = module
        .decode_remote("SyncEntity", &encoded)
        .expect("decode reference");
    assert_eq!(decoded, val);

    // Corrupt frames must be rejected by reference codec:
    // 1) NaN in pos (first 8 bytes)
    let mut bad_vec = encoded.clone();
    bad_vec[0..8].copy_from_slice(&f64::NAN.to_le_bytes());
    assert_eq!(
        module.decode_remote("SyncEntity", &bad_vec).unwrap_err(),
        "vector3"
    );

    // 2) Non-orthonormal CFrame rotation (offset 24 + 24 = 48..56)
    let mut bad_cf = encoded.clone();
    bad_cf[48..56].copy_from_slice(&5.0f64.to_le_bytes());
    assert_eq!(
        module.decode_remote("SyncEntity", &bad_cf).unwrap_err(),
        "cframe"
    );

    // 3) Out-of-f32-range Vector2 (offset 24 + 96 + 3 = 123..131)
    let mut bad_v2 = encoded.clone();
    bad_v2[123..131].copy_from_slice(&1e300f64.to_le_bytes());
    assert_eq!(
        module.decode_remote("SyncEntity", &bad_v2).unwrap_err(),
        "vector2"
    );

    // 4) Out-of-f32-range UDim scale (offset 123 + 16 = 139..147)
    let mut bad_udim = encoded.clone();
    bad_udim[139..147].copy_from_slice(&1e300f64.to_le_bytes());
    assert_eq!(
        module.decode_remote("SyncEntity", &bad_udim).unwrap_err(),
        "udim"
    );

    // 5) Out-of-f32-range UDim2 scale (offset 139 + 12 = 151..159)
    let mut bad_udim2 = encoded.clone();
    bad_udim2[151..159].copy_from_slice(&1e300f64.to_le_bytes());
    assert_eq!(
        module.decode_remote("SyncEntity", &bad_udim2).unwrap_err(),
        "udim2"
    );

    // 6) Forged invalid Material enum code (offset 151 + 24 = 175..179)
    let mut bad_enum = encoded.clone();
    bad_enum[175..179].copy_from_slice(&999_999i32.to_le_bytes());
    assert_eq!(
        module.decode_remote("SyncEntity", &bad_enum).unwrap_err(),
        "enum"
    );

    // 7) Disallowed handle / SpatialHit types still rejected statically with E0252.
    for bad_field in [
        "h: Instance",
        "p: Player",
        "hit: SpatialHit",
        "raw: Roblox.Part",
        "value: Roblox.Variant",
    ] {
        let bad_src = format!(
            "pub remote Bad {{ request: {{ {bad_field} }}, limits: {{ depth: 2, elements: 8, bytes: 64, rate: 5 per 1 s }} }}"
        );
        let err = compile(&bad_src).err().expect(bad_field);
        assert_eq!(err.code, "E0252", "{bad_field}: {}", err.message);
    }

    // Verify Luau strict analysis + exact byte-for-byte parity & adversarial rejection in Lune.
    let luau = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("remote_spatial_types", &luau);

    let dir = tempfile::tempdir().unwrap();
    let mod_path = dir.path().join("mod.luau");
    let frame_path = dir.path().join("ref.bin");
    fs::write(&mod_path, luau).unwrap();
    fs::write(&frame_path, &encoded).unwrap();
    let driver = dir.path().join("driver.luau");
    fs::write(
        &driver,
        r#"
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local process = require("@lune/process")

local api = luau.load(fs.readFile(process.args[1]))()
local refStr = fs.readFile(process.args[2])
local refBuf = buffer.fromstring(refStr)

local rawA = string.char(0xff, 0x00, 0xfe, 0x41)
local rawB = string.char(0xff, 0x01, 0x02)
local val = api.sample(rawA, rawB)
local ep = api["$remotes"].SyncEntity

local encoded = ep.encode(val)
assert(buffer.tostring(encoded) == refStr, "Luau wire bytes differ from Rust reference codec")

local decoded = ep.decode(refBuf)
assert(api.same(decoded, val), "Luau decode did not round-trip equal")

local function cloneBuf(src: buffer): buffer
    local copy = buffer.create(buffer.len(src))
    buffer.copy(copy, 0, src, 0)
    return copy
end

-- Adversarial corrupt frames must fail Luau decode too
local badVec = cloneBuf(refBuf)
buffer.writef64(badVec, 0, 0/0)
assert(not pcall(ep.decode, badVec), "NaN vector3 must fail")

local badCf = cloneBuf(refBuf)
buffer.writef64(badCf, 48, 5.0)
assert(not pcall(ep.decode, badCf), "non-rigid cframe must fail")

local badV2 = cloneBuf(refBuf)
buffer.writef64(badV2, 123, 1e300)
assert(not pcall(ep.decode, badV2), "out-of-range vector2 must fail")

local badUdim = cloneBuf(refBuf)
buffer.writef64(badUdim, 139, 1e300)
assert(not pcall(ep.decode, badUdim), "out-of-range udim must fail")

local badUdim2 = cloneBuf(refBuf)
buffer.writef64(badUdim2, 151, 1e300)
assert(not pcall(ep.decode, badUdim2), "out-of-range udim2 must fail")

local badEnum = cloneBuf(refBuf)
buffer.writei32(badEnum, 175, 999999)
assert(not pcall(ep.decode, badEnum), "forged enum code must fail")
"#,
    )
    .unwrap();

    support::run_lune_file(
        &driver,
        &[mod_path.to_str().unwrap(), frame_path.to_str().unwrap()],
    );

    // Two-realm linked build using spatial + bytes + enum + tuple remote without getfenv().
    let shared = dir.path().join("shared");
    let server = dir.path().join("server");
    let client = dir.path().join("client");
    package(&shared, "shared", "'remotes'", "", source);
    package(
        &server,
        "server",
        "'reads', 'writes', 'remotes'",
        "[dependencies]\nshared = { path = '../shared' }\n",
        r#"
use shared::SyncEntity;
pub fn init(app: AppScope) uses reads, writes, io(remotes) {
    let sub = SyncEntity.onServer(|p, req| {
        let _ = Engine.x(req.pos)
        let _ = Engine.position(req.pose)
        let _ = bytes_len(req.blob)
        let (v, _) = req.pair
        let _ = Engine.y(v)
        SyncEntity.sendTo(p, req)
    })
    app.own(sub)
}
"#,
    );
    package(
        &client,
        "client",
        "'reads', 'writes', 'remotes'",
        "[dependencies]\nshared = { path = '../shared' }\n",
        r#"
use shared::{SyncEntity, sample};
pub fn init(app: AppScope) uses reads, writes, io(remotes) {
    let req = sample(as_bytes("ab"), as_bytes("cd"))
    SyncEntity.send(req)
    let sub = SyncEntity.onClient(|msg| {
        let _ = Engine.z(msg.pos)
    })
    app.own(sub)
}
"#,
    );
    let rojo = dir.path().join("place.project.json");
    fs::write(
        &rojo,
        r#"{
  "name": "SpatialRemotePlace",
  "tree": {
    "$className": "DataModel",
    "ReplicatedStorage": {
      "$className": "ReplicatedStorage",
      "SharedSrv": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module server/shared" } },
      "Remotes": { "$className": "Folder", "SyncEntity": { "$className": "RemoteEvent" } }
    },
    "ServerScriptService": {
      "$className": "ServerScriptService",
      "Server": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module server/server" } },
      "Boot": { "$className": "Script", "$properties": { "Source": "-- pristine:bootstrap server" } }
    },
    "ReplicatedFirst": {
      "$className": "ReplicatedFirst",
      "SharedCli": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module client/shared" } },
      "Client": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module client/client" } },
      "Boot": { "$className": "LocalScript", "$properties": { "Source": "-- pristine:bootstrap client" } }
    }
  }
}"#,
    )
    .unwrap();
    let place = dir.path().join("place.rbxlx");
    if let Err(err) = link_realms(
        &server,
        Some(&client),
        &rojo,
        LinkOutput::Place(&place),
        None,
    ) {
        panic!(
            "link spatial remote place failed: {:?}",
            match err {
                pristine::project::InputError::Source(d) => format!("{}: {}", d.code, d.message),
                pristine::project::InputError::Verification(r) =>
                    format!("{}: {}", r.diagnostic.code, r.diagnostic.message),
                pristine::project::InputError::Load(m) => m,
            }
        );
    }
    assert!(luau_analyze::check_rbxlx("spatial_remote_linked", &place) > 0);
}

#[test]
fn unused_private_and_test_only_senders_do_not_require_live_instances() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    package(&path.join("schema"), "shared", "", "", SCHEMA);
    let source = r#"
use schema::BuyItem;
fn send() uses io(remotes) {
    BuyItem.send(BuyItem.Request {item:7,request_id:1})
}
test "sender" { send() }
pub fn answer() -> int { 42 }
"#;
    let root = path.join("consumer");
    package(
        &root,
        "client",
        "'remotes'",
        "[dependencies]\nschema={path='../schema'}",
        source,
    );
    let template = r#"{"name":"Local","tree":{"$className":"DataModel","ReplicatedFirst":{
        "Consumer":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module consumer"}},
        "Schema":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module schema"}},
        "Boot":{"$className":"LocalScript","$properties":{"Source":"-- pristine:bootstrap"}}}}}"#;
    fs::write(root.join("app.project.json"), template).unwrap();
    let build = || {
        support::cli_in(
            &root,
            &[
                "build",
                ".",
                "--rojo",
                "app.project.json",
                "-o",
                "app.rbxlx",
            ],
        )
    };
    support::assert_ok(cli(&root, "resolve"));
    support::assert_ok(cli(&root, "test"));
    support::assert_ok(build());
    let place = root.join("app.rbxlx");
    assert_eq!(luau_analyze::check_rbxlx("unused_sender", &place), 3);
    fs::remove_file(place).unwrap();
    fs::write(
        root.join("src/lib.pr"),
        format!("{source}\npub fn start() uses io(remotes) {{ send() }}"),
    )
    .unwrap();
    let error = build();
    let why = String::from_utf8_lossy(&error.stderr);
    assert!(!error.status.success() && why.contains("Remotes"), "{why}");
}

#[test]
fn headless_event_owners_connect_and_validate_sends_without_loopback() {
    let dir = tempfile::tempdir().unwrap();
    let source = text_id_schema();
    package(&dir.path().join("schema"), "shared", "", "", &source);
    for (realm, body) in [
        (
            "client",
            r#"test "local client" {
            let handler = BuyItem.onClient(|req| { assert false })
            BuyItem.send(BuyItem.Request { item:7, request_id:"test" })
            dispose(handler)
        }"#,
        ),
        (
            "server",
            r#"test "local server" {
            provide { Players.simulated() } {
                let root = Scope.new()
                let p = Players.simulate(42)
                let handler = BuyItem.onServer(|who,req| { assert false })
                root.own(handler)
                BuyItem.sendTo(p,BuyItem.Request {item:7,request_id:"test"})
                dispose(root)
            }
        }"#,
        ),
    ] {
        let path = dir.path().join(realm);
        package(
            &path,
            realm,
            "'reads','writes','remotes','yields'",
            "[dependencies]\nschema={path='../schema'}",
            &format!("use schema::BuyItem; {body}"),
        );
        for flags in [&[][..], &["--backend", "lune"], &["--release"]] {
            support::assert_ok(support::cli("test", &path, flags));
        }
        let m = pristine::project::compile_input(&path).ok().unwrap();
        let tests = m.emit(pristine::EmitTarget::Tests, None).unwrap();
        luau_analyze::check_clean("headless_events", &tests);
        let lib = m.emit(pristine::EmitTarget::Module, None).unwrap();
        assert!(!lib.contains("wire_model_events"));

        let schema = dir.path().join("schema/src/lib.pr");
        fs::write(&schema, source.replace("bytes: 12", "bytes: 11")).unwrap();
        for flags in [&[][..], &["--backend", "lune"], &["--release"]] {
            let out = support::cli("test", &path, flags);
            let why = String::from_utf8_lossy(&out.stderr);
            assert!(
                !out.status.success() && why.contains("R0025"),
                "{realm} {flags:?}: {why}"
            );
        }
        fs::write(schema, &source).unwrap();
    }
}
