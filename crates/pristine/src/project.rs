//! Compile one source module per resolved package. Aliases belong to the
//! declaring package. Internal symbols are allocated in dependency order.
use super::*;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Default user-owned cache for local test and proof results.
pub fn user_cache_dir() -> Option<PathBuf> {
    let absolute = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = absolute("XDG_CACHE_HOME").or_else(|| {
        if cfg!(windows) {
            absolute("LOCALAPPDATA")
        } else {
            absolute("HOME").map(|p| {
                p.join(if cfg!(target_os = "macos") {
                    "Library/Caches"
                } else {
                    ".cache"
                })
            })
        }
    })?;
    Some(base.join("pristine"))
}

#[derive(Debug, Clone)]
pub(crate) struct SourceSegment {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) file: Arc<SourceFile>,
    pub(crate) file_offset: usize,
    pub(crate) file_id: usize,
    pub(crate) relative_route: String,
}

#[derive(Debug)]
pub struct SourceFile {
    pub path: PathBuf,
    pub text: String,
    pub(crate) segments: Vec<SourceSegment>,
    // Keep originals for replay, including empty modules and mod declarations
    // that disappear from the flattened source.
    pub(crate) originals: Vec<(String, Arc<SourceFile>)>,
}

impl SourceFile {
    fn load(path: PathBuf) -> std::result::Result<Arc<Self>, InputError> {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| InputError::Load(format!("{}: {e}", path.display())))?;
        Ok(Arc::new(Self {
            path,
            text,
            segments: Vec::new(),
            originals: Vec::new(),
        }))
    }

    /// Load an entry `.pr` file and recursively inline any top-level `mod name;`
    /// declarations while recording exact per-file span mappings.
    fn load_crate(entry_path: PathBuf, entry_route: &str) -> BuildResult<Arc<Self>> {
        let root = Self::load(entry_path.clone())?;
        let mods = parse::top_level_mods(&root.text)
            .map_err(|d| InputError::Source(d.at(&Some(root.clone()))))?;
        if mods.is_empty() {
            return Ok(root);
        }
        let mut loaded = std::collections::HashSet::new();
        if let Ok(canon) = std::fs::canonicalize(&entry_path) {
            loaded.insert(canon);
        }
        let mut combined = String::new();
        let mut segments = Vec::new();
        let mut originals = Vec::new();
        let mut next_id = 0usize;
        fn push_slice(
            file: &Arc<SourceFile>,
            file_id: usize,
            route: &str,
            slice_start: usize,
            slice_end: usize,
            combined: &mut String,
            segments: &mut Vec<SourceSegment>,
        ) {
            if slice_end <= slice_start {
                return;
            }
            let start = combined.len();
            combined.push_str(&file.text[slice_start..slice_end]);
            let end = combined.len();
            segments.push(SourceSegment {
                start,
                end,
                file: file.clone(),
                file_offset: slice_start,
                file_id,
                relative_route: route.to_owned(),
            });
        }
        #[allow(clippy::too_many_arguments)]
        fn expand(
            file: Arc<SourceFile>,
            route: &str,
            is_entry: bool,
            loaded: &mut std::collections::HashSet<PathBuf>,
            combined: &mut String,
            segments: &mut Vec<SourceSegment>,
            next_id: &mut usize,
            originals: &mut Vec<(String, Arc<SourceFile>)>,
        ) -> BuildResult<()> {
            originals.push((route.into(), file.clone()));
            let file_id = *next_id;
            *next_id += 1;
            let mods = parse::top_level_mods(&file.text)
                .map_err(|d| InputError::Source(d.at(&Some(file.clone()))))?;
            let stem = file.path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let is_dir_root = is_entry || stem == "lib" || stem == "mod";
            let search_dir = if is_dir_root {
                file.path
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."))
            } else {
                file.path.with_extension("")
            };
            let route_dir = if is_dir_root {
                route.rsplit_once('/').map_or("", |(d, _)| d)
            } else {
                route.strip_suffix(".pr").unwrap_or(route)
            };
            let mut cursor = 0usize;
            for (mod_name, decl_span, name_span) in mods {
                push_slice(
                    &file,
                    file_id,
                    route,
                    cursor,
                    decl_span.start,
                    combined,
                    segments,
                );
                let file_cand = search_dir.join(format!("{mod_name}.pr"));
                let dir_cand = search_dir.join(&mod_name).join("mod.pr");
                let has_file = file_cand.is_file();
                let has_dir = dir_cand.is_file();
                let (child_path, child_route) = match (has_file, has_dir) {
                    (true, true) => {
                        return Err(InputError::Source(
                            error(
                                "E0401",
                                name_span,
                                format!(
                                    "ambiguous module '{mod_name}': both {mod_name}.pr and {mod_name}/mod.pr exist"
                                ),
                            )
                            .at(&Some(file.clone())),
                        ));
                    }
                    (false, false) => {
                        return Err(InputError::Source(
                            error(
                                "E0401",
                                name_span,
                                format!(
                                    "module '{mod_name}' not found (expected {mod_name}.pr or {mod_name}/mod.pr)"
                                ),
                            )
                            .at(&Some(file.clone())),
                        ));
                    }
                    (true, false) => (
                        file_cand,
                        if route_dir.is_empty() {
                            format!("{mod_name}.pr")
                        } else {
                            format!("{route_dir}/{mod_name}.pr")
                        },
                    ),
                    (false, true) => (
                        dir_cand,
                        if route_dir.is_empty() {
                            format!("{mod_name}/mod.pr")
                        } else {
                            format!("{route_dir}/{mod_name}/mod.pr")
                        },
                    ),
                };
                let canon =
                    std::fs::canonicalize(&child_path).unwrap_or_else(|_| child_path.clone());
                if !loaded.insert(canon) {
                    return Err(InputError::Source(
                        error(
                            "E0401",
                            name_span,
                            format!("duplicate or cyclic module '{mod_name}'"),
                        )
                        .at(&Some(file.clone())),
                    ));
                }
                if !combined.is_empty() && !combined.ends_with('\n') {
                    combined.push('\n');
                }
                let child_file = SourceFile::load(child_path)?;
                expand(
                    child_file,
                    &child_route,
                    false,
                    loaded,
                    combined,
                    segments,
                    next_id,
                    originals,
                )?;
                if !combined.is_empty() && !combined.ends_with('\n') {
                    combined.push('\n');
                }
                cursor = decl_span.end;
            }
            push_slice(
                &file,
                file_id,
                route,
                cursor,
                file.text.len(),
                combined,
                segments,
            );
            Ok(())
        }
        expand(
            root,
            entry_route,
            true,
            &mut loaded,
            &mut combined,
            &mut segments,
            &mut next_id,
            &mut originals,
        )?;
        Ok(Arc::new(Self {
            path: entry_path,
            text: combined,
            segments,
            originals,
        }))
    }

    pub(crate) fn resolve(&self, span: Span) -> Option<(Arc<SourceFile>, Span)> {
        self.resolve_with_route(span)
            .map(|(file, resolved, _)| (file, resolved))
    }

    pub(crate) fn resolve_with_route(&self, span: Span) -> Option<(Arc<SourceFile>, Span, String)> {
        if self.segments.is_empty() {
            return None;
        }
        let idx = self.segments.partition_point(|seg| seg.end <= span.start);
        let seg = self.segments.get(idx).or_else(|| self.segments.last())?;
        let start = if span.start >= seg.start && span.start <= seg.end {
            seg.file_offset + (span.start - seg.start)
        } else {
            seg.file_offset + (seg.end - seg.start)
        };
        let end = if span.end >= seg.start && span.end <= seg.end {
            seg.file_offset + (span.end - seg.start)
        } else {
            (seg.file_offset + (seg.end - seg.start)).max(start)
        };
        Some((
            seg.file.clone(),
            Span { start, end },
            seg.relative_route.clone(),
        ))
    }

    pub(crate) fn file_id_at(&self, byte: usize) -> usize {
        if self.segments.is_empty() {
            return 0;
        }
        let idx = self.segments.partition_point(|seg| seg.end <= byte);
        self.segments
            .get(idx)
            .or_else(|| self.segments.last())
            .map_or(0, |seg| seg.file_id)
    }
}

