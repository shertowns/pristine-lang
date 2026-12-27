//! Checked, finite branching game models. Model entries are compiler metadata,
//! independent of ordinary tests and of the SMT contract verifier.
use super::*;
mod budget;

#[derive(Debug)]
pub(crate) struct Model {
    pub name: Name,
    pub initial: Name,
    pub actions: Name,
    pub step: Name,
    pub invariant: Name,
}

impl Module {
    /// Names declared by this file or the root package, in source order.
    pub fn model_names(&self) -> impl Iterator<Item = &str> {
        self.models.iter().map(|m| m.name.text.as_str())
    }
}

mod key;
mod search;
mod shrink;
use serde::Serialize;

pub const MAX_DEPTH: usize = 1024;
pub const MAX_ACTIONS: usize = 4096;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Limits {
    pub max_depth: usize,
    pub max_states: usize,
    pub max_transitions: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_depth: 64,
            max_states: 10_000,
            max_transitions: 100_000,
        }
    }
}

#[derive(Clone, Copy)]
pub enum Mode<'a> {
    BreadthFirst,
    Sample { seed: u64, runs: usize },
    Trace(&'a [usize]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    ExhaustivePass,
    BoundedPass,
    SampledPass,
    TracePass,
    Counterexample,
    InvalidTrace,
    Incomplete,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub phase: &'static str,
    pub code: &'static str,
    pub id: String,
    #[serde(skip)]
    pub diagnostic: Diagnostic,
}

impl Failure {
    fn same(&self, other: &Self) -> bool {
        self.phase == other.phase
            && self.code == other.code
            && self.id == other.id
            && self.diagnostic.span == other.diagnostic.span
            && self.diagnostic.source.as_ref().map(|s| &s.path)
                == other.diagnostic.source.as_ref().map(|s| &s.path)
    }
}

#[derive(Default, Debug, Serialize)]
pub struct Stats {
    pub states: usize,
    pub transitions: usize,
    pub depth: usize,
    pub runs: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct Trace {
    /// Zero-based index into the actions actually enabled at each step.
    pub choices: Vec<usize>,
    pub actions: Vec<String>,
    pub state: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Reduction {
    pub original: Vec<usize>,
    pub attempts: usize,
    pub limited: bool,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub verdict: Verdict,
    pub reason: Option<String>,
    pub stats: Stats,
    pub trace: Option<Trace>,
    pub failure: Option<Box<Failure>>,
    pub reduction: Option<Reduction>,
}

enum Stop {
    Fault(Box<Failure>),
    Bound(&'static str),
    Incomplete(String),
    Invalid(String),
}
type Run<T> = std::result::Result<T, Stop>;

pub(crate) struct Machine<'a> {
    module: &'a Module,
    pub initial: &'a Function,
    pub actions: &'a Function,
    pub step: &'a Function,
    pub invariant: &'a Function,
}

impl Module {
    pub(crate) fn machine(&self, name: &str) -> std::result::Result<Machine<'_>, String> {
        let model = self
            .models
            .iter()
            .find(|m| m.name.text == name)
            .ok_or_else(|| format!("unknown root model {name:?}"))?;
        let lookup = |n: &Name| {
            self.functions
                .iter()
                .find(|f| f.name.text == n.text)
                .ok_or_else(|| format!("missing checked model function '{}'", n.text))
        };
        Ok(Machine {
            module: self,
            initial: lookup(&model.initial)?,
            actions: lookup(&model.actions)?,
            step: lookup(&model.step)?,
            invariant: lookup(&model.invariant)?,
        })
    }

    /// Check all reachable states, sample seeded paths, or replay one path.
    /// No model or search state is shared between calls.
    pub fn explore(
        &self,
        name: &str,
        mode: Mode<'_>,
        limits: Limits,
    ) -> std::result::Result<Report, String> {
        if limits.max_depth > MAX_DEPTH
            || !(1..=100_000).contains(&limits.max_states)
            || !(1..=1_000_000).contains(&limits.max_transitions)
        {
            return Err(format!(
                "expected depth 0..={MAX_DEPTH}, 1..=100000 states and 1..=1000000 transitions"
            ));
        }
        match mode {
            Mode::Sample { runs, .. } if !(1..=100_000).contains(&runs) => {
                return Err("expected 1..=100000 runs".into())
            }
            Mode::Trace(choices) if choices.len() > MAX_DEPTH => {
                return Err(format!("at most {MAX_DEPTH} choices per trace"))
            }
            _ => (),
        }
        Ok(self.machine(name)?.run(mode, limits))
    }
}

impl Machine<'_> {
    fn call(&self, phase: &'static str, f: &Function, args: &[Value]) -> Run<Value> {
        self.module.model_call(f, args).map_err(|d| {
            if d.code == budget::EXHAUSTED || d.code == "R0007" || !d.code.starts_with('R') {
                return Stop::Incomplete(format!("{phase}: {}: {}", d.code, d.message));
            }
            Stop::Fault(Box::new(Failure {
                phase,
                code: d.code,
                id: d.message.clone(),
                diagnostic: d,
            }))
        })
    }

    fn check(&self, state: &Value) -> Run<()> {
        let result = self.call("invariant", self.invariant, std::slice::from_ref(state))?;
        let id = match result {
            Value::Bool(true) => return Ok(()),
            Value::Bool(false) => "invariant".to_string(),
            Value::Aggregate(v) if v.tag() == Some("Ok") => return Ok(()),
            Value::Aggregate(v) if v.tag() == Some("Err") => {
                let Value::String(id) = &v.fields()[0].1 else {
                    unreachable!()
                };
                id.clone()
            }
            _ => return Err(Stop::Incomplete("invalid invariant response".into())),
        };
        let diagnostic = error(
            "R0011",
            self.invariant.name.span,
            format!("model invariant failed: {id}"),
        )
        .at(&self.invariant.source);
        Err(Stop::Fault(Box::new(Failure {
            phase: "invariant",
            code: diagnostic.code,
            id,
            diagnostic,
        })))
    }

    fn enabled(&self, state: &Value) -> Run<Vec<Value>> {
        let Value::Array(values) =
            self.call("actions", self.actions, std::slice::from_ref(state))?
        else {
            return Err(Stop::Incomplete("invalid actions response".into()));
        };
        if values.len() > MAX_ACTIONS {
            return Err(Stop::Incomplete(format!(
                "more than {MAX_ACTIONS} enabled actions"
            )));
        }
        Ok(values)
    }

    fn advance(&self, state: Value, action: Value) -> Run<Value> {
        self.call("step", self.step, &[state, action])
    }
}
