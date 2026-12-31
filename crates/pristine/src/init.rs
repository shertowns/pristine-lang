//! Scaffold new single-crate or two-realm Pristine projects for Roblox.
use std::fs;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    Shared,
    Server,
    Client,
    Dual,
}

impl Template {
    pub fn parse(name: &str) -> std::result::Result<Self, String> {
        match name {
            "shared" => Ok(Self::Shared),
            "server" => Ok(Self::Server),
            "client" => Ok(Self::Client),
            "dual" => Ok(Self::Dual),
            other => Err(format!(
                "unknown realm template {other:?} (expected shared, server, client, or dual)"
            )),
        }
    }
}

fn sanitize_crate_name(dir: &Path) -> String {
    let raw = dir.file_name().and_then(|s| s.to_str()).unwrap_or("app");
    let mut name = String::new();
    for ch in raw.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() || lower == '-' || lower == '_' {
            name.push(lower);
        } else if !name.ends_with('-') && !name.is_empty() {
            name.push('-');
        }
    }
    while name.ends_with('-') || name.ends_with('_') {
        name.pop();
    }
    if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        format!("app-{name}").trim_end_matches('-').to_owned()
    } else {
        name
    }
}

fn write_fresh(path: &Path, content: &str) -> std::result::Result<(), String> {
    if path.exists() {
        return Err(format!(
            "refusing to overwrite existing file {}",
            path.display()
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(path, content).map_err(|e| format!("{}: {e}", path.display()))
}

/// Create a ready-to-compile Pristine project at `dir`.
pub fn scaffold(dir: &Path, template: Template) -> std::result::Result<Vec<String>, String> {
    let base_name = sanitize_crate_name(dir);
    let mut created = Vec::new();
    match template {
        Template::Shared | Template::Server | Template::Client => {
            let (realm, caps, lib) = match template {
                Template::Shared => (
                    "shared",
                    r#"["fails"]"#,
                    r#"pub record Counter { value: int }

pub fn increment(c: Counter, delta: int) -> Counter
    requires delta >= 0 && c.value >= 0 && delta <= 9007199254740991 - c.value
    ensures result.value >= c.value
{
    Counter { value: c.value + delta }
}

test "increment counter" {
    let c = increment(Counter { value: 1 }, 2)
    assert c.value == 3
}
"#,
                ),
                Template::Server => (
                    "server",
                    r#"["fails", "reads", "writes", "yields", "datastore"]"#,
                    r#"record PlayerData { coins: int }

pub fn save_coins(key: string, coins: int) -> Result<(), string> uses yields, io(datastore) {
    let encoded = json_encode(PlayerData { coins })
    Engine.datastoreSet("Players", key, encoded)
}

pub fn load_coins(key: string) -> Result<int, string> uses yields, io(datastore) {
    let raw = try Engine.datastoreGet("Players", key)
    match raw {
        Some(text) => match json_decode<PlayerData>(text) {
            Ok(data) => Ok(data.coins),
            Err(why) => Err(why),
        },
        None => Ok(0),
    }
}

test "datastore round trip" {
    assert match save_coins("p1", 50) { Ok(_) => true, Err(_) => false }
    assert match load_coins("p1") { Ok(n) => n == 50, Err(_) => false }
}
"#,
                ),
                Template::Client => (
                    "client",
                    r#"["fails", "reads", "writes"]"#,
                    r#"pub fn format_label(score: int) -> string {
    concat("Score: ", int_text(score))
}

test "format label" {
    assert format_label(10) == "Score: 10"
}
"#,
                ),
                Template::Dual => unreachable!(),
            };
            let toml = format!(
                "[crate]\nname = \"{base_name}\"\nversion = \"0.1.0\"\nrealm = \"{realm}\"\ncapabilities = {caps}\n"
            );
            let toml_path = dir.join("pristine.toml");
            let lib_path = dir.join("src/lib.pr");
            write_fresh(&toml_path, &toml)?;
            write_fresh(&lib_path, lib)?;
            created.push(toml_path.display().to_string());
            created.push(lib_path.display().to_string());
        }
        Template::Dual => {
            let shared_name = format!("{base_name}-shared");
            let server_name = format!("{base_name}-server");
            let client_name = format!("{base_name}-client");

            let files = [
                (
                    dir.join("shared/pristine.toml"),
                    format!(
                        "[crate]\nname = \"{shared_name}\"\nversion = \"0.1.0\"\nrealm = \"shared\"\ncapabilities = [\"fails\", \"remotes\"]\n"
                    ),
                ),
                (
                    dir.join("shared/src/lib.pr"),
                    r#"pub remote Ping {
    request: { seq: int },
    limits: { depth: 4, elements: 16, bytes: 256, rate: 10 per 1 s },
}

pub fn next_seq(seq: int) -> int
    requires seq >= 0 && seq < 9007199254740991
    ensures result == seq + 1
{
    seq + 1
}

test "next_seq increments" {
    assert next_seq(4) == 5
}
"#
                    .to_owned(),
                ),
                (
                    dir.join("server/pristine.toml"),
                    format!(
                        "[crate]\nname = \"{server_name}\"\nversion = \"0.1.0\"\nrealm = \"server\"\ncapabilities = [\"fails\", \"reads\", \"writes\", \"remotes\"]\n\n[dependencies]\nshared = {{ path = \"../shared\" }}\n"
                    ),
                ),
                (
                    dir.join("server/src/lib.pr"),
                    r#"use shared::Ping;
use shared::next_seq;

fn on_ping(player: Player, msg: Ping.Request) uses reads, writes in no_yield {
    let _ = Engine.userId(player)
    if msg.seq >= 0 && msg.seq < 9007199254740991 {
        let _ = next_seq(msg.seq)
    }
}

fn init(app: AppScope) uses reads, writes, io(remotes) {
    let listener = Ping.onServer(on_ping)
    app.own(listener)
}

test "server uses shared helper" {
    assert next_seq(9) == 10
}
"#
                    .to_owned(),
                ),
                (
                    dir.join("client/pristine.toml"),
                    format!(
                        "[crate]\nname = \"{client_name}\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"fails\", \"reads\", \"writes\", \"remotes\"]\n\n[dependencies]\nshared = {{ path = \"../shared\" }}\n"
                    ),
                ),
                (
                    dir.join("client/src/lib.pr"),
                    r#"use shared::Ping;
use shared::next_seq;

pub fn send_ping(seq: int) uses writes, io(remotes) in no_yield {
    if seq >= 0 && seq < 9007199254740991 {
        Ping.send(Ping.Request { seq: next_seq(seq) })
    }
}

test "client uses shared helper" {
    assert next_seq(1) == 2
}
"#
                    .to_owned(),
                ),
                (
                    dir.join("default.project.json"),
                    format!(
                        r#"{{
  "name": "{base_name}",
  "tree": {{
    "$className": "DataModel",
    "Workspace": {{
      "$className": "Workspace",
      "$properties": {{ "UseNewLuauTypeSolver": "Enabled" }}
    }},
    "ReplicatedStorage": {{
      "$className": "ReplicatedStorage",
      "Shared": {{
        "$className": "ModuleScript",
        "$properties": {{ "Source": "-- pristine:module server/{shared_name}" }}
      }},
      "Remotes": {{
        "$className": "Folder",
        "Ping": {{ "$className": "RemoteEvent" }}
      }}
    }},
    "ServerScriptService": {{
      "$className": "ServerScriptService",
      "Server": {{
        "$className": "ModuleScript",
        "$properties": {{ "Source": "-- pristine:module server/{server_name}" }}
      }},
      "ServerBootstrap": {{
        "$className": "Script",
        "$properties": {{ "Source": "-- pristine:bootstrap server" }}
      }}
    }},
    "ReplicatedFirst": {{
      "$className": "ReplicatedFirst",
      "SharedClient": {{
        "$className": "ModuleScript",
        "$properties": {{ "Source": "-- pristine:module client/{shared_name}" }}
      }},
      "Client": {{
        "$className": "ModuleScript",
        "$properties": {{ "Source": "-- pristine:module client/{client_name}" }}
      }},
      "ClientBootstrap": {{
        "$className": "LocalScript",
        "$properties": {{ "Source": "-- pristine:bootstrap client" }}
      }}
    }}
  }}
}}
"#
                    ),
                ),
            ];
            for (path, content) in files {
                write_fresh(&path, &content)?;
                created.push(path.display().to_string());
            }
        }
    }
    Ok(created)
}
