mod support;
use pristine::{
    compile,
    explore::{Limits, Mode, Report, Verdict},
    Module,
};

const DUPLICATE: &str = include_str!("fixtures/explore/duplicate.pr");
const COUNTER: &str = r#"
fn start()->int { 0 }
fn choices(s:int)->Array<int> { [1,2,0] }
fn apply(s:int,a:int)->int { if a==0 { 0 } else { if s < 3 { s+1 } else { s } } }
fn valid(s:int)->bool { s<=3 }
model "counter" { initial:start, actions:choices, step:apply, invariant:valid }
"#;
fn checked(source: &str) -> Module {
    compile(source).unwrap_or_else(|d| panic!("{d:?}\n{source}"))
}
fn explore(m: &Module, name: &str, mode: Mode<'_>) -> Report {
    m.explore(name, mode, Limits::default()).unwrap()
}

#[test]
fn guide_wallet_exhausts_both_states_and_replays_a_lost_reply() {
    let source = include_str!("../../../docs/models.md")
        .split_once("```pristine\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    let model = checked(source);
    let report = explore(&model, "one grant", Mode::BreadthFirst);
    assert_eq!(report.verdict, Verdict::ExhaustivePass);
    assert_eq!((report.stats.states, report.stats.transitions), (2, 3));
    let trace = explore(&model, "one grant", Mode::Trace(&[0, 0, 1]));
    assert_eq!(trace.verdict, Verdict::TracePass);
    assert_eq!(
        trace.trace.unwrap().actions,
        ["Action.Purchase", "Action.LoseReply", "Action.Retry"]
    );
}

#[test]
fn shortest_counterexample_and_seeded_reduction_reproduce_from_reset() {
    let m = checked(DUPLICATE);
    let name = "lost confirmation";
    assert_eq!(m.model_names().collect::<Vec<_>>(), [name]);
    let found = explore(&m, name, Mode::BreadthFirst);
    assert_eq!(found.verdict, Verdict::Counterexample);
    let trace = found.trace.unwrap();
    assert_eq!(trace.choices, [0, 1, 1]);
    assert_eq!(trace.actions, ["Event.Save", "Event.Retry", "Event.Retry"]);
    assert_eq!(found.failure.unwrap().id, "duplicate");
    let mut shortened = false;
    for seed in 0..8 {
        let sample = explore(&m, name, Mode::Sample { seed, runs: 10 });
        let reduced = sample.reduction.as_ref().unwrap();
        assert_eq!(sample.verdict, Verdict::Counterexample);
        assert_eq!(sample.trace.unwrap().choices, trace.choices);
        shortened |= reduced.original.len() > 3;
        assert!(!reduced.limited);
        let replay = explore(&m, name, Mode::Trace(&reduced.original));
        assert_eq!(replay.trace.unwrap().choices, reduced.original);
        assert_eq!(replay.failure.unwrap().id, "duplicate");
    }
    assert!(shortened);
    for invalid in [&[0, 2][..], &[0, 1, 1, 0]] {
        assert_eq!(
            explore(&m, name, Mode::Trace(invalid)).verdict,
            Verdict::InvalidTrace
        );
    }
    assert_eq!(
        explore(&m, name, Mode::Trace(&[0, 1])).verdict,
        Verdict::TracePass
    );
}

#[test]
fn exact_bounds_are_inclusive_and_never_report_an_incomplete_search_as_exhaustive() {
    let m = checked(COUNTER);
    let limits = Limits {
        max_depth: 4,
        max_states: 4,
        max_transitions: 12,
    };
    let run = |limits| m.explore("counter", Mode::BreadthFirst, limits).unwrap();
    let result = run(limits);
    assert_eq!(result.verdict, Verdict::ExhaustivePass);
    assert_eq!(
        (
            result.stats.states,
            result.stats.depth,
            result.stats.transitions
        ),
        (4, 4, 12)
    );
    for (limits, reason) in [
        (
            Limits {
                max_depth: 3,
                ..limits
            },
            "max_depth",
        ),
        (
            Limits {
                max_depth: 0,
                ..limits
            },
            "max_depth",
        ),
        (
            Limits {
                max_states: 3,
                ..limits
            },
            "max_states",
        ),
        (
            Limits {
                max_transitions: 11,
                ..limits
            },
            "max_transitions",
        ),
    ] {
        let r = run(limits);
        assert_eq!(r.verdict, Verdict::BoundedPass);
        assert_eq!(r.reason.unwrap(), reason);
    }
    let sample = explore(&m, "counter", Mode::Sample { seed: 55, runs: 4 });
    assert_eq!(sample.verdict, Verdict::SampledPass);
    assert_eq!((sample.stats.runs, sample.stats.transitions), (4, 256));
    let m = checked(&COUNTER.replace("[1,2,0]", "if s==3 { [] } else { [1] }"));
    let terminal = m
        .explore(
            "counter",
            Mode::BreadthFirst,
            Limits {
                max_depth: 3,
                ..limits
            },
        )
        .unwrap();
    assert_eq!(terminal.verdict, Verdict::ExhaustivePass);
}

#[test]
fn model_signatures_are_checked_even_without_running_exploration() {
    let declaration = COUNTER
        .lines()
        .find(|line| line.starts_with("model "))
        .unwrap();
    for invalid in [
        format!("{COUNTER}\n{declaration}"),
        COUNTER.replace("initial:start", "initial:start,initial:start"),
        COUNTER.replace("initial:start,", ""),
        COUNTER.replace("initial:start", "initial:missing"),
        COUNTER.replace("step:apply", "unexpected:apply"),
        COUNTER.replace("step:apply", "step:valid"),
        COUNTER.replace("invariant:valid", "invariant:choices"),
        COUNTER.replace("start()->int { 0 }", "start()->int uses reads { 0 }"),
        COUNTER.replace(
            "start()->int { 0 }",
            "start()->atom<int> uses writes { atom(0) }",
        ),
        COUNTER.replace(
            "start()->int { 0 }",
            "start()->int { let root=Scope.new() dispose(root) 0 }",
        ),
        COUNTER.replace(
            "choices(s:int)->Array<int> { [1,2,0] }",
            "choices(s:int)->Array<atom<int>> { [] }",
        ),
        COUNTER.replace(
            "choices(s:int)->Array<int> { [1,2,0] }",
            "choices(s:int)->Array<fn(int)->int> { [] }",
        ),
        COUNTER.replace("apply(s:int", "apply(s:inout int"),
        COUNTER.replace("apply(s:int", "apply<T>(s:int"),
        COUNTER.replace("\"counter\"", "\"\""),
    ] {
        assert!(compile(&invalid).is_err(), "accepted {invalid}");
    }
}

#[test]
fn state_identity_is_structural_sorted_and_tagged() {
    let source = r#"
record State { bag:Set<string>, ids:Map<string,int>, slot:Option<Option<int>> }
fn start()->State { State{bag:Set.new(),ids:Map.new(),slot:None} }
fn actions(s:State)->Array<bool> { [true,false] }
fn step(s:State,a:bool)->State {
    var bag=s.bag
    var ids=s.ids
    let name=if a { "a,b" } else { "b" }
    ids.set(name,1)
    bag=bag.insert(name)
    State{bag,ids,slot:if a { Some(None) } else { None }}
}
fn valid(s:State)->bool { s.bag.len()==s.ids.len() }
model "items" { actions:actions, step:step, initial:start, invariant:valid }
"#;
    let m = checked(source);
    let report = explore(&m, "items", Mode::BreadthFirst);
    assert_eq!(report.verdict, Verdict::ExhaustivePass);
    // Empty, only a, only b, and both with two different nested options.
    assert_eq!((report.stats.states, report.stats.transitions), (5, 10));
    let same = |indices: &[usize]| {
        explore(&m, "items", Mode::Trace(indices))
            .trace
            .unwrap()
            .state
            .unwrap()
    };
    assert_eq!(same(&[1, 0]), same(&[0, 1, 0]));
    assert_ne!(same(&[1, 0]), same(&[0, 1]));
    assert_ne!(same(&[0]), same(&[1]));
}

#[test]
fn no_vacuous_coverage_and_no_confusion_between_model_failures_and_work_limits() {
    for actions in [
        "[]",
        "Array.repeat(1,4097)",
        "Array.repeat(1,10000000)",
        "Array.repeat(1,16777217)",
        "Array.repeat(1,9007199254740991)",
        r#"let part=str_join(Array.repeat("abcdefghij",12000),"") let _=str_split(part,""); [1]"#,
        r#"let part=str_join(Array.repeat("xyxy",16000),"") let _=str_split(part,"x"); [1]"#,
        r#"let part=str_join(Array.repeat("abcdefghij",12000),"") let _=str_join(Array.repeat(part,10),part); [1]"#,
        "for _i in range(0,9007199254740991) {} [1]",
    ] {
        let m = checked(&COUNTER.replace("[1,2,0]", actions));
        let report = explore(&m, "counter", Mode::BreadthFirst);
        assert_eq!(report.verdict, Verdict::Incomplete, "{actions}: {report:?}");
        assert!(report.failure.is_none() && report.trace.is_none());
        assert_eq!(m.run("start", &[]).unwrap(), pristine::Value::Int(0));
    }
    let m = checked(&COUNTER.replace("[1,2,0]", "assert s<2; [1]"));
    let r = explore(&m, "counter", Mode::BreadthFirst);
    assert_eq!(r.verdict, Verdict::Counterexample);
    assert_eq!(r.failure.unwrap().phase, "actions");
    assert_eq!(r.trace.unwrap().choices, [0, 0]);
    let m = checked(&COUNTER.replace("s<=3", "false"));
    for mode in [
        Mode::BreadthFirst,
        Mode::Sample { seed: 1, runs: 1 },
        Mode::Trace(&[]),
    ] {
        assert_eq!(explore(&m, "counter", mode).stats.states, 1);
    }
    let r = explore(&m, "counter", Mode::BreadthFirst);
    assert_eq!(r.verdict, Verdict::Counterexample);
    assert!(r.trace.unwrap().choices.is_empty());
    assert_eq!(
        explore(&m, "counter", Mode::Trace(&[0])).verdict,
        Verdict::InvalidTrace
    );
}

#[test]
fn lowering_a_choice_can_make_the_same_failure_happen_sooner() {
    let source = r#"
fn start()->int { 0 }
fn choices(s:int)->Array<int> { [0,1,2,3,4,5,6,7,8,9] }
fn apply(s:int,a:int)->int {
    if (s==0 && a==0) || (s>=3 && a==9) { return -1 }
    s+1
}
fn valid(s:int)->Result<(),string> {
    if s<0 { return Err("bad") }
    Ok(())
}
model "counter" { initial:start,actions:choices,step:apply,invariant:valid }
"#;
    let m = checked(source);
    let sample = explore(&m, "counter", Mode::Sample { seed: 1, runs: 1 });
    let reduction = sample.reduction.unwrap();
    assert!(reduction.original.len() > 3 && !reduction.limited);
    assert_eq!(sample.failure.unwrap().id, "bad");
    assert_eq!(sample.trace.unwrap().choices, [0]);
    // User traces still have to stop on the exact failing step.
    assert_eq!(
        explore(&m, "counter", Mode::Trace(&[0, 1])).verdict,
        Verdict::InvalidTrace
    );
}

#[test]
fn shrink_rejects_an_earlier_different_assertion_or_invariant() {
    let source = r#"
fn start()->int { 0 }
fn choices(s:int)->Array<int> { [0,1,2,3] }
fn apply(s:int,a:int)->int {
    if a==0 { assert false }
    if a==1 { return -1 }
    if a==2 { assert s<2 }
    s+1
}
fn valid(s:int)->Result<(),string> {
    if s<0 { return Err("unrelated") }
    if s>=3 { return Err("late") }
    Ok(())
}
model "counter" { initial:start,actions:choices,step:apply,invariant:valid }
"#;
    let m = checked(source);
    let mut seen = (false, false);
    for seed in 0..256 {
        let sample = explore(&m, "counter", Mode::Sample { seed, runs: 1 });
        let original = sample.reduction.unwrap().original;
        let reference = explore(&m, "counter", Mode::Trace(&original))
            .failure
            .unwrap();
        let failure = sample.failure.unwrap();
        assert_eq!(
            (&reference.id, reference.diagnostic.span),
            (&failure.id, failure.diagnostic.span)
        );
        if original.len() >= 3 && original[2] == 2 {
            seen.0 = true
        }
        if reference.id == "late" {
            seen.1 = true
        }
        if seen.0 && seen.1 {
            break;
        }
    }
    assert_eq!(seen, (true, true));
}

use serde_json::{json, Value as Json};
use std::fs;
use std::path::Path;
use std::process::Output;

fn json_report(out: Output, expected: &str) -> Json {
    let r: Json = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"));
    assert_eq!(r["outcome"], expected, "{r}");
    assert_eq!(out.status.success(), expected == "ok", "{r}");
    assert!(out.stderr.is_empty(), "{out:?}");
    r
}
fn command(path: &Path, args: &[&str], outcome: &str) -> Json {
    json_report(
        support::cli("explore", path, &[args, &["--json=v1"]].concat()),
        outcome,
    )
}
fn replay(r: &Json) -> Vec<String> {
    r["result"]["replay"]["argv"]
        .as_array()
        .unwrap()
        .iter()
        .skip(1)
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}
fn run(args: &[String], outcome: &str) -> Json {
    json_report(
        std::process::Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args(args)
            .output()
            .unwrap(),
        outcome,
    )
}

#[test]
fn cli_reports_guard_replay_and_strict_luau_matches_all_optimization_profiles() {
    let path = Path::new("tests/fixtures/explore/optional.pr");
    let m = checked(include_str!("fixtures/explore/optional.pr"));
    for release in [false, true] {
        for level in ["0", "1", "2"] {
            let mut args = vec!["--confirm-lune", "--optimize", level];
            if release {
                args.push("--release")
            }
            let r = command(path, &args, "failed");
            assert_eq!(r["result"]["confirmation"]["status"], "confirmed", "{r}");
            assert_eq!(r["result"]["confirmation"]["code"], "R0002");
            assert_eq!(r["result"]["trace"]["choices"], json!([1, 1, 2]));
            let mut opts = if release {
                pristine::EmitOptions::release()
            } else {
                pristine::EmitOptions::default()
            };
            opts.optimize = Some(level.parse().unwrap());
            let script = m
                .emit_with_options(
                    pristine::EmitTarget::ModelTrace {
                        model: "move",
                        choices: &[0, 1, 1, 2],
                    },
                    opts,
                )
                .unwrap();
            support::luau_analyze::check_clean("model", &script);
        }
    }
    let ok = command(path, &["--trace", "0,0,1,2", "--confirm-lune"], "ok");
    assert_eq!(ok["result"]["confirmation"]["status"], "confirmed");
    let r = command(path, &["--trace", "0,1,1,2", "--confirm-lune"], "failed");
    assert_eq!(r["result"]["confirmation"]["status"], "confirmed");
    assert_eq!(r["result"]["confirmation"]["depth"], 4);
    let release = m
        .emit_with_options(
            pristine::EmitTarget::Module,
            pristine::EmitOptions::release(),
        )
        .unwrap();
    assert!(!release.contains("replay_model") && !release.contains("PRISTINE_MODEL"));
}

#[test]
fn r_engine_confirmations_replay_the_same_model_and_backend() {
    let path = Path::new("tests/fixtures/explore/optional.pr");
    let row = command(path, &["--confirm-r-engine", "--release"], "failed");
    assert_eq!(row["inputs"]["confirm_r_engine"], true);
    assert_eq!(row["inputs"]["confirm_lune"], false);
    let confirmation = &row["result"]["confirmation"];
    assert_eq!(confirmation["status"], "confirmed", "{row}");
    assert_eq!(confirmation["backend"], "r-engine");
    assert_eq!(confirmation["code"], "R0002");
    let mut args = replay(&row);
    assert_eq!(
        run(&args, "failed")["result"]["confirmation"],
        *confirmation
    );
    *args
        .iter_mut()
        .find(|a| *a == "--confirm-r-engine")
        .unwrap() = "--confirm-lune".into();
    let stale = run(&args, "invalid_input");
    assert_eq!(stale["diagnostics"][0]["facts"]["issue"], "stale_replay");

    command(
        path,
        &["--confirm-r-engine", "--confirm-lune"],
        "invalid_input",
    );
    command(
        path,
        &["--confirm-lune", "--confirm-r-engine"],
        "invalid_input",
    );
    let dir = tempfile::tempdir().unwrap();
    let missing = std::process::Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("explore")
        .arg(path)
        .args(["--trace", "0,0,1,2", "--confirm-r-engine", "--json=v1"])
        .env("PRISTINE_R_ENGINE", dir.path().join("missing"))
        .output()
        .unwrap();
    let missing = json_report(missing, "tool_error");
    assert_eq!(missing["diagnostics"][0]["facts"]["tool"], "r-engine");

    let sampled = dir.path().join("sample.pr");
    fs::write(&sampled, DUPLICATE).unwrap();
    let fuzz = json_report(
        support::cli(
            "fuzz",
            &sampled,
            &[
                "--model",
                "lost confirmation",
                "--seed",
                "13",
                "--runs",
                "100",
                "--confirm-r-engine",
                "--json=v1",
            ],
        ),
        "failed",
    );
    let confirmed = run(&replay(&fuzz), "failed");
    assert_eq!(confirmed["result"]["confirmation"]["status"], "confirmed");
    assert_eq!(confirmed["result"]["confirmation"]["backend"], "r-engine");
    assert_eq!(confirmed["result"]["confirmation"]["id"], "duplicate");
}

#[test]
fn machine_readable_fuzz_replay_detects_changed_choices_sources_and_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample game.pr");
    fs::write(&path, DUPLICATE).unwrap();
    let name = "lost confirmation";
    let fuzz = || {
        json_report(
            support::cli(
                "fuzz",
                &path,
                &[
                    "--model",
                    name,
                    "--seed",
                    "13",
                    "--runs",
                    "100",
                    "--confirm-lune",
                    "--release",
                    "--json=v1",
                ],
            ),
            "failed",
        )
    };
    let row = fuzz();
    assert_eq!(row, fuzz());
    assert_eq!(
        row["result"]["reduction"]["original"],
        json!([1, 1, 0, 1, 1])
    );
    let args = replay(&row);
    let repeated = run(&args, "failed");
    assert_eq!(repeated["result"]["trace"], row["result"]["trace"]);
    assert_eq!(repeated["result"]["confirmation"]["id"], "duplicate");
    assert_eq!(repeated["result"]["confirmation"]["status"], "confirmed");
    let stale = |args: &[String]| {
        assert_eq!(
            run(args, "invalid_input")["diagnostics"][0]["facts"]["issue"],
            "stale_replay"
        )
    };
    let mut changed = args.clone();
    *changed.iter_mut().find(|x| *x == "0,1,1").unwrap() = "1,0,1,1".into();
    stale(&changed);
    changed = args.clone();
    changed.retain(|v| v != "--release");
    stale(&changed);
    fs::write(&path, format!("// edited\n{DUPLICATE}")).unwrap();
    stale(&args);
}