struct GeneratedSegment {
    start: usize,
    end: usize,
    file_offset: usize,
    path: String,
    source: Arc<SourceFile>,
    line_starts: Vec<usize>,
}

pub(super) struct GeneratedSource {
    path: String,
    source: Arc<SourceFile>,
    line_starts: Vec<usize>,
    segments: Vec<GeneratedSegment>,
}

impl GeneratedSource {
    fn line_starts(text: &str) -> Vec<usize> {
        std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect()
    }

    fn new(path: String, source: Arc<SourceFile>) -> Self {
        let line_starts = Self::line_starts(&source.text);
        let prefix = path.strip_suffix("src/lib.pr").unwrap_or("");
        let segments = source
            .segments
            .iter()
            .map(|seg| GeneratedSegment {
                start: seg.start,
                end: seg.end,
                file_offset: seg.file_offset,
                path: format!("{prefix}{}", seg.relative_route),
                source: seg.file.clone(),
                line_starts: Self::line_starts(&seg.file.text),
            })
            .collect();
        Self {
            path,
            source,
            line_starts,
            segments,
        }
    }

    fn format_in(path: &str, text: &str, line_starts: &[usize], byte: usize) -> String {
        let line = line_starts.partition_point(|&start| start <= byte);
        match text.get(line_starts[line - 1]..byte) {
            Some(prefix) => format!(
                "{path}:{line}:{} at byte {byte}",
                prefix.chars().count() + 1
            ),
            None => format!("{path} at byte {byte}"),
        }
    }

