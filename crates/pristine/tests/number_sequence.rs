#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, spatial::SpatialValue, EmitTarget, Value};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = r#"
    pub fn point(t: number, v: number, e: number) -> NumberSequenceKeypoint {
        Engine.numberKeypoint(t, v, e)
    }
    pub fn sequence(points: Array<NumberSequenceKeypoint>) -> NumberSequence {
        Engine.numberSequence(points)
    }
    record Config { mid: NumberSequenceKeypoint, size: NumberSequence }
    fn defaults() -> Config {
        let mid = point(0.3, 1, 0.25)
        Config { mid: mid, size: sequence([point(0, 0.6, 0), mid, point(1, 1.2, 0)]) }
    }
    pub factory build = defaults;
"#;

#[test]
fn reference_validates_rounded_keypoints_and_sequences() {
    let module = compile(SOURCE).unwrap();
    let point = |t, v, e| module.run("point", &[t, v, e].map(Value::Number));
    let sequence = |times: &[f64]| {
        let points = times.iter().map(|t| point(*t, -1., 2.).unwrap()).collect();
        module.run("sequence", &[Value::Array(points)])
    };
    assert_eq!(
        point(0.3, 1.2, 0.25).unwrap(),
        Value::Spatial(SpatialValue::NumberSequenceKeypoint([0.3, 1.2, 0.25]))
    );
    for [t, v, e] in [
        [-0.1, 1., 0.],
        [1.01, 1., 0.],
        [0., 1e100, 0.],
        [0., 1., -0.5],
        [0., 1., 1e100],
    ] {
        assert_eq!(
            point(t, v, e).unwrap_err().message,
            "invalid NumberSequenceKeypoint components"
        );
    }
    for (times, why) in [
        (vec![0.], "requires 2..20"),
        (vec![0.; 21], "requires 2..20"),
        (vec![0.1, 1.], "start at 0"),
        (vec![0., 0.9], "end at 1"),
        (vec![0., 0.6, 0.5, 1.], "nondecreasing"),
    ] {
        let err = sequence(&times).unwrap_err();
        assert_eq!(err.code, "R0001");
        assert!(err.message.contains(why), "{}", err.message);
    }
    assert!(sequence(&[0., 0.500000001, 0.5, 0.999999999]).is_ok());
    let mut times = [0.; 20];
    times[19] = 1.;
    assert!(sequence(&times).is_ok());
    assert!(compile("fn bad() -> NumberSequence { Engine.numberSequence([1]) }").is_err());
}

#[test]
fn native_sequence_fields_and_errors_match() {
    let module = compile(SOURCE).unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("number_sequence", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("api.luau"), code).unwrap();
    fs::write(dir.path().join("test.luau"), r#"
        local rbx = require("@lune/roblox")
        local api = require("@lune/luau").load(require("@lune/fs").readFile("api.luau"), {
            environment = {NumberSequence = rbx.NumberSequence, NumberSequenceKeypoint = rbx.NumberSequenceKeypoint},
            injectGlobals = true
        })()
        local k = rbx.NumberSequenceKeypoint.new
        local expected = rbx.NumberSequence.new({k(0,.6,0), k(.3,1,.25), k(1,1.2,0)})
        local config = api.build()
        assert(typeof(config.size) == "NumberSequence" and #config.size.Keypoints == 3)
        assert(typeof(config.mid) == "NumberSequenceKeypoint")
        local function same(a, b)
            assert(a.Time == b.Time and a.Value == b.Value and a.Envelope == b.Envelope)
        end
        same(config.mid, expected.Keypoints[2])
        for i, p in config.size.Keypoints do same(p, expected.Keypoints[i]) end
        local function fails(why, fn, ...)
            local ok, err = pcall(fn, ...)
            assert(not ok and string.find(tostring(err), "R0001: "..why, 1, true), tostring(err))
        end
        for _, p in {{-.1,1,0},{1.01,1,0},{0,1e100,0},{0,1,-.5},{0,1,1e100}} do
            fails("invalid NumberSequenceKeypoint components", api.point, table.unpack(p))
        end
        local function seq(times)
            local p = {}
            for i,t in times do p[i] = api.point(t,-1,2) end
            return api.sequence(p)
        end
        fails("NumberSequence requires 2..20 keypoints", seq, {})
        fails("NumberSequence requires 2..20 keypoints", seq, table.create(21, 0))
        fails("NumberSequence must start at 0 and end at 1", seq, {.1,1})
        fails("NumberSequence must start at 0 and end at 1", seq, {0,.9})
        fails("NumberSequence times must be nondecreasing", seq, {0,.6,.5,1})
        seq({0,.500000001,.5,.999999999})
    "#).unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .current_dir(dir.path())
        .args(["run", "test.luau"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