#[test]
fn cli_distinguishes_sampling_bounds_invalid_choices_and_exhaustion() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.pr");
    fs::write(&path, COUNTER).unwrap();
    let list = command(&path, &["--list"], "ok");
    assert_eq!(list["result"]["models"], json!(["counter"]));
    assert_eq!(
        command(&path, &[], "ok")["result"]["verdict"],
        "exhaustive_pass"
    );
    let bounded = command(&path, &["--max-depth", "1"], "ok");
    assert_eq!(bounded["result"]["verdict"], "bounded_pass");
    assert_eq!(
        command(
            &path,
            &["--max-depth", "2", "--require-exhaustive"],
            "incomplete"
        )["result"]["reason"],
        "max_depth"
    );
    assert_eq!(
        command(
            &path,
            &["--runs", "4", "--seed", "18446744073709551615"],
            "ok"
        )["result"]["verdict"],
        "sampled_pass"
    );
    assert_eq!(
        command(
            &path,
            &["--runs", "2", "--max-transitions", "1"],
            "incomplete"
        )["result"]["reason"],
        "max_transitions"
    );
    for invalid in [
        &["--trace", "3"][..],
        &["--trace", "0,-1"],
        &["--trace", "1,"],
        &["--trace", "0", "--max-depth", "5"],
        &["--max-depth", "1025"],
        &["--max-states", "0"],
        &["--max-transitions", "0"],
        &["--seed", "8"],
        &["--runs", "0"],
        &["--runs", "1", "--require-exhaustive"],
        &["--max-depth", "5", "--max-depth", "6"],
        &["--release"],
        &["--list", "--release"],
        &["missing"],
    ] {
        command(&path, invalid, "invalid_input");
    }
    fs::write(&path, COUNTER.replace("s<=3", "false")).unwrap();
    let failure = command(&path, &["--confirm-lune"], "failed");
    assert_eq!(failure["result"]["trace"]["choices"], json!([]));
    let replayed = run(&replay(&failure), "failed");
    assert_eq!(replayed["result"]["confirmation"]["status"], "confirmed");
}

