#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use pristine::{
    compile,
    verify::{verify, Contract, Outcome},
    EmitTarget,
};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[test]
fn mutable_places_across_exits() {
    let m = compile(include_str!("fixtures/inout.pr")).unwrap();
    m.run_tests().unwrap();
    assert_eq!(
        m.run("panic_after", &[pristine::Value::Int(0)])
            .unwrap_err()
            .code,
        "R0002"
    );
    assert!(matches!(
        verify(&m, "inc", Contract::default()),
        Outcome::Unknown(_)
    ));
    let (tests, copies) = m.emit_with_copy_report(EmitTarget::Tests, None).unwrap();
    assert!(copies
        .iter()
        .any(|entry| entry.contains("clone frozen records")));
    assert!(copies.iter().any(|entry| entry.contains("inout accessor")));
    let exports = m.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("inout-tests", &tests);
    luau_analyze::check("inout-api", &exports);
    let driver = format!(
        r#"
local luau=require('@lune/luau')
for level=0,2 do
    local config={{optimizationLevel=level}}
    luau.load(luau.compile([==[{tests}]==], config))()
    local m=luau.load(luau.compile([==[{exports}]==], config))()
    for _, read in {{m.read_int, m.read_optional}} do
        local gets, sets = 0, 0
        local result = read({{get=function()
            gets += 1
            if gets > 1 then return 'unvalidated second read' end
            return -1/math.huge
        end, set=function() sets += 1 end}})
        assert(gets == 1 and sets == 0 and 1/result == math.huge)
        local ok, err=pcall(read, {{get=function() return 0.5 end, set=function() sets+=1 end}})
        assert(not ok and string.find(tostring(err), 'E0301', 1, true) and sets == 0)
    end
    local reads, writes = 0, 0
    assert(m.write_and_read({{get=function() reads+=1; return 6 end,
        set=function(value) assert(value == 7); writes+=1 end}}) == 7)
    assert(reads == 1 and writes == 1)
    local n=0
    local slot={{get=function() return n end, set=function(x) n=x end}}
    local ok, err=pcall(m.panic_after, slot)
    assert(not ok and string.find(tostring(err), 'R0002', 1, true) and n==1)
    assert(m.fail_after(slot)==false and n==2)
    local record=m.initial()
    local cell={{get=function() return record end, set=function(x) record=x end}}
    m.reset_count(cell)
    local unique=record
    assert(m.bump(cell)==1 and rawequal(record, unique))
    local old=m.retain_count(cell)
    assert(table.isfrozen(old))
    assert(m.bump(cell)==2 and old.f_n==1 and not rawequal(old,record))
end
"#
    );
    let mut child =
        Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
            .args(["run", "-"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(driver.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
