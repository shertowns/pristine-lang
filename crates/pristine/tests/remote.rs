#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use std::{fs, path::Path, process::Command};

const SCHEMA: &str = include_str!("fixtures/remotes/schema.pr");

fn cli(root: &Path, command: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(command)
        .arg(root)
        .output()
        .unwrap()
}

fn package(path: &Path, realm: &str, caps: &str, deps: &str, source: &str) {
    fs::create_dir_all(path.join("src")).unwrap();
    fs::write(path.join("src/lib.pr"), source).unwrap();
    let name = path.file_name().unwrap().to_str().unwrap();
    fs::write(path.join("pristine.toml"),format!("[crate]\nname='{name}'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=[{caps}]\n{deps}")).unwrap();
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
        let output = cli(&root, "emit");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let code = String::from_utf8(output.stdout).unwrap();
        luau_analyze::check(name, &code);
        fs::write(path.join(format!("{name}.luau")), code).unwrap();
    }
    fs::write(
        path.join("driver.luau"),
        include_str!("fixtures/remotes/host.luau"),
    )
    .unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let run = Command::new(lune)
        .current_dir(path)
        .args(["run", "driver.luau"])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let client = path.join("client");
    for backend in ["reference", "lune"] {
        let run = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("run")
            .arg(&client)
            .args(["purchase", "--backend", backend])
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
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
        ("bytes: 12", "bytes: 11", "BuyItem", &scalar),
    ] {
        cases.push((SCHEMA.replace(old, new), name, data.clone(), false));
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
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let out = Command::new(lune)
        .current_dir(dir.path())
        .args(["run", "driver.luau"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn linked_client_sends_from_source_at_startup() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("game");
    package(&root.join("schema"), "shared", "", "", SCHEMA);
    package(&root, "client", "'remotes'", "[dependencies]\nschema={path='schema'}",
        "use schema::BuyItem; pub fn start() uses io(remotes) { BuyItem.send(BuyItem.Request {item:7, request_id:-1}) }");
    let mut place: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/placement/custom.project.json")).unwrap();
    place["tree"]["ReplicatedStorage"]["Remotes"] =
        serde_json::json!({"$className":"Folder","BuyItem":{"$className":"RemoteEvent"}});
    fs::create_dir(root.join("slots")).unwrap();
    fs::write(root.join("slots/math.luau"), "-- pristine:module schema\n").unwrap();
    fs::write(root.join("slots/app.luau"), "-- pristine:module game\n").unwrap();
    fs::write(
        root.join("slots/boot.client.luau"),
        "-- pristine:bootstrap\n",
    )
    .unwrap();
    fs::write(root.join("place.project.json"), place.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(&root)
        .args([
            "build",
            ".",
            "--rojo",
            "place.project.json",
            "-o",
            "client.rbxlx",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let xml = fs::read_to_string(root.join("client.rbxlx")).unwrap();
    let document = roxmltree::Document::parse(&xml).unwrap();
    for node in document
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
    {
        let source = node.text().unwrap();
        let host =
            "--!strict\nlocal game: any, task: any, warn: any, require: any = nil, nil, nil, nil\n";
        luau_analyze::check("linked_remote", &source.replacen("--!strict\n", host, 1));
    }
    fs::write(
        root.join("place.luau"),
        include_str!("fixtures/remotes/place.luau"),
    )
    .unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let out = Command::new(lune)
        .current_dir(root)
        .args(["run", "place.luau"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