#[test]
fn lifted_assertions_survive_source_mapping_and_release_optimization() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lift.pr");
    for expr in [
        "if a==1 { assert s<1; s+a } else { s }",
        "match Some(a) {Some(n)=>{assert s<1; s+n},None=>s}",
        "{ assert s<1; s+a }",
    ] {
        for binding in ["let x=", "var x=", "var x=0; x="] {
            let code = COUNTER.replace(
                "if a==0 { 0 } else { if s < 3 { s+1 } else { s } }",
                &format!("{binding}{expr}; x"),
            );
            fs::write(&path, &code).unwrap();
            for args in [vec!["--confirm-lune"], vec!["--confirm-lune", "--release"]] {
                let r = command(&path, &args, "failed");
                let check = &r["result"]["confirmation"];
                assert_eq!(check["status"], "confirmed", "{code} {r}");
                assert_eq!(check["code"], "R0002");
                assert_eq!(
                    check["diagnostic"]["span"]["start"],
                    r["diagnostics"][0]["span"]["start"]
                );
            }
        }
    }
}

#[test]
fn outlined_and_reordered_sibling_assertions_keep_their_own_sites() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("outline.pr");
    // The second assertion moves into a helper before the first. In
    // release their bodies are byte-identical except for the indentation.
    for depth in [26, 53] {
        let terms = "(a + ".repeat(depth);
        let close = ")".repeat(depth);
        for (failing, select) in [("first", "a == 1"), ("second", "a == 0")] {
            let code = format!(
                r#"
fn start()->int {{ 1 }}
fn choices(s:int)->Array<int> {{ [1] }}
fn apply(s:int,a:int)->int {{
    let x = if {select} {{ {{ assert s < 1; a }} }} else {{ {terms}{{ assert s < 1; a }}{close} }}
    s + x
}}
fn valid(s:int)->bool {{ true }}
model "deep" {{ initial:start,actions:choices,step:apply,invariant:valid }}"#
            );
            fs::write(&path, &code).unwrap();
            let site = if failing == "first" {
                code.find("s < 1")
            } else {
                code.rfind("s < 1")
            }
            .unwrap();
            for flags in [vec!["--confirm-lune"], vec!["--confirm-lune", "--release"]] {
                let r = command(&path, &flags, "failed");
                let check = &r["result"]["confirmation"];
                assert_eq!(r["diagnostics"][0]["span"]["start"], site, "{r}");
                assert_eq!(check["status"], "confirmed", "{failing} {depth} {r}");
                assert_eq!(check["diagnostic"]["span"]["start"], site, "{r}");
            }
            strict_trace(&checked(&code), "deep");
        }
    }
}

