use super::*;
use std::collections::{HashSet, VecDeque};

struct Search {
    limits: Limits,
    seen: HashSet<String>,
    bytes: usize,
    stats: Stats,
}

impl Search {
    fn new(limits: Limits) -> Self {
        Self {
            limits,
            seen: HashSet::new(),
            bytes: 0,
            stats: Stats::default(),
        }
    }

    fn discover(&mut self, state: &Value) -> Run<bool> {
        let key = key::key(state).ok_or_else(|| {
            Stop::Incomplete("state has no finite canonical representation".into())
        })?;
        if self.seen.contains(&key) {
            return Ok(false);
        }
        if self.seen.len() >= self.limits.max_states {
            return Err(Stop::Bound("max_states"));
        }
        // Count full retained values conservatively even after expanding
        // their nodes. Compare exact keys, never only a hash or a preview.
        self.bytes += key.capacity() + budget::cost(state).ok_or(Stop::Bound("state_bytes"))?;
        if self.bytes > 64 << 20 {
            return Err(Stop::Bound("state_bytes"));
        }
        self.seen.insert(key);
        self.stats.states += 1;
        Ok(true)
    }

    fn edge(&mut self, depth: usize) -> Run<()> {
        if self.stats.transitions == self.limits.max_transitions {
            return Err(Stop::Bound("max_transitions"));
        }
        self.stats.transitions += 1;
        self.stats.depth = self.stats.depth.max(depth);
        Ok(())
    }
}

