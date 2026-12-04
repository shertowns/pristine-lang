use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

const SLOTS: [(&str, &str, &str); 6] = [
    ("ServerScriptService", "Boot", "boot.server.luau"),
    ("ServerScriptService", "Steering", "server.lua"),
    ("ServerScriptService", "Protocol", "server-protocol.luau"),
    ("ReplicatedFirst", "Boot", "boot.client.lua"),
    ("ReplicatedFirst", "Steering", "client.luau"),
    ("ReplicatedFirst", "Protocol", "client-protocol.lua"),
];
const AUTHORED: &str = "-- Authored module\nreturn 42\n";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Fixture {
    tmp: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let f = Self {
            tmp: tempfile::tempdir().unwrap(),
        };
        let example = repo().join("examples/dive-steering");
        for project in ["server", "client", "protocol"] {
            let from = example.join(project);
            fs::create_dir_all(f.path(project).join("src")).unwrap();
            for file in ["pristine.toml", "src/lib.pr", "pristine.lock"] {
                if from.join(file).exists() {
                    fs::copy(from.join(file), f.path(project).join(file)).unwrap();
                }
            }
        }
        let inline = fs::read(example.join("dive.project.json")).unwrap();
        fs::write(f.path("inline.project.json"), &inline).unwrap();
        let mut layout: Value = serde_json::from_slice(&inline).unwrap();
        layout["emitLegacyScripts"] = json!(true);
        for (service, name, file) in SLOTS {
            let node = &mut layout["tree"][service][name];
            let marker = node["$properties"]["Source"].as_str().unwrap();
            fs::write(f.path(file), format!("{marker}\n")).unwrap();
            *node = json!({"$path": file});
        }
        layout["tree"]["ReplicatedStorage"]["Authored"] = json!({"$path": "authored.luau"});
        fs::write(f.path("authored.luau"), AUTHORED).unwrap();
        fs::write(f.path("notes.txt"), "keep me\n").unwrap();
        fs::write(f.path("live.project.json"), layout.to_string()).unwrap();
        f
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn cli(&self, action: &str, layout: &str, extra: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(self.tmp.path())
            .args([action, "server", "--client", "client", "--rojo", layout])
            .args(extra)
            .output()
            .unwrap()
    }

    fn emit(&self) -> Output {
        self.cli("emit-tree", "live.project.json", &[])
    }

    fn sources(&self) -> Vec<String> {
        SLOTS
            .iter()
            .map(|s| fs::read_to_string(self.path(s.2)).unwrap())
            .collect()
    }

    fn edit_project(&self) {
        let file = self.path("server/src/lib.pr");
        let before = fs::read_to_string(&file).unwrap();
        let after = before.replace("sample.x > 32", "sample.x > 31");
        assert_ne!(before, after);
        fs::write(file, after).unwrap();
    }
}

fn passed(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn item<'a>(parent: roxmltree::Node<'a, 'a>, name: &str) -> roxmltree::Node<'a, 'a> {
    parent
        .children()
        .find(|n| n.has_tag_name("Item") && prop(*n, "Name") == name)
        .unwrap()
}

fn prop<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> &'a str {
    node.children()
        .find(|n| n.has_tag_name("Properties"))
        .unwrap()
        .children()
        .find(|n| n.attribute("name") == Some(name))
        .unwrap()
        .text()
        .unwrap()
}

#[test]
fn linked_sources_are_reproducible_across_checkouts_and_identify_each_realm() {
    let generate = || {
        let f = Fixture::new();
        for (realm, slot) in [("server", "server.lua"), ("client", "client.luau")] {
            let manifest = f.path(&format!("{realm}/pristine.toml"));
            let old = format!("steering-{realm}");
            let text = fs::read_to_string(&manifest).unwrap().replace(&old, "steering");
            fs::write(manifest, text).unwrap();
            let marker = fs::read_to_string(f.path(slot)).unwrap().replace(&old, "steering");
            fs::write(f.path(slot), marker).unwrap();
            let src = f.path(&format!("{realm}/src/lib.pr"));
            let text = fs::read_to_string(&src).unwrap() + "\npub fn probe() { assert false }";
            fs::write(src, text).unwrap();
        }
        passed(f.emit());
        let sources = f.sources();
        for (index, realm) in [(1, "server"), (4, "client")] {
            assert!(sources[index].contains(&format!("assertion failed at {realm}/steering/src/lib.pr:")));
        }
        assert!(sources.iter().all(|s| !s.contains(f.tmp.path().to_str().unwrap())));
        sources
    };
    assert_eq!(generate(), generate());
}