fn strict_trace(m: &Module, name: &str) {
    for profile in [
        pristine::EmitOptions::default(),
        pristine::EmitOptions::release(),
    ] {
        let target = pristine::EmitTarget::ModelTrace {
            model: name,
            choices: &[0],
        };
        let script = m.emit_with_options(target, profile).unwrap();
        assert!(!script.contains("task_entry("));
        assert!(!script.contains("testServiceHost"));
        assert!(!script.contains("unrelated_helper"));
        support::luau_analyze::check_clean("pure_trace", &script);
        let target = pristine::EmitTarget::ModelTrace {
            model: name,
            choices: &[0],
        };
        let (mapped, _) = m.emit_with_sourcemap_options(target, profile).unwrap();
        assert_eq!(script, mapped, "requesting source maps changed the witness");
        support::luau_analyze::check_clean("pure_trace_mapped", &mapped);
    }
}

#[test]
fn a_pure_trace_does_not_inherit_test_hosts_or_unrelated_functions() {
    let mut source = format!(
        r#"{COUNTER}
test "scope" {{ let scope=Scope.new() dispose(scope) }}
test "providers" {{ provide {{Clock.fixed(10),DataStore.simulated()}} {{ assert Engine.clock()==10.0 }} }}
"#
    );
    for i in 0..80 {
        source.push_str(&format!("fn unrelated_helper_{i}()->int {{ {i} }}\n"));
    }
    let dir=support::temp_project("[crate]\nname='app'\nversion='1.0.0'\nrealm='server'\ncapabilities=['reads','writes','datastore','yields']",&source);
    support::assert_ok(support::cli("check", dir.path(), &[]));
    let m = pristine::project::compile_input(dir.path()).ok().unwrap();
    strict_trace(&m, "counter");
    let r = command(
        dir.path(),
        &["--trace", "0,0", "--confirm-lune", "--release"],
        "ok",
    );
    assert_eq!(r["result"]["confirmation"]["status"], "confirmed");
}

