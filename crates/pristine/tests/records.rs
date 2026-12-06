#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use pristine::{compile, EmitTarget, ModelInstance, Value};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("fixtures/records/sessions.pr");

#[test]
fn session_owners_and_player_keys() {
    let m = compile(SOURCE).unwrap();
    let first = Value::Engine(ModelInstance::player("same", 123));
    let second = Value::Engine(ModelInstance::player("same", 123));
    assert_eq!(
        m.run("sessions", &[first.clone(), second, first]).unwrap(),
        Value::Unit
    );
    assert_eq!(m.run("unwind", &[]).unwrap_err().code, "R0002");
    m.run("bounded", &[]).unwrap();
    let failure = m.run("reverse_order", &[]).unwrap_err();
    assert_eq!(failure.span.start, SOURCE.find("301 == 302").unwrap());
    let last = &failure.attached[0];
    assert_eq!(last.span.start, SOURCE.find("201 == 202").unwrap());
    assert_eq!(
        last.attached[0].span.start,
        SOURCE.find("101 == 102").unwrap()
    );
    for name in ["First", "Last"] {
        let count = m.resource_counts()[&format!("__release_{name}")];
        assert_eq!((count.acquired, count.released), (1, 1));
    }
    let lease = m.resource_counts()["__release_Lease"];
    assert_eq!((lease.acquired, lease.released), (8, 8));
    let record = m.run("begin", &[Value::Int(7)]).unwrap();
    assert_eq!(
        m.run("finish", std::slice::from_ref(&record)).unwrap(),
        Value::Int(7)
    );
    assert!(m.run("finish", &[record]).is_err());
}

#[test]
fn generated_session_cleanup() {
    let m = compile(SOURCE).unwrap();
    let code = m.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("sessions", &code);
    luau_analyze::check("tasks", pristine::tasks::LUAU);
    let driver = format!(
        r#"
local luau=require('@lune/luau')
for level=0,2 do
    local config={{optimizationLevel=level}}
    local tasks=luau.load(luau.compile([==[{}]==],config))()
    local acquired,released=0,0
    local raw1,raw2={{ClassName="Player",UserId=7}},{{ClassName="Player",UserId=7}}
    local env={{typeof=function(v) return if v==raw1 or v==raw2 then "Instance" else typeof(v) end}}
    local module=luau.load(luau.compile([==[{}]==],config),{{environment=env,injectGlobals=true}})()
    module['$setTaskHost'](tasks.host(function() error('unexpected task') end,function(_, phase)
        if phase=='released' then released+=1 else acquired+=1 end
    end))
    local wrap=module['$engineHandle']
    module.sessions(wrap(raw1),wrap(raw2),wrap(raw1))
    module.bounded()
    assert(module.finish(module.begin(7))==7)
    assert(not pcall(module.unwind))
    assert(acquired==9 and released==9)
    local ok,reason=pcall(module.reverse_order)
    assert(not ok and string.match(reason.cause,'byte {}$'))
    assert(string.match(reason.attached[1].cause,'byte {}$'))
    assert(string.match(reason.attached[1].attached[1].cause,'byte {}$'))
    assert(acquired==11 and released==11)
end
"#,
        pristine::tasks::LUAU,
        code,
        SOURCE.find("301 == 302").unwrap(),
        SOURCE.find("201 == 202").unwrap(),
        SOURCE.find("101 == 102").unwrap()
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test.luau");
    fs::write(&file, driver).unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .arg("run")
        .arg(file)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn owning_map_transfers_between_package_module_scripts() {
    use pristine::project;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/resources");
    for relative in [
        "pristine.toml",
        "closer/pristine.toml",
        "resources.project.json",
    ] {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(fixture.join(relative), path).unwrap();
    }
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("closer/src")).unwrap();
    fs::write(
        root.join("closer/src/lib.pr"),
        format!(
            "{}\npub type Handle = Session\n",
            SOURCE.split("fn consume(").next().unwrap()
        ),
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        r#"
use closer::begin;
use closer::finish;
use closer::Handle;
pub fn roundtrip() uses writes, yields {
    var map: Map<int,Handle> = Map.new()
    match map.insert(10,begin(27)) { Some(v) => { let n = finish(v); assert false }, None => {} };
    for (key, session) in map.drain() {
        let n = finish(session)
        assert n == 27
        assert key == 10
    }
}
"#,
    )
    .unwrap();
    let m = project::compile_input(root).unwrap_or_else(|e| match e {
        project::InputError::Source(d) => panic!("{d:?}"),
        _ => panic!("package load failed"),
    });
    m.run("roundtrip", &[]).unwrap();
    let count = m.resource_counts()["0___release_Lease"];
    assert_eq!((count.acquired, count.released), (1, 1));
    let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(root)
        .args([
            "build",
            ".",
            "--rojo",
            "resources.project.json",
            "-o",
            "resource.rbxlx",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    fs::write(root.join("driver.luau"),r#"
local fs=require('@lune/fs')
local luau=require('@lune/luau')
local tree=require('@lune/roblox').deserializePlace(fs.readFile('resource.rbxlx'))
local service=tree.ServerScriptService
for level=0,2 do
    local game={}
    function game:GetService(_) return {WaitForChild=function(_,name) return service[name] end} end
    function game:BindToClose(_) end
    local env={game=game,task=require('@lune/task')}
    local function load(inst)
        return luau.load(luau.compile(inst.Source,{optimizationLevel=level}),{environment=env,injectGlobals=true})()
    end
    env.require=function(inst) assert(inst==service.Closer); return load(inst) end
    load(service.Owner).roundtrip()
end
"#).unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .current_dir(root)
        .args(["run", "driver.luau"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
