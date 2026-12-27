//! Test selection, deterministic scheduling and reduction of observed failures.
//! Test input seeds and schedule seeds are deliberately independent.
use crate::{
    test_v1::{self, Options, Report},
    v1,
};
use pristine::{
    schedule::{Schedule, MAX_CHOICES},
    Module,
};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;

#[derive(Default)]
pub(super) struct Arguments {
    pub affected: bool,
    indices: Option<Vec<usize>>,
    prefix: Option<Vec<usize>>,
    seed: Option<u64>,
    runs: Option<u64>,
}

fn indices(flag: &str, text: &str) -> Result<Vec<usize>, String> {
    if text == "[]" {
        return Ok(Vec::new());
    }
    text.split(',')
        .map(|part| {
            part.parse::<usize>()
                .ok()
                .filter(|n| n.to_string() == part)
                .ok_or_else(|| format!("{flag} requires comma-separated zero-based indices or []"))
        })
        .collect()
}

impl Arguments {
    pub fn set(&mut self, flag: &str, value: Option<String>) -> Result<(), String> {
        let value = value.ok_or_else(|| format!("{flag} requires a value"))?;
        match flag {
            "--schedule" if self.prefix.is_none() => {
                let turns = indices(flag, &value)?;
                if turns.len() > MAX_CHOICES || turns.iter().any(|i| *i > MAX_CHOICES) {
                    return Err(format!(
                        "--schedule accepts at most {MAX_CHOICES} choices, each 0..={MAX_CHOICES}"
                    ));
                }
                self.prefix = Some(turns);
            }
            "--schedule-seed" if self.seed.is_none() => {
                self.seed = Some(
                    value
                        .parse()
                        .map_err(|_| "--schedule-seed requires an unsigned 64-bit integer")?,
                );
            }
            "--schedule-runs" if self.runs.is_none() => {
                self.runs = Some(
                    value
                        .parse()
                        .ok()
                        .filter(|n| (1..=1000).contains(n))
                        .ok_or("--schedule-runs requires 1..=1000")?,
                );
            }
            "--test-indices" if self.indices.is_none() => {
                let list = indices(flag, &value)?;
                if !list.windows(2).all(|pair| pair[0] < pair[1]) {
                    return Err("--test-indices must be strictly increasing".into());
                }
                self.indices = Some(list);
            }
            _ => return Err(format!("duplicate argument {flag}")),
        }
        Ok(())
    }

    pub fn active(&self) -> bool {
        self.affected
            || self.seed.is_some()
            || self.prefix.is_some()
            || self.runs.is_some()
            || self.indices.is_some()
    }

    pub fn validate(&self, guarded: bool) -> Result<(), String> {
        if self.affected
            && (guarded
                || self.indices.is_some()
                || self.prefix.is_some()
                || self.runs.is_some()
                || self.seed.is_some())
        {
            return Err("--affected selects an ordinary test run and cannot be combined with indices, schedules or replay guards".into());
        }
        if self.prefix.is_some() && self.seed.is_some() {
            return Err("select either --schedule or --schedule-seed".into());
        }
        if let Some(runs) = self.runs {
            let seed = self
                .seed
                .ok_or("--schedule-runs requires --schedule-seed")?;
            seed.checked_add(runs - 1)
                .ok_or("schedule seed range exceeds u64")?;
            if guarded {
                return Err("guarded test replays specify one schedule".into());
            }
        }
        Ok(())
    }

    pub fn run(&self, m: &Module, path: &Path, base: Options<'_>) -> Report {
        if self.affected {
            return crate::affected::run(m, path, base);
        }
        let options = Options {
            indices: self.indices.as_deref(),
            schedule: self.prefix.as_deref().map(Schedule::Prefix),
            ..base
        };
        let Some(seed) = self.seed else {
            return test_v1::run(m, path, options);
        };
        let runs = self.runs.unwrap_or(1);
        let mut completed = 0;
        let mut passes = 0;
        for offset in 0..runs {
            let at = seed + offset;
            let mut r = test_v1::run(
                m,
                path,
                Options {
                    schedule: Some(Schedule::Seed(at)),
                    ..options
                },
            );
            let successful = r.outcome == "ok";
            if successful || r.outcome == "failed" && r.result["failed"].as_u64().unwrap_or(0) > 0 {
                completed += 1;
            }
            if successful {
                passes += 1;
            }
            if !successful || offset + 1 == runs {
                r.result["campaign"] = json!({"first_seed":seed.to_string(),"last_seed":at.to_string(),
                    "requested":runs,"attempted":offset+1,"completed":completed,"passed":passes});
                if r.outcome == "failed" {
                    reduce(m, path, options, &mut r);
                }
                return r;
            }
        }
        unreachable!("validated nonempty campaign")
    }
}

// Compare the primary mapped source site, fault and property inputs. Luau
// line numbers can move when replaying a single case from a larger suite.
fn failure(r: &Report) -> Option<(usize, Value)> {
    if r.outcome != "failed" {
        return None;
    }
    let cases = r.result["tests"].as_array()?;
    let pos = cases.iter().position(|case| case["status"] == "failed")?;
    let case = &cases[pos];
    let d = r
        .diagnostics
        .get(case["diagnostic_index"].as_u64()? as usize)?;
    if d["file"].is_null() || d["span"]["start"].is_null() {
        return None;
    }
    let code = d["code"].as_str()?;
    let first = d["message"].as_str()?.lines().next()?;
    let detail = first.split_once(code).map_or(first, |(_, rest)| rest);
    Some((
        pos,
        json!([
            case["index"],
            case["inputs"],
            code,
            d["file"],
            d["span"],
            detail
        ]),
    ))
}