#[test]
fn chest_recovery_detects_stale_or_lost_writes_duplicate_grants_and_early_replies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let src = root.join("src");
    support::write_package(
        root,
        include_str!("../../../examples/treasure-haul/pristine.toml"),
        include_str!("../../../examples/treasure-haul/src/lib.pr"),
    );
    let model = include_str!("../../../examples/treasure-haul/src/recovery.pr");
    let file = src.join("recovery.pr");
    fs::write(&file, model).unwrap();
    support::assert_ok(support::cli("resolve", root, &[]));
    let healthy = command(root, &["chest recovery", "--require-exhaustive"], "ok");
    let module = pristine::project::compile_input(root).ok().unwrap();
    strict_trace(&module, "chest recovery");
    let stats = &healthy["result"]["stats"];
    assert_eq!(healthy["result"]["verdict"], "exhaustive_pass");
    assert_eq!(stats["states"], 110);
    assert_eq!(stats["transitions"], 472);
    let pass = command(
        root,
        &[
            "--trace",
            "1,0,2,0,1,5,1,2,5",
            "--confirm-lune",
            "--release",
        ],
        "ok",
    );
    assert_eq!(pass["result"]["confirmation"]["status"], "confirmed");
    let shipped = support::assert_ok(support::cli("emit", root, &["--release"]));
    assert!(!shipped.contains("xp does not match commits"));
    for (name, original, edit, choices, reason) in [
        (
            "recovery",
            "if s.saved != p.before { return s }",
            "",
            json!([1, 2, 4]),
            "xp does not match commits",
        ),
        (
            "recovery",
            "saved:p.after,committed,acknowledged",
            "saved:s.saved,committed,acknowledged",
            json!([1, 1]),
            "xp does not match commits",
        ),
        (
            "lib",
            "if !granted.1 { return Ok((saved, granted.0)) }",
            "",
            json!([1, 1]),
            "retry changed the grant",
        ),
        (
            "recovery",
            "Session { ..s,pending:Some(draft) }",
            "var acknowledged = s.acknowledged\n\
             acknowledged.set(id,draft.item)\n\
             Session { ..s,acknowledged,pending:Some(draft) }",
            json!([1]),
            "unconfirmed reply",
        ),
    ] {
        let path = src.join(format!("{name}.pr"));
        let source = fs::read_to_string(&path).unwrap();
        assert_eq!(source.matches(original).count(), 1, "{original}");
        fs::write(&path, source.replace(original, edit)).unwrap();
        let failure = command(root, &["--confirm-lune", "--release"], "failed");
        let bad = &failure["result"];
        assert_eq!(bad["trace"]["choices"], choices, "{original}");
        assert_eq!(bad["confirmation"]["status"], "confirmed");
        assert_eq!(bad["confirmation"]["id"], reason);
        assert_eq!(failure["diagnostics"][0]["file"], "src/recovery.pr");
        assert_eq!(
            run(&replay(&pass), "invalid_input")["diagnostics"][0]["facts"]["issue"],
            "stale_replay"
        );
        fs::write(path, source).unwrap();
    }
}