    fn resolve_segment(&self, byte: usize) -> (&str, &str, &[usize], usize) {
        if !self.segments.is_empty() {
            let idx = self.segments.partition_point(|seg| seg.end <= byte);
            if let Some(seg) = self.segments.get(idx) {
                if byte >= seg.start && byte <= seg.end {
                    let real = seg.file_offset + (byte - seg.start);
                    return (
                        seg.path.as_str(),
                        seg.source.text.as_str(),
                        seg.line_starts.as_slice(),
                        real,
                    );
                }
            }
        }
        (
            self.path.as_str(),
            self.source.text.as_str(),
            self.line_starts.as_slice(),
            byte,
        )
    }

    pub(super) fn location_parts(&self, byte: usize) -> (String, usize, usize) {
        let (path, text, line_starts, offset) = self.resolve_segment(byte);
        let clamped = offset.min(text.len());
        let line = line_starts
            .partition_point(|&start| start <= clamped)
            .max(1);
        let col = text
            .get(line_starts[line - 1]..clamped)
            .map_or(1, |prefix| prefix.chars().count() + 1);
        (path.to_owned(), line, col)
    }

    pub(super) fn location(&self, byte: usize) -> String {
        let (path, text, line_starts, offset) = self.resolve_segment(byte);
        Self::format_in(path, text, line_starts, offset)
    }
}

impl Diagnostic {
    fn attach_source(&mut self, src: &Arc<SourceFile>) {
        if self.source.is_none() {
            if let Some((real_file, real_span)) = src.resolve(self.span) {
                // A move and its subsequent use share a lexical source file.
                if let Some(DiagnosticFacts::Ownership {
                    prior_move: Some(previous),
                    ..
                }) = self.facts.as_deref_mut()
                {
                    if let Some((_, local)) = src.resolve(*previous) {
                        *previous = local;
                    }
                }
                self.source = Some(real_file);
                self.span = real_span;
            } else {
                self.source = Some(src.clone());
            }
        }
        for note in &mut self.attached {
            note.attach_source(src);
        }
        for peer in &mut self.peers {
            peer.attach_source(src);
        }
    }