enum Path<'a> {
    Exact(&'a [usize]),
    Sample(&'a mut property::Random, usize),
}

impl Machine<'_> {
    // Store one parent edge per discovered state. Materialize a path only
    // when an error is observed. Drop expanded states from the frontier.
    fn breadth_first(&self, search: &mut Search, trace: &mut Trace) -> Run<()> {
        search.stats.runs = 1;
        let initial = self.call("initial", self.initial, &[])?;
        search.discover(&initial)?;
        self.check(&initial)?;
        let mut parents = vec![None];
        let mut frontier = VecDeque::from([(0usize, 0usize, initial)]);
        while let Some((index, depth, state)) = frontier.pop_front() {
            let mut action = None;
            let mut expand = || -> Run<()> {
                let enabled = self.enabled(&state)?;
                if depth == search.limits.max_depth && !enabled.is_empty() {
                    return Err(Stop::Bound("max_depth"));
                }
                for (ordinal, item) in enabled.into_iter().enumerate() {
                    action = Some(ordinal);
                    search.edge(depth + 1)?;
                    let next = self.advance(state.clone(), item)?;
                    if search.discover(&next)? {
                        self.check(&next)?;
                        frontier.push_back((parents.len(), depth + 1, next));
                        parents.push(Some((index, ordinal)));
                    }
                }
                Ok(())
            };
            if let Err(stop) = expand() {
                if matches!(stop, Stop::Fault(_)) {
                    trace.choices.extend(action);
                    let mut at = index;
                    while let Some((from, ordinal)) = parents[at] {
                        trace.choices.push(ordinal);
                        at = from;
                    }
                    trace.choices.reverse();
                }
                return Err(stop);
            }
        }
        Ok(())
    }

    fn walk(
        &self,
        mut path: Path<'_>,
        mut search: Option<&mut Search>,
        trace: &mut Trace,
        capture: bool,
    ) -> Run<()> {
        let mut state = self.call("initial", self.initial, &[])?;
        loop {
            let depth = trace.choices.len();
            if capture {
                trace.state = key::preview(&state)
            }
            if let Some(s) = search.as_mut() {
                s.discover(&state)?;
            }
            self.check(&state)?;
            // Observe the last state's actions too. A fault computing its
            // enabled set must reproduce without another transition.
            let mut enabled = self.enabled(&state)?;
            let index = match &mut path {
                Path::Exact(indices) => match indices.get(depth) {
                    Some(i) => *i,
                    None => return Ok(()),
                },
                Path::Sample(rng, max) => {
                    if enabled.is_empty() || depth == *max {
                        return Ok(());
                    }
                    (rng.next() % enabled.len() as u64) as usize
                }
            };
            if index >= enabled.len() {
                return Err(Stop::Invalid(format!(
                    "step {depth}: action {index} unavailable ({} enabled)",
                    enabled.len()
                )));
            }
            if let Some(s) = search.as_mut() {
                s.edge(depth + 1)?;
            }
            let item = enabled.swap_remove(index);
            trace.choices.push(index);
            if capture {
                trace.actions.push(
                    key::preview(&item)
                        .ok_or_else(|| Stop::Incomplete("unrepresentable action".into()))?,
                );
            }
            state = self.advance(state, item)?;
        }
    }

    // A shrink candidate can hit the original fault before exhausting its
    // suffix. Return exactly the executed prefix. Explicit user replays in
    // Mode::Trace still reject any unused input.
    pub(super) fn try_prefix(&self, indices: &[usize], capture: bool) -> (Trace, Run<()>) {
        let mut trace = Trace::default();
        let result = self.walk(Path::Exact(indices), None, &mut trace, capture);
        (trace, result)
    }

    fn sample(&self, seed: u64, runs: usize, search: &mut Search, trace: &mut Trace) -> Run<()> {
        let mut rng = property::Random(seed);
        for _ in 0..runs {
            search.stats.runs += 1;
            trace.choices.clear();
            self.walk(
                Path::Sample(&mut rng, search.limits.max_depth),
                Some(search),
                trace,
                false,
            )?;
            if search.stats.transitions == 0 {
                break;
            }
        }
        Ok(())
    }

    pub(super) fn run(&self, mode: Mode<'_>, limits: Limits) -> Report {
        let mut search = Search::new(limits);
        let mut trace = Trace::default();
        let (pass, result) = match mode {
            Mode::BreadthFirst => (
                Verdict::ExhaustivePass,
                self.breadth_first(&mut search, &mut trace),
            ),
            Mode::Sample { seed, runs } => (
                Verdict::SampledPass,
                self.sample(seed, runs, &mut search, &mut trace),
            ),
            Mode::Trace(choices) => {
                search.stats.runs = 1;
                // Replay follows exactly the recorded path, independent of
                // the search limits that produced it. It is not a new proof.
                search.limits.max_states = MAX_DEPTH + 1;
                search.limits.max_transitions = MAX_DEPTH;
                let mut result =
                    self.walk(Path::Exact(choices), Some(&mut search), &mut trace, true);
                if matches!(result, Err(Stop::Fault(_))) && trace.choices.len() != choices.len() {
                    result = Err(Stop::Invalid("trace continues after a failure".into()));
                }
                (Verdict::TracePass, result)
            }
        };
        let mut report = Report {
            verdict: pass,
            reason: None,
            stats: search.stats,
            trace: None,
            failure: None,
            reduction: None,
        };
        let exact = matches!(mode, Mode::Trace(_));
        match result {
            Ok(()) if exact => report.trace = Some(trace),
            Ok(()) if report.stats.transitions == 0 => {
                report.verdict = Verdict::Incomplete;
                report.reason = Some("no transitions exercised".into());
            }
            Ok(()) => (),
            Err(Stop::Bound(reason)) => {
                report.verdict = if matches!(mode, Mode::BreadthFirst) {
                    Verdict::BoundedPass
                } else {
                    Verdict::Incomplete
                };
                report.reason = Some(reason.into());
            }
            Err(Stop::Invalid(reason)) => {
                report.verdict = Verdict::InvalidTrace;
                report.reason = Some(reason);
            }
            Err(Stop::Incomplete(reason)) => {
                report.verdict = Verdict::Incomplete;
                report.reason = Some(reason);
            }
            Err(Stop::Fault(failure)) => {
                report.verdict = Verdict::Counterexample;
                if !exact {
                    if matches!(mode, Mode::Sample { .. }) {
                        report.reduction = Some(self.shrink(&mut trace.choices, &failure));
                    }
                    let (replayed, result) = self.try_prefix(&trace.choices, true);
                    if replayed.choices != trace.choices
                        || !matches!(result,Err(Stop::Fault(ref f)) if f.same(&failure))
                    {
                        report.verdict = Verdict::Incomplete;
                        report.reason = Some("failure diverged during replay".into());
                    }
                    trace = replayed;
                }
                report.trace = Some(trace);
                report.failure = Some(failure);
            }
        }
        report
    }
}