#[test]
fn fresh_modules_keep_private_roots_local_and_dependency_models_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("game");
    support::write_package(
        &dir.path().join("helper"),
        "[crate]\nname='helper'\nversion='1.0.0'\nrealm='shared'\ncapabilities=[]",
        &format!("pub fn delta()->int {{ 1 }}\n{COUNTER}"),
    );
    support::write_package(&root,
        "[crate]\nname='game'\nversion='1.0.0'\nrealm='shared'\ncapabilities=[]\n[dependencies]\nhelper={path='../helper'}",
        "use helper::delta; mod left; mod right;");
    for (name, start) in [("left", "delta()"), ("right", "2")] {
        fs::write(
            root.join(format!("src/{name}.pr")),
            COUNTER
                .replace("\"counter\"", &format!("\"{name}\""))
                .replace("start()->int { 0 }", &format!("start()->int {{ {start} }}"))
                .replace("s<=3", "s<3"),
        )
        .unwrap();
    }
    support::assert_ok(support::cli("resolve", &root, &[]));
    assert_eq!(
        command(&root, &["--list"], "ok")["result"]["models"],
        json!(["left", "right"])
    );
    command(&root, &[], "invalid_input");
    command(&root, &["counter"], "invalid_input");
    for (name, n) in [("left", 2), ("right", 1)] {
        let r = command(&root, &[name, "--confirm-lune"], "failed");
        assert_eq!(r["result"]["confirmation"]["status"], "confirmed");
        assert_eq!(r["result"]["confirmation"]["depth"], n);
        assert_eq!(r["diagnostics"][0]["file"], format!("src/{name}.pr"));
    }
}

#[test]
fn the_model_option_has_to_be_a_flag() {
    let path = Path::new("tests/fixtures/explore/optional.pr");
    let r = json_report(
        support::cli("fuzz", path, &["--filter", "--model", "--json=v1"]),
        "invalid_input",
    );
    assert_eq!(r["diagnostics"][0]["message"], "--filter requires a value");
    let r = json_report(
        support::cli(
            "fuzz",
            path,
            &[
                "--seed",
                "4",
                "--runs",
                "1",
                "--max-depth",
                "1",
                "--model",
                "move",
                "--json=v1",
            ],
        ),
        "ok",
    );
    assert_eq!(r["result"]["verdict"], "sampled_pass");
}

#[test]
fn release_witnesses_preserve_numeric_array_and_refinement_failure_causes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("faults.pr");
    for (body, id) in [
        ("s+a", "integer overflow"),
        ("let n=s+a; n", "integer overflow"),
        ("var n=s; n=n+a; n", "integer overflow"),
        ("var xs=[1]; xs[a]=s; s", "array index out of bounds"),
        (
            "let x=if a>0 {2.0} else {1.0} let _=UnitValue { x }; s",
            "constructor field x outside refinement interval",
        ),
        (
            "let a1=if a>0 {1e300} else {0.0} let _=a1*a1; s",
            "non-finite numeric result",
        ),
    ] {
        // This unrelated small internal call cannot establish numeric ranges
        // for the model driver's independent entry to apply.
        let code = format!(
            r#"record UnitValue {{ x:number where 0 <= self && self <= 1 }}
fn start()->int {{9007199254740991}}
fn choices(s:int)->Array<int> {{ [1] }}
fn apply(s:int,a:int)->int {{ {body} }}
fn elsewhere()->int {{apply(0,0)}}
fn valid(s:int)->bool {{true}}
model "edge" {{initial:start,actions:choices,step:apply,invariant:valid}}"#
        );
        fs::write(&path, &code).unwrap();
        for args in [vec!["--confirm-lune"], vec!["--confirm-lune", "--release"]] {
            let r = command(&path, &args, "failed");
            assert_eq!(r["result"]["failure"]["id"], id, "{body} {r}");
            assert_eq!(
                r["result"]["confirmation"]["status"], "confirmed",
                "{body} {r}"
            );
        }
    }
}