    pub(super) fn at(mut self, source: &Option<Arc<SourceFile>>) -> Self {
        if let Some(src) = source {
            self.attach_source(src);
        }
        self
    }
}

pub enum InputError {
    Load(String),
    Source(Diagnostic),
    Verification(Box<verify::Report>),
}

type BuildResult<T> = std::result::Result<T, InputError>;
enum Export {
    Function(check::Signature),
    Constant(constants::Constant),
}
type Exports = HashMap<String, Option<Export>>;

#[derive(Clone, Copy)]
pub(super) enum TypeBinding {
    Alias(generic::Alias),
    Enum(usize),
    Request(Type),
}

struct Build<'a> {
    declared_types: BTreeMap<PathBuf, HashMap<String, TypeBinding>>,
    graph: &'a packages::Resolution,
    exports: BTreeMap<PathBuf, Exports>,
    function_symbols: std::collections::HashSet<String>,
    address_taken: std::collections::HashSet<String>,
    output: Module,
    declaration_ranges: BTreeMap<PathBuf, std::ops::Range<usize>>,
}

impl Build<'_> {
    fn package(&mut self, directory: &Path, root_id: &str) -> BuildResult<()> {
        if self.exports.contains_key(directory) {
            return Ok(());
        }
        let package = &self.graph.packages[directory];
        for dep in package.dependencies.values() {
            self.package(dep, root_id)?;
        }
        let path = directory.join("src/lib.pr");
        let source = match package.embedded_source {
            Some(text) => Arc::new(SourceFile {
                path,
                text: text.into(),
                segments: Vec::new(),
                originals: Vec::new(),
            }),
            None => SourceFile::load_crate(path, "src/lib.pr")?,
        };
        let route = &self.output.source_routes[&source.path];
        self.output.test_sources.push(
            test_runner::Source::package(
                source.clone(),
                package,
                self.graph,
                &self.output.source_routes,
            )
            .map_err(InputError::Load)?,
        );
        self.output.generated_sources.insert(
            source.path.clone(),
            GeneratedSource::new(format!("{root_id}/{route}"), source.clone()),
        );
        let located = |d: Diagnostic| InputError::Source(d.at(&Some(source.clone())));
        let available = package
            .dependencies
            .iter()
            .flat_map(|(dep, path)| {
                self.declared_types[path]
                    .iter()
                    .map(move |(name, binding)| ((dep.clone(), name.clone()), *binding))
            })
            .collect();
        let (mut module, declarations) = parse::module_at(
            &source.text,
            self.output.declarations.len(),
            self.exports.len(),
            std::mem::take(&mut self.output.applied),
            &available,
            Some(&source),
        )
        .map_err(located)?;
        let mut imports = HashMap::new();
        let mut constants = HashMap::new();
        let mut import_origins: HashMap<String, (String, usize)> = HashMap::new();
        for (alias, name) in declarations {
            let path = package.dependencies.get(&alias.text).ok_or_else(|| {
                located(error(
                    "E0401",
                    alias.span,
                    format!("unknown dependency '{}'", alias.text),
                ))
            })?;
            let export = self.exports[path]
                .get(&name.text)
                .ok_or_else(|| {
                    located(error(
                        "E0401",
                        name.span,
                        format!("unknown value '{}' in '{}'", name.text, alias.text),
                    ))
                })?
                .as_ref()
                .ok_or_else(|| {
                    located(error(
                        "E0402",
                        name.span,
                        format!("value '{}' in '{}' is private", name.text, alias.text),
                    ))
                })?;
            let file_id = source.file_id_at(name.span.start);
            let conflicts_with_type = match export {
                Export::Constant(_) => {
                    module.declared_types.contains_key(&name.text)
                        || module.imported_enums.contains_key(&name.text)
                        || module.declarations.iter().any(|d| d.name.text == name.text)
                }
                Export::Function(_) => module.has_enum_binding(&name.text),
            };
            if imports.contains_key(&name.text)
                || constants.contains_key(&name.text)
                || conflicts_with_type
            {
                let same_from_other_file = !conflicts_with_type
                    && import_origins
                        .get(&name.text)
                        .is_some_and(|(a, f)| a == &alias.text && *f != file_id);
                if same_from_other_file {
                    continue;
                }
                return Err(located(error(
                    "E0202",
                    name.span,
                    "duplicate imported name",
                )));
            }
            import_origins.insert(name.text.clone(), (alias.text, file_id));
            match export {
                Export::Function(signature) => {
                    imports.insert(name.text, signature.clone());
                }
                Export::Constant(constant) => {
                    constants.insert(name.text, constant.clone());
                }
            }
        }
        let root = directory == self.graph.root;
        // A source identifier cannot start with a digit. Root symbols keep
        // their API spelling and can never collide with dependency symbols.
        let prefix = if root {
            String::new()
        } else {
            format!("{}_", self.exports.len())
        };
        // Imports and bootstrap lookup use source names, even when checking
        // allocates a different internal symbol for a private declaration.
        let names: Vec<_> = module
            .functions
            .iter()
            .map(|f| f.name.text.clone())
            .collect();
        let address_taken = check::module(
            &mut module,
            imports,
            constants,
            &prefix,
            &self.output.declarations,
            Some(&package.capabilities),
            package.realm,
            Some(&source),
            &mut self.function_symbols,
        )
        .map_err(located)?;
        self.address_taken.extend(address_taken);
        let mut exports = HashMap::new();
        for (f, name) in module.functions.iter_mut().zip(names) {
            if name == "init" {
                // A dependency initializer is reachable without an import or
                // call. Charge the root for its own and all latent operations.
                let root = &self.graph.packages[&self.graph.root];
                check::check_capabilities(
                    &f.effects.authority,
                    Some(&root.capabilities),
                    f.name.span,
                )
                .map_err(located)?;
                self.output
                    .initializers
                    .insert(source.path.clone(), f.name.text.clone());
            }
            exports.insert(
                name,
                f.public
                    .then(|| Export::Function(check::Signature::imported(f))),
            );
            f.emission = if package.embedded_source.is_some() || !f.public {
                Emission::OnUse
            } else if root {
                Emission::Always
            } else {
                Emission::Linked
            };
            f.public &= root;
            f.checked_entry = package.verify;
            f.source = Some(source.clone());
        }
        for constant in module.constants.drain(..) {
            exports.insert(
                constant.name.text.clone(),
                constant.public.then(|| Export::Constant(constant.clone())),
            );
            if root && constant.public {
                self.output.constants.push(constant);
            }
        }
        for t in &mut module.tests {
            t.source = Some(source.clone());
        }

        let offset = self.output.functions.len();
        self.output
            .order
            .extend(module.order.into_iter().map(|idx| idx + offset));
        self.output.has_realm |= module.has_realm;
        self.output.features.merge(module.features);
        self.output.test_features.merge(module.test_features);
        self.output.has_asset_types |= module.has_asset_types;
        if root {
            self.output.root_realm = package.realm;
            if package.capabilities.contains(&Effect::Io("remotes")) {
                self.output.transport_realm = Some(package.realm);
            }
        }
        for mut remote in module.remotes {
            remote.source = Some(source.clone());
            if self
                .output
                .remotes
                .iter()
                .any(|r| r.name.text == remote.name.text)
            {
                return Err(located(error(
                    "E0202",
                    remote.name.span,
                    "duplicate remote endpoint name in project",
                )));
            }
            self.output.remotes.push(remote);
        }
        self.output.functions.extend(module.functions);
        self.output.applied = module.applied;
        let first = self.output.declarations.len();
        self.output.declarations.extend(module.declarations);
        self.declaration_ranges
            .insert(directory.to_owned(), first..self.output.declarations.len());
        // Dependency model definitions are checked in their own package.
        // Only the root's names are exposed to the explorer.
        if root {
            self.output.models = module.models;
        }
        self.output.tests.extend(module.tests);
        // Hash exactly the source snapshot and resolved imports used by this build,
        // including packages that export only types.
        self.output
            .proof_inputs
            .add(format!("{package:?}").as_bytes());
        self.output.proof_inputs.add(source.text.as_bytes());
        self.declared_types
            .insert(directory.to_owned(), module.declared_types);
        self.exports.insert(directory.to_owned(), exports);
        Ok(())
    }
}

