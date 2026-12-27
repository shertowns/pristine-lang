//! Identity and replay data shared by the two test backends. All inputs come
//! from the checked snapshot. No filesystem reads occur between check and run.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;

mod affected;
pub use affected::TestDependencies;

/// A sparse test selection uses the original, strictly increasing graph
/// indices. An optional virtual schedule is reset for every selected test.
#[derive(Clone, Copy, Debug, Default)]
pub struct TestPlan<'a> {
    pub filter: Option<&'a str>,
    pub root_only: bool,
    pub indices: Option<&'a [usize]>,
    pub schedule: Option<schedule::Schedule<'a>>,
}

impl TestPlan<'_> {
    pub fn includes(&self, index: usize) -> bool {
        self.indices
            .is_none_or(|selected| selected.binary_search(&index).is_ok())
    }
}

/// Test indices are assigned before filtering, in dependency order. Different
/// packages, and even tests in the same file, may share a display name.
#[derive(Debug)]
pub struct TestCase {
    pub index: usize,
    pub package: Option<String>,
    pub root: bool,
    pub file: PathBuf,
    pub name: String,
    pub property: bool,
}

pub(super) struct Source {
    source: Arc<SourceFile>,
    package: Option<String>,
    root: bool,
    route: String,
    settings: String,
}

impl Source {
    pub fn standalone(source: Arc<SourceFile>) -> Self {
        Self {
            route: source
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            source,
            package: None,
            root: true,
            settings: String::new(),
        }
    }

    pub fn package(
        source: Arc<SourceFile>,
        package: &packages::Package,
        graph: &packages::Resolution,
        routes: &BTreeMap<PathBuf, String>,
    ) -> std::result::Result<Self, String> {
        // Use dependency aliases rather than checkout paths so copied projects
        // replay identically. Include edges even for shared dependencies.
        let dependencies: Vec<_> = package
            .dependencies
            .iter()
            .map(|(alias, directory)| (alias, &routes[&directory.join("src/lib.pr")]))
            .collect();
        let settings = format!(
            "{:?}",
            (
                packages::location(&graph.root, &package.directory)?,
                package.logical_id(),
                &package.version,
                package.verify,
                package.release,
                &package.capabilities,
                package.manifest_digest,
                package.lock_digest,
                dependencies,
            )
        );
        Ok(Self {
            route: format!(
                "{}/{}",
                graph.packages[&graph.root].logical_id(),
                routes[&source.path]
            ),
            source,
            package: Some(package.name.clone()),
            root: package.directory == graph.root,
            settings,
        })
    }
}

impl Module {
    /// Limit a checked snapshot to generated properties. The resulting test
    /// indices refer to property order, including properties in dependencies.
    pub fn into_property_suite(mut self) -> Self {
        self.tests.retain(|test| test.params.is_some());
        self
    }

    /// Number of generated rows before any failure or shrink attempts.
    pub fn property_trials(&self, seed: u64, filter: Option<&str>, root_only: bool) -> usize {
        self.selected_tests(filter, root_only)
            .filter_map(|(_, test)| test.params.as_ref())
            .map(|params| property::Cases::new(self, params, seed).trial_count())
            .sum()
    }

    pub(super) fn root_source(&self) -> Option<&Arc<SourceFile>> {
        self.test_sources.iter().find(|s| s.root).map(|s| &s.source)
    }

    fn test_source(&self, t: &Test) -> Option<&Source> {
        let file = t.source.as_ref()?;
        self.test_sources
            .iter()
            .find(|s| Arc::ptr_eq(file, &s.source))
    }

    pub(super) fn selected_tests<'a>(
        &'a self,
        filter: Option<&'a str>,
        root_only: bool,
    ) -> impl Iterator<Item = (usize, &'a Test)> + 'a {
        self.tests.iter().enumerate().filter(move |(_, t)| {
            filter.is_none_or(|f| t.name.text.contains(f))
                && (!root_only || self.test_source(t).is_none_or(|s| s.root))
        })
    }

    pub(super) fn planned_tests<'a>(
        &'a self,
        plan: TestPlan<'a>,
    ) -> impl Iterator<Item = (usize, &'a Test)> + 'a {
        self.selected_tests(plan.filter, plan.root_only)
            .filter(move |(i, _)| plan.includes(*i))
    }

    pub fn test_cases(&self, filter: Option<&str>, root_only: bool) -> Vec<TestCase> {
        self.selected_tests(filter, root_only)
            .map(|(index, t)| {
                let source = self.test_source(t);
                let file = t.source.as_ref().map(|file| {
                    file.resolve(t.name.span)
                        .map_or_else(|| file.path.clone(), |(actual, _)| actual.path.clone())
                });
                TestCase {
                    index,
                    package: source.and_then(|s| s.package.clone()),
                    root: source.is_none_or(|s| s.root),
                    file: file.unwrap_or_else(|| "<source>".into()),
                    name: t.name.text.clone(),
                    property: t.params.is_some(),
                }
            })
            .collect()
    }

    /// The replay contract includes the resolved settings as well as the
    /// compiler version, every source (including type-only packages) and assets.
    pub fn test_fingerprint(&self, settings: &[u8]) -> String {
        let mut hash = Sha256::new();
        let mut field = |data: &[u8]| {
            hash.update((data.len() as u64).to_le_bytes());
            hash.update(data);
        };
        field(b"pristine-test-v1");
        field(env!("CARGO_PKG_VERSION").as_bytes());
        field(settings);
        field(format!("{:?}", self.assets).as_bytes());
        if self.test_sources.is_empty() {
            // compile(&str) retains a digest of the in-memory source only.
            field(&self.proof_inputs.digest());
        }
        for entry in &self.test_sources {
            field(entry.route.as_bytes());
            field(entry.settings.as_bytes());
            field(&(entry.source.originals.len() as u64).to_le_bytes());
            if entry.source.originals.is_empty() {
                field(entry.source.text.as_bytes());
            }
            for (route, file) in &entry.source.originals {
                field(route.as_bytes());
                field(file.text.as_bytes());
            }
        }
        format!("{:x}", hash.finalize())
    }

    /// Convert a logical source-map route and character column back into a
    /// byte position in the exact source snapshot used for compilation.
    pub fn test_frame(&self, entry: &SourceEntry) -> Option<(PathBuf, usize)> {
        for s in &self.test_sources {
            let file = if s.source.originals.is_empty() {
                if s.route != entry.file {
                    continue;
                }
                &s.source
            } else {
                let prefix = if s.package.is_some() {
                    s.route.strip_suffix("src/lib.pr").unwrap_or("")
                } else {
                    ""
                };
                let Some(route) = entry.file.strip_prefix(prefix) else {
                    continue;
                };
                let Some((_, file)) = s.source.originals.iter().find(|(path, _)| path == route)
                else {
                    continue;
                };
                file
            };
            let mut lines = file.text.split_inclusive('\n');
            let offset = lines
                .by_ref()
                .take(entry.pr_line.checked_sub(1)?)
                .map(str::len)
                .sum::<usize>();
            let line = lines.next()?;
            let column = line.char_indices().nth(entry.pr_col.checked_sub(1)?)?.0;
            return Some((file.path.clone(), offset + column));
        }
        None
    }

    /// Lune returns the shrunken generator row. Decode it against the same
    /// deterministic domains as the reference evaluator, after bounds checks.
    pub fn test_property_inputs(
        &self,
        index: usize,
        seed: u64,
        row: &[usize],
    ) -> Option<serde_json::Value> {
        let params = self.tests.get(index)?.params.as_ref()?;
        property::Cases::new(self, params, seed).inputs_json(self, params, row)
    }
}