#[test]
fn spatial_model_failures_keep_their_cause_in_scalar_and_boxed_code() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("motion.pr");
    for (body, id, emitted) in [
        ("let x = if a > 0 { 1e300 } else { 1.0 } let v = Engine.vector(x,0.0,0.0) let _ = Engine.dot(v,v)", "nonfinite spatial result", "nonfinite spatial component"),
        ("let v = Engine.vector(1e300,0.0,0.0) let _ = Engine.scale(v,1e300)", "nonfinite spatial result", "nonfinite spatial component"),
        ("let _=Engine.udim(0.0, 2147483647+a)", "UDim offset exceeds signed 32-bit range", "UDim offset exceeds signed 32-bit range"),
        ("let _=Engine.vector2(1e300,0.0)", "layout component exceeds native range", "layout component exceeds native range"),
        ("let _=Engine.rgb(a+255,0,0)", "RGB channel must be an integer in 0..255", "RGB channel must be an integer in 0..255"),
        ("let _=Engine.numberSequence([Engine.numberKeypoint(0.0,0.0,0.0)])","NumberSequence requires 2..20 keypoints","NumberSequence requires 2..20 keypoints"),
    ] {
        let code=COUNTER.replace("if a==0 { 0 } else { if s < 3 { s+1 } else { s } }",&format!("{body} s"));
        fs::write(&path, &code).unwrap();
        for args in [vec!["--confirm-lune"], vec!["--confirm-lune", "--release"]] {
            let r = command(&path, &args, "failed");
            assert_eq!(r["result"]["failure"]["id"], id, "{body} {r}");
            let check=&r["result"]["confirmation"];
            assert_eq!(check["status"], "confirmed", "{body} {r}");
            assert!(check["diagnostic"]["message"].as_str().unwrap().ends_with(emitted), "{r}");
        }
    }
}

#[test]
#[ignore = "requires Z3 for the verified dependency"]
fn contract_fault_across_a_verified_dependency_keeps_the_cause() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("game");
    support::write_package(
        &dir.path().join("guard"),
        "[crate]\nname='guard'\nversion='1.0.0'\nverify=true",
        "pub fn small(x:int)->int requires x>=0 requires x<1 { x+1 }",
    );
    let game = COUNTER.replace(
        "if a==0 { 0 } else { if s < 3 { s+1 } else { s } }",
        "small(a)",
    );
    support::write_package(
        &root,
        "[crate]\nname='game'\nversion='1.0.0'\n[dependencies]\nguard={path='../guard'}",
        &format!("use guard::small;{game}"),
    );
    support::assert_ok(support::cli("resolve", &root, &[]));
    for args in [vec!["--confirm-lune"], vec!["--confirm-lune", "--release"]] {
        let r = command(&root, &args, "failed");
        let check = &r["result"]["confirmation"];
        assert_eq!(check["code"], "R0003", "{r}");
        assert_eq!(check["diagnostic"]["file"], r["diagnostics"][0]["file"]);
        assert_eq!(
            check["diagnostic"]["span"]["start"],
            r["diagnostics"][0]["span"]["start"]
        );
        assert_eq!(check["status"], "confirmed", "{r}");
        assert!(
            check["diagnostic"]["message"]
                .as_str()
                .unwrap()
                .contains("R0003: precondition false"),
            "{r}"
        );
    }
    // Make only the emitted program fail the earlier clause. The phase,
    // error code, depth, function, source file and source line all match.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let runner = dir.path().join("different_clause");
        fs::write(
            &runner,
            r#"#!/bin/sh
sed '/R0003: precondition false .* at byte 34"/s/>= 0/< 0/' | "$REAL_LUNE" "$@"
"#,
        )
        .unwrap();
        fs::set_permissions(&runner, fs::Permissions::from_mode(0o755)).unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("explore")
            .arg(&root)
            .args(["--confirm-lune", "--json=v1"])
            .env("PRISTINE_LUNE", &runner)
            .env("REAL_LUNE", support::lune_bin())
            .output()
            .unwrap();
        let r = json_report(out, "failed");
        let check = &r["result"]["confirmation"];
        assert_eq!(check["status"], "diverged", "{r}");
        assert_eq!(check["code"], "R0003");
        assert_eq!(check["diagnostic"]["span"]["start"], 34);
        assert_eq!(r["diagnostics"][0]["span"]["start"], 48);
        assert_eq!(r["diagnostics"][1]["facts"]["issue"], "replay_diverged");
    }
}

#[test]
fn pure_witness_in_a_production_service_does_not_boot_unrelated_subsystems() {
    for (name, realm, package) in [
        ("server", "server", "commerce"),
        ("client", "client", "prediction_client"),
        ("hud", "client", "ui"),
    ] {
        let manifest=format!("[crate]\nname='{name}'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=[]\n[dependencies]\nservices={{std='roblox/{package}'}}\n");
        let dir = support::temp_project(&manifest, COUNTER);
        support::assert_ok(support::cli("resolve", dir.path(), &[]));
        support::assert_ok(support::cli("check", dir.path(), &[]));
        let m = pristine::project::compile_input(dir.path()).ok().unwrap();
        strict_trace(&m, "counter");
        let r = command(
            dir.path(),
            &["--trace", "0,0", "--confirm-lune", "--release"],
            "ok",
        );
        assert_eq!(r["result"]["confirmation"]["status"], "confirmed");
    }
}