/// A file is standalone. A directory explicitly selects its resolved graph.
pub fn compile_input(path: &Path) -> BuildResult<Module> {
    compile_with_mode(path, packages::ResolveMode::Update)
}

/// Check the same source graph for analysis without publishing a lockfile.
pub fn inspect_input(path: &Path) -> BuildResult<Module> {
    compile_with_mode(path, packages::ResolveMode::Inspect)
}

fn compile_with_mode(path: &Path, mode: packages::ResolveMode) -> BuildResult<Module> {
    if !path.is_dir() {
        let route = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("main.pr");
        let source = SourceFile::load_crate(path.to_owned(), route)?;
        let mut module = compile_source(&source.text, Some(&source))
            .map_err(|d| InputError::Source(d.at(&Some(source.clone()))))?;
        for f in module
            .functions
            .iter_mut()
            .chain(module.templates.iter_mut().map(|(_, f)| f))
        {
            f.source = Some(source.clone());
        }
        for t in &mut module.tests {
            t.source = Some(source.clone());
        }
        module
            .test_sources
            .push(test_runner::Source::standalone(source));
        return Ok(module);
    }
    let graph = packages::resolve_graph(path, mode).map_err(InputError::Load)?;
    Ok(compile_graph(&graph)?.0)
}

fn source_names(
    graph: &packages::Resolution,
    dir: &Path,
    prefix: String,
    names: &mut BTreeMap<PathBuf, String>,
) {
    if names.contains_key(&dir.join("src/lib.pr")) {
        return;
    }
    names.insert(dir.join("src/lib.pr"), format!("{prefix}src/lib.pr"));
    for (alias, path) in &graph.packages[dir].dependencies {
        source_names(graph, path, format!("{prefix}{alias}/"), names);
    }
}