fn trim(turns: &mut Vec<usize>) {
    while turns.last() == Some(&0) {
        turns.pop();
    }
}

fn reduce(m: &Module, path: &Path, options: Options<'_>, report: &mut Report) {
    let Some((pos, expected)) = failure(report) else {
        return;
    };
    let row = &report.result["tests"][pos];
    let index = row["index"].as_u64().expect("test index") as usize;
    let original: Vec<usize> =
        serde_json::from_value(row["schedule"]["choices"].clone()).expect("scheduled test");
    if original.is_empty() {
        return;
    }
    let mut attempts = 0usize;
    let mut limited = false;
    let mut seen = HashSet::new();
    let mut replay = Value::Null;
    let mut candidate = |turns: &mut Vec<usize>| -> Option<bool> {
        loop {
            if !seen.insert(turns.clone()) {
                return Some(false);
            }
            if attempts >= 64 {
                limited = true;
                return None;
            }
            attempts += 1;
            let run = test_v1::run(
                m,
                path,
                Options {
                    indices: Some(&[index]),
                    schedule: Some(Schedule::Prefix(turns)),
                    replay_fingerprint: None,
                    ..options
                },
            );
            // A changed branch may use fewer choices, or replace a batch
            // with a narrower one. Retry the actual (FIFO-normalized)
            // choices under a fresh guard. An invalid replay never counts.
            let schedule = &run.result["tests"][0]["schedule"];
            if matches!(
                schedule["issue"].as_str(),
                Some("unused_turns" | "unavailable_turn")
            ) {
                let mut used: Vec<usize> =
                    serde_json::from_value(schedule["choices"].clone()).ok()?;
                trim(&mut used);
                if (used.len(), &used) < (turns.len(), &*turns) {
                    *turns = used;
                    continue;
                }
            }
            if failure(&run).is_some_and(|(_, id)| id == expected) {
                replay = run.result["replay"].clone();
                replay["fingerprint"] = run.result["fingerprint"].clone();
                return Some(true);
            }
            return Some(false);
        }
    };
    let mut best = original.clone();
    trim(&mut best);
    if candidate(&mut best) != Some(true) {
        // A test may rely on a preceding case's unprovided host state.
        // Never replace a working suite reproduction with a different fault.
        report.result["reduction"] =
            json!({"test_index":index,"status":"requires_suite","attempts":attempts});
        return;
    }
    'again: loop {
        let mut width = best.len();
        while width > 0 {
            for start in (0..best.len()).step_by(width) {
                let end = (start + width).min(best.len());
                for erase in [true, false] {
                    let mut trial = best.clone();
                    if erase {
                        trial.drain(start..end);
                    } else {
                        trial[start..end].fill(0);
                    }
                    trim(&mut trial);
                    if trial == best {
                        continue;
                    }
                    match candidate(&mut trial) {
                        Some(true) => {
                            best = trial;
                            continue 'again;
                        }
                        Some(false) => (),
                        None => break 'again,
                    }
                }
            }
            if width == 1 {
                break;
            }
            width = width.div_ceil(2);
        }
        for at in 0..best.len() {
            for lower in 1..best[at] {
                let mut trial = best.clone();
                trial[at] = lower;
                match candidate(&mut trial) {
                    Some(true) => {
                        best = trial;
                        continue 'again;
                    }
                    Some(false) => (),
                    None => break 'again,
                }
            }
        }
        break;
    }
    let seed_replay = report.result["replay"].take();
    report.result["reduction"] = json!({"test_index":index,"status":"reproduced","original":original,
        "prefix":best, "attempts":attempts,"limited":limited,"seed_replay":seed_replay});
    report.result["replay"] = replay;
}

pub(super) fn render(report: Report) -> Result<(), String> {
    let r = &report.result;
    if let Some(n) = r["selected"].as_u64() {
        crate::write_text(format_args!(
            "{} passed, {} failed, {n} selected ({})\n",
            r["passed"],
            r["failed"],
            r["backend"].as_str().unwrap_or("")
        ))?;
    }
    if let Some(eligible) = r["affected"]["eligible"].as_u64() {
        let a = &r["affected"];
        crate::write_text(format_args!(
            "Affected tests: {} of {eligible} skipped ({}, cache {})\n",
            a["skipped"],
            a["reason"].as_str().unwrap(),
            a["cache"].as_str().unwrap()
        ))?;
    }
    if let Some(runs) = r["campaign"]["requested"].as_u64() {
        let c = &r["campaign"];
        crate::write_text(format_args!(
            "Schedules {}/{} from seed {}\n",
            c["completed"],
            runs,
            c["first_seed"].as_str().unwrap()
        ))?;
    }
    if report.outcome == "ok" {
        return Ok(());
    }
    for d in &report.diagnostics {
        let name = d["facts"]["test_index"].as_u64().and_then(|i| {
            r["tests"].as_array()?.iter().find(|t| t["index"] == i)?["name"].as_str()
        });
        if let Some(name) = name {
            eprintln!("Test {name}");
        }
        let at = d["file"]
            .as_str()
            .map(|f| match d["span"]["line"].as_u64() {
                Some(line) => format!("{f}:{line} "),
                None => format!("{f} "),
            })
            .unwrap_or_default();
        eprintln!(
            "{at}{} {}",
            d["code"].as_str().unwrap_or(""),
            d["message"].as_str().unwrap_or("")
        );
    }
    if let Some(argv) = r["replay"]["argv"].as_array() {
        eprintln!("Replay with {}", v1::shell_command(argv));
    }
    Err(format!("test {}", report.outcome))
}