#[test]
fn pure_witness_retains_datatype_operations_in_reachable_helpers() {
    let source = format!(
        "fn test_magnitude()->bool {{ Engine.magnitude(Engine.vector(3.0,4.0,0.0))==5.0 }}\n{}",
        COUNTER.replace("s<=3", "s<=3 && test_magnitude()")
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("geometry.pr");
    fs::write(&path, &source).unwrap();
    let m = checked(&source);
    strict_trace(&m, "counter");
    let r = command(
        &path,
        &["--trace", "0,0", "--confirm-lune", "--release"],
        "ok",
    );
    assert_eq!(r["result"]["confirmation"]["status"], "confirmed");
}

#[test]
fn forwarding_an_inout_argument_preserves_the_assertion_in_the_table_variant() {
    let code = r#"pub fn bump(x: inout int) {
    x = x + 1
    assert x < 2
}
fn apply_bump(x: inout int) -> Result<int, string> {
    let ok: Result<int, string> = Ok(1)
    let _ = try ok
    bump(inout x)
    Ok(x)
}
enum Act { Go }
fn start() -> int { 0 }
fn acts(s: int) -> Array<Act> { [Act.Go] }
fn step(s: int, a: Act) -> int { var v = s; let _ = apply_bump(inout v); v }
fn inv(s: int) -> bool { true }
model "m" { initial: start, actions: acts, step: step, invariant: inv }"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dual.pr");
    std::fs::write(&path, code).unwrap();
    let site = code.find("x < 2").unwrap();
    for flags in [vec!["--confirm-lune"], vec!["--confirm-lune", "--release"]] {
        let r = command(&path, &flags, "failed");
        let check = &r["result"]["confirmation"];
        assert_eq!(r["diagnostics"][0]["span"]["start"], site, "{r}");
        assert_eq!(check["status"], "confirmed", "{r}");
        assert_eq!(check["diagnostic"]["span"]["start"], site, "{r}");
    }
    strict_trace(&checked(code), "m");
}

#[test]
#[ignore = "requires Z3 for the verified caller"]
fn each_postcondition_points_back_to_its_own_clause_in_the_dependency() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    let boundary = Path::new("tests/fixtures/contracts/accounts/boundary");
    for name in ["caller", "dependency"] {
        let src = boundary.join(name);
        support::write_package(
            &dir.path().join(name),
            &fs::read_to_string(src.join("pristine.toml")).unwrap(),
            &fs::read_to_string(src.join("src/lib.pr")).unwrap(),
        );
    }
    let code = COUNTER.replace(
        "if a==0 { 0 } else { if s < 3 { s+1 } else { s } }",
        "var acct = open_account() purchase(inout acct,a)",
    );
    support::write_package(
        &app,
        "[crate]\nname='app'\nversion='1.0.0'\n[dependencies]\nshop={path='../caller'}\nledger={path='../dependency'}",
        &format!("use shop::purchase; use ledger::open_account;{code}"),
    );
    support::assert_ok(support::cli("resolve", &app, &[]));
    let path = dir.path().join("dependency/src/lib.pr");
    let original = fs::read_to_string(&path).unwrap();
    for (faulty, clause) in [
        (
            original.replace("{ account.coins - price }", "{ account.coins }"),
            "account.coins ==",
        ),
        (
            original.replace("\n    account.coins\n", "\n    0\n"),
            "result ==",
        ),
    ] {
        let start = faulty.find(clause).unwrap();
        fs::write(&path, faulty).unwrap();
        for args in [vec!["--confirm-lune"], vec!["--confirm-lune", "--release"]] {
            let r = command(&app, &args, "failed");
            let check = &r["result"]["confirmation"];
            assert_eq!(check["code"], "R0006", "{r}");
            assert_eq!(check["status"], "confirmed", "{r}");
            let diagnostic = &check["diagnostic"];
            assert_eq!(diagnostic["file"], r["diagnostics"][0]["file"]);
            assert_eq!(diagnostic["span"]["start"], start, "{r}");
            assert_eq!(r["diagnostics"][0]["span"]["start"], start);
        }
    }
}

#[test]
fn a_forwarded_inout_test_reports_the_inner_assertion_and_the_caller() {
    let code = r#"pub fn inner(x: inout int) -> int {
    assert x < 0
    x = x + 1
    x
}
fn ok_one() -> Result<int, int> { Ok(1) }
fn outer(x: inout int) -> Result<int, int> {
    let r = try ok_one()
    Ok(inner(inout x) + r)
}
test "forwarded" { var v = 1; let _ = outer(inout v) }"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("forwarded.pr");
    fs::write(&path, code).unwrap();
    for args in [
        &["--backend", "lune", "--json=v1"][..],
        &["--release", "--json=v1"],
    ] {
        let r = json_report(support::cli("test", &path, args), "failed");
        let d = &r["diagnostics"][0];
        assert_eq!(d["code"], "R0002", "{r}");
        assert_eq!(d["span"]["start"], code.find("x < 0").unwrap(), "{r}");
        assert_eq!(d["frames"][0]["symbol"], "inner");
    }
}