pub(crate) fn compile_graph(
    graph: &packages::Resolution,
) -> BuildResult<(Module, BTreeMap<PathBuf, std::ops::Range<usize>>)> {
    let mut build = Build {
        graph,
        declaration_ranges: Default::default(),
        declared_types: Default::default(),
        exports: BTreeMap::new(),
        function_symbols: Default::default(),
        address_taken: Default::default(),
        output: Module {
            project: true,
            ..Default::default()
        },
    };
    build.output.proof_inputs.add(b"project");
    build
        .output
        .proof_inputs
        .add(graph.root.as_os_str().as_encoded_bytes());
    let root = &graph.packages[&graph.root];
    source_names(
        graph,
        &graph.root,
        String::new(),
        &mut build.output.source_routes,
    );
    build.package(&graph.root, &root.logical_id())?;
    build.output.set_argument_guards(&build.address_taken);
    specialize::lower(&mut build.output).map_err(InputError::Source)?;
    build.output.remote_uses = build.output.linked_remote_uses();
    build
        .output
        .verify_packages()
        .map_err(InputError::Verification)?;
    build.output.assets = contracts::Assets::resolve(&mut build.output, Some(&graph.root))
        .map_err(InputError::Source)?;
    build.output.release = root.release;
    Ok((build.output, build.declaration_ranges))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_location_handles_synthetic_offsets() {
        let source = Arc::new(SourceFile {
            path: "real.pr".into(),
            text: "雪\n".into(),
            segments: Vec::new(),
            originals: Vec::new(),
        });
        let file = GeneratedSource::new("logical.pr".into(), source);
        assert_eq!(file.location(1), "logical.pr at byte 1");
        assert_eq!(file.location(99), "logical.pr at byte 99");
        assert_eq!(file.location(4), "logical.pr:2:1 at byte 4");
    }
}
