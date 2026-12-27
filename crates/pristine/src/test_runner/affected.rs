//! Conservative, source-based dependencies for a previously passing test
//! selection. The checker has already resolved imports and generic calls and
//! ordered each callee before its callers. No filesystem reads happen here.
use super::*;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Only compare case digests within the same structure and execution settings.
/// Indices are in the checked graph, before filtering.
#[derive(Debug)]
pub struct TestDependencies {
    pub structure: String,
    pub cases: Vec<(usize, String)>,
    pub shared: Vec<usize>,
    pub conservative: Vec<usize>,
    pub always: Vec<usize>,
}

#[derive(Default)]
struct Hash(Sha256);
impl Hash {
    fn add(&mut self, data: impl AsRef<[u8]>) {
        let bytes = data.as_ref();
        self.0.update((bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
    }

    fn finish(self) -> String {
        format!("{:x}", self.0.finalize())
    }
}

// Mask only complete braced bodies from a single original file. Derivations
// with synthetic spans, signatures, schemas, constants, imports, provider
// configuration and module boundaries remain in the common fingerprint.
#[derive(Default)]
struct Bodies(HashMap<*const SourceFile, BTreeSet<(usize, usize)>>);

impl Bodies {
    fn record(&mut self, source: &Arc<SourceFile>, span: Span) -> Option<()> {
        let (file, local) = source
            .resolve(span)
            .unwrap_or_else(|| (source.clone(), span));
        let code = source.text.get(span.start..span.end)?;
        if code.starts_with('{') && code.ends_with('}') {
            if file.text.get(local.start..local.end)? != code {
                return None;
            }
            self.0
                .entry(Arc::as_ptr(&file))
                .or_default()
                .insert((local.start, local.end));
        }
        Some(())
    }

    fn shape(&mut self, file: &Arc<SourceFile>, hash: &mut Hash) -> Option<()> {
        let mut start = 0;
        let spans = self.0.remove(&Arc::as_ptr(file)).unwrap_or_default();
        hash.add((spans.len() as u64).to_le_bytes());
        for (a, b) in spans {
            hash.add(file.text.get(start..a)?);
            start = b;
        }
        hash.add(file.text.get(start..)?);
        Some(())
    }
}

#[derive(Default, Clone, Copy)]
struct Usage {
    host: bool,
    external: bool,
    opaque: bool,
    volatile: bool,
}

impl Usage {
    fn include(&mut self, other: Self) {
        self.host |= other.host;
        self.external |= other.external;
        self.opaque |= other.opaque;
        self.volatile |= other.volatile;
    }

    fn visit(&mut self, node: AstNode<'_>) {
        let AstNode::Expr(e) = node else { return };
        match &e.kind {
            ExprKind::Invoke(..) => self.opaque = true,
            ExprKind::ProfileScope(..)
            | ExprKind::Realm(..)
            | ExprKind::RemoteSend(..)
            | ExprKind::RemoteEvent(..)
            | ExprKind::UiBuilder => self.external = true,
            ExprKind::Engine(engine::Operation::GameplaySeed, _) => self.volatile = true,
            ExprKind::Engine(..)
            | ExprKind::Scene(..)
            | ExprKind::Signal(..)
            | ExprKind::RobloxPropertyRead(..)
            | ExprKind::RobloxPropertyWrite(..) => self.host = true,
            _ => {}
        }
    }
}

struct Body {
    hash: String,
    usage: Usage,
}

fn body<'a>(
    source: &SourceFile,
    block: &Block,
    clauses: impl Iterator<Item = &'a Expr>,
    known: &HashMap<&str, Body>,
) -> Option<Body> {
    let mut hash = Hash::default();
    let mut usage = Usage::default();
    let mut calls = HashSet::new();
    let mut indirect = HashSet::new();
    hash.add(source.text.get(block.span.start..block.span.end)?);
    block.walk(|n| usage.visit(n));
    emit::collect_block_info(block, &mut calls, &mut indirect);
    for clause in clauses {
        clause.walk(|n| usage.visit(n));
        emit::collect_expr_info(clause, &mut calls, &mut indirect);
    }
    let mut calls = calls.into_iter().collect::<Vec<_>>();
    calls.sort_unstable();
    for name in calls {
        hash.add(&name);
        // A missing edge could hide volatile inputs even in a provided
        // host. Discard the whole selection instead of caching that case.
        let callee = known.get(name.as_str())?;
        hash.add(&callee.hash);
        usage.include(callee.usage);
    }
    Some(Body {
        hash: hash.finish(),
        usage,
    })
}

impl Module {
    /// Compute one fingerprint per eligible case. Unknown source locations
    /// return None, requiring a full run. Use test_fingerprint for exact replay.
    pub fn test_dependencies(
        &self,
        filter: Option<&str>,
        root_only: bool,
    ) -> Option<TestDependencies> {
        if self.test_sources.is_empty() {
            return None;
        }
        let mut bodies = Bodies::default();
        for f in self.source_functions() {
            bodies.record(f.source.as_ref()?, f.body.span)?;
        }
        for t in &self.tests {
            bodies.record(t.source.as_ref()?, t.body.span)?;
        }
        let mut common = Hash::default();
        common.add(b"pristine-affected-v1");
        common.add(env!("CARGO_PKG_VERSION"));
        common.add(format!("{:?}", self.assets));
        for s in &self.test_sources {
            common.add(&s.route);
            common.add(&s.settings);
            common.add((s.source.originals.len() as u64).to_le_bytes());
            if s.source.originals.is_empty() {
                bodies.shape(&s.source, &mut common)?;
            }
            for (route, file) in &s.source.originals {
                common.add(route);
                bodies.shape(file, &mut common)?;
            }
        }
        if !bodies.0.is_empty() {
            return None;
        }

        let all = self.test_fingerprint(b"affected-opaque");
        let mut functions = HashMap::new();
        let initializers: HashSet<_> = self.initializers.values().collect();
        let mut implicit = Usage::default();
        for &idx in &self.order {
            let f = &self.functions[idx];
            let deps = body(
                f.source.as_deref()?,
                &f.body,
                f.runtime_clauses(),
                &functions,
            )?;
            // Implicit entry points and cleanup can run without a Call node.
            if f.deinit || initializers.contains(&f.name.text) {
                common.add(&f.name.text);
                common.add(&deps.hash);
                implicit.include(deps.usage);
            }
            if functions.insert(f.name.text.as_str(), deps).is_some() {
                return None;
            }
        }
        if functions.len() != self.functions.len() {
            return None;
        }

        let mut snapshot = TestDependencies {
            structure: common.finish(),
            cases: Vec::new(),
            shared: Vec::new(),
            conservative: Vec::new(),
            always: Vec::new(),
        };
        let mut cohort = Hash::default();
        let mut rerun_cohort = false;
        for (index, t) in self.selected_tests(filter, root_only) {
            let deps = body(
                t.source.as_deref()?,
                &t.body,
                std::iter::empty(),
                &functions,
            )?;
            let mut usage = deps.usage;
            usage.include(implicit);
            let mut hash = Hash::default();
            hash.add((index as u64).to_le_bytes());
            hash.add(&t.name.text);
            hash.add(deps.hash);
            if usage.opaque {
                snapshot.conservative.push(index);
                hash.add(&all);
            }
            if usage.volatile {
                snapshot.always.push(index);
            }
            let digest = hash.finish();
            if usage.external
                || usage.volatile
                || t.providers.is_none() && (usage.host || usage.opaque)
            {
                cohort.add(&digest);
                rerun_cohort |= usage.volatile;
                snapshot.shared.push(index);
            }
            snapshot.cases.push((index, digest));
        }
        // Unprovided tests can observe a preceding test's writes. Rerun
        // the complete cohort when a producer changes or leaves it.
        let group = cohort.finish();
        for (index, digest) in &mut snapshot.cases {
            if snapshot.shared.binary_search(index).is_ok() {
                let mut hash = Hash::default();
                hash.add(&*digest);
                hash.add(&group);
                *digest = hash.finish();
            }
        }
        if rerun_cohort {
            snapshot.always.clone_from(&snapshot.shared);
        }
        Some(snapshot)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_unknown_callee_disables_selection_even_with_a_provided_host() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unknown.pr");
        std::fs::write(
            &path,
            r#"fn one()->int { 1 }
fn answer()->int { one() }
test "uses clock" { provide { Clock.fixed(1) } { assert answer() == 1 } }"#,
        )
        .unwrap();
        let mut m = crate::project::compile_input(&path).ok().unwrap();
        assert!(m.test_dependencies(None, false).is_some());
        // Simulate a future lowering that introduces a call absent from the
        // accumulated dependency table, without changing the source snapshot.
        m.order.reverse();
        assert!(m.test_dependencies(None, false).is_none());
    }
}
