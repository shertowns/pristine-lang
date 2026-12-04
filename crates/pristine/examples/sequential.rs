//! Standalone harness. The default operation emits only checked-AST projection JSON.
use pristine::{compile, Diagnostic, EmitTarget};
use serde_json::json;
use std::{env, fs, process::ExitCode};

fn causes(d: &Diagnostic, out: &mut Vec<String>) {
    out.push(match d.message.as_str() {
        "assertion failed" => format!("assert@{}", d.span.start),
        "integer overflow" => "overflow".into(),
        other => format!("{}: {other}", d.code),
    });
    for inner in &d.attached {
        causes(inner, out);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<_> = env::args().skip(1).collect();
    if !(2..=3).contains(&args.len()) {
        return Err("usage: sequential FILE.pr FUNCTION [reference|luau|tasks]".into());
    }
    let source = fs::read_to_string(&args[0]).map_err(|e| e.to_string())?;
    let m = compile(&source)
        .map_err(|d| format!("{} at byte {}: {}", d.code, d.span.start, d.message))?;
    let program = m
        .sequential_program(&args[1])
        .map_err(|d| format!("{} at byte {}: {}", d.code, d.span.start, d.message))?;
    match args.get(2).map(String::as_str) {
        None => println!("{program}"),
        Some("luau") => print!(
            "{}",
            m.emit(EmitTarget::Module, None).map_err(|d| d.message)?
        ),
        Some("tasks") => print!("{}", pristine::tasks::LUAU),
        Some("reference") => {
            let mut panics = Vec::new();
            if let Err(d) = m.run(&args[1], &[]) {
                causes(&d, &mut panics);
            }
            let counts: serde_json::Map<_, _> = m
                .resource_counts()
                .into_iter()
                .map(|(name, c)| (name, json!([c.acquired, c.released])))
                .collect();
            println!("{}", json!({"panics":panics,"counts":counts}));
        }
        _ => return Err("unknown operation".into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