#[test]
fn live_files_link_rebuild_and_regenerate() {
    let f = Fixture::new();
    let layout = fs::read(f.path("live.project.json")).unwrap();
    passed(f.cli("build", "inline.project.json", &["-o", "reference.rbxlx"]));
    passed(f.emit());
    let sources = f.sources();
    passed(f.cli("build", "live.project.json", &["-o", "rebuilt.rbxlx"]));
    passed(
        Command::new(std::env::var_os("PRISTINE_ROJO").unwrap_or_else(|| "rojo".into()))
            .current_dir(f.tmp.path())
            .args(["build", "live.project.json", "-o", "live.rbxlx"])
            .output()
            .unwrap(),
    );
    let xml = fs::read_to_string(f.path("live.rbxlx")).unwrap();
    let reference = fs::read_to_string(f.path("reference.rbxlx")).unwrap();
    let rebuilt = fs::read_to_string(f.path("rebuilt.rbxlx")).unwrap();
    let live = roxmltree::Document::parse(&xml).unwrap();
    let reference = roxmltree::Document::parse(&reference).unwrap();
    let rebuilt = roxmltree::Document::parse(&rebuilt).unwrap();
    let tree = live.root_element();
    for ((service, name, _), source) in SLOTS.iter().zip(&sources) {
        let script = item(item(tree, service), name);
        let expected = item(item(reference.root_element(), service), name);
        assert_eq!(
            prop(item(item(rebuilt.root_element(), service), name), "Source"),
            prop(expected, "Source")
        );
        assert_eq!(script.attribute("class"), expected.attribute("class"));
        assert_eq!(prop(script, "Source"), source);
        let code: String = source
            .split_inclusive('\n')
            .filter(|line| {
                !line.starts_with("-- pristine-generated: ")
                    && !line.starts_with("-- pristine-sha256: ")
            })
            .collect();
        assert_eq!(code, prop(expected, "Source"));
    }
    let storage = item(tree, "ReplicatedStorage");
    for name in ["Trail", "Correction"] {
        assert_eq!(
            item(item(storage, "Remotes"), name).attribute("class"),
            Some("RemoteEvent")
        );
    }
    assert_eq!(prop(item(storage, "Authored"), "Source"), AUTHORED);
    passed(
        Command::new(repo().join("tools/.bin/lune"))
            .arg("run")
            .arg(repo().join("crates/pristine/tests/fixtures/steering/place.luau"))
            .arg(f.path("live.rbxlx"))
            .arg("1")
            .output()
            .unwrap(),
    );

    let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    for (_, _, file) in SLOTS {
        fs::File::options()
            .write(true)
            .open(f.path(file))
            .unwrap()
            .set_modified(stamp)
            .unwrap();
    }
    passed(f.emit());
    assert_eq!(f.sources(), sources);
    for (_, _, file) in SLOTS {
        assert_eq!(
            fs::metadata(f.path(file)).unwrap().modified().unwrap(),
            stamp
        );
    }

    f.edit_project();
    passed(f.emit());
    assert_ne!(
        fs::read_to_string(f.path("server.lua")).unwrap(),
        sources[1]
    );
    passed(f.cli(
        "emit-tree",
        "live.project.json",
        &["--dev-blocked-wait-ms", "321"],
    ));
    assert!(fs::read_to_string(f.path("server.lua"))
        .unwrap()
        .contains("blockedWaitDiagnostic(321 / 1000"));
    assert_eq!(fs::read(f.path("live.project.json")).unwrap(), layout);
    assert_eq!(
        fs::read_to_string(f.path("authored.luau")).unwrap(),
        AUTHORED
    );
    assert_eq!(
        fs::read_to_string(f.path("notes.txt")).unwrap(),
        "keep me\n"
    );
}

#[test]
fn invalid_slot_leaves_every_live_file_intact() {
    let f = Fixture::new();
    let client = f.path("client.luau");
    let original = fs::read(&client).unwrap();
    fs::write(&client, "-- pristine:module server/steering-client\n").unwrap();
    let before = f.sources();
    assert!(!f.emit().status.success());
    assert_eq!(f.sources(), before);

    fs::write(&client, original).unwrap();
    passed(f.emit());
    f.edit_project();
    let mut changed = fs::read_to_string(&client).unwrap();
    changed.push_str("\nreturn (\n");
    fs::write(client, changed).unwrap();
    let before = f.sources();
    assert!(!f.emit().status.success());
    assert_eq!(f.sources(), before);
}

#[test]
fn inline_slots_support_offline_build_only() {
    let f = Fixture::new();
    passed(f.cli("build", "inline.project.json", &["-o", "offline.rbxlx"]));
    let before = fs::read(f.path("inline.project.json")).unwrap();
    assert!(!f
        .cli("emit-tree", "inline.project.json", &[])
        .status
        .success());
    assert_eq!(fs::read(f.path("inline.project.json")).unwrap(), before);
}

#[test]
fn overridden_file_source_rolls_back_the_batch() {
    for in_metadata in [false, true] {
        let f = Fixture::new();
        let marker = fs::read_to_string(f.path("server.lua")).unwrap();
        if in_metadata {
            fs::write(
                f.path("server.meta.json"),
                json!({"properties":{"Source":marker}}).to_string(),
            )
            .unwrap();
        } else {
            let project = f.path("live.project.json");
            let mut layout: Value = serde_json::from_slice(&fs::read(&project).unwrap()).unwrap();
            layout["tree"]["ServerScriptService"]["Steering"]["$properties"] =
                json!({"Source": marker});
            fs::write(project, layout.to_string()).unwrap();
        }
        let before = f.sources();
        let result = f.emit();
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("Source override"),
            "{result:?}"
        );
        assert_eq!(f.sources(), before);
    }
}
