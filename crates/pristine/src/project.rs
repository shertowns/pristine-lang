//! Compile one source module per resolved package. Aliases belong to the
//! declaring package. Internal symbols are allocated in dependency order.
use super::*;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct SourceFile {
    pub path: PathBuf,
    pub text: String,
}

impl SourceFile {
    fn load(path: PathBuf) -> std::result::Result<Arc<Self>, InputError> {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| InputError::Load(format!("{}: {e}", path.display())))?;
        Ok(Arc::new(Self { path, text }))
    }
}

pub(super) struct GeneratedSource {
    path: String,
    source: Arc<SourceFile>,
    line_starts: Vec<usize>,
}

impl GeneratedSource {
    fn new(path: String, source: Arc<SourceFile>) -> Self {
        let line_starts = std::iter::once(0)
            .chain(source.text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Self { path, source, line_starts }
    }

    pub(super) fn location(&self, byte: usize) -> String {
        let line = self.line_starts.partition_point(|&start| start <= byte);
        match self.source.text.get(self.line_starts[line - 1]..byte) {
            Some(prefix) => format!("{}:{line}:{} at byte {byte}", self.path, prefix.chars().count() + 1),
            None => format!("{} at byte {byte}", self.path),
        }
    }
}

impl Diagnostic {
    pub(super) fn at(mut self, source: &Option<Arc<SourceFile>>) -> Self {
        if self.source.is_none() {
            self.source.clone_from(source);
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

struct Build<'a> {
    aliases: BTreeMap<PathBuf, HashMap<String, generic::Alias>>,
    graph: &'a packages::Resolution,
    exports: BTreeMap<PathBuf, Exports>,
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
        let source = SourceFile::load(directory.join("src/lib.pr"))?;
        let route = &self.output.source_routes[&source.path];
        self.output.generated_sources.insert(source.path.clone(),
            GeneratedSource::new(format!("{root_id}/{route}"), source.clone()));
        let located = |d: Diagnostic| InputError::Source(d.at(&Some(source.clone())));
        let aliases = package
            .dependencies
            .iter()
            .flat_map(|(dep, path)| {
                self.aliases[path]
                    .iter()
                    .map(move |(name, alias)| ((dep.clone(), name.clone()), *alias))
            })
            .collect();
        let (mut module, declarations) = parse::module_at(
            &source.text,
            self.output.declarations.len(),
            self.exports.len(),
            std::mem::take(&mut self.output.applied),
            &aliases,
            Some(&source.path),
        )
        .map_err(located)?;
        if module.functions.iter().any(|f| f.native) {
            let native = native::review(&self.graph.root, directory, &source, package.realm, &module.functions, &module.applied).map_err(InputError::Load)?;
            self.output.native_modules.insert(source.path.clone(), native);
            module.has_scopes = true;
        }
        let mut imports = HashMap::new();
        let mut constants = HashMap::new();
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
            let conflicts_with_type = matches!(export, Export::Constant(_))
                && (module.aliases.contains_key(&name.text)
                    || module.declarations.iter().any(|d| d.name.text == name.text));
            if imports.contains_key(&name.text) || constants.contains_key(&name.text) || conflicts_with_type {
                return Err(located(error(
                    "E0202",
                    name.span,
                    "duplicate imported name",
                )));
            }
            match export {
                Export::Function(signature) => { imports.insert(name.text, signature.clone()); }
                Export::Constant(constant) => { constants.insert(name.text, constant.clone()); }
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
        check::module(
            &mut module,
            imports,
            constants,
            &prefix,
            &self.output.declarations,
            Some(&package.capabilities),
            package.realm,
        )
        .map_err(located)?;
        let mut exports = HashMap::new();
        for f in &mut module.functions {
            if &f.name.text[prefix.len()..] == "init" {
                self.output.initializers.insert(source.path.clone(), f.name.text.clone());
            }
            exports.insert(
                f.name.text[prefix.len()..].to_owned(),
                f.public.then(|| Export::Function(check::Signature::imported(f))),
            );
            f.public &= root;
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
        self.output.has_ui |= module.has_ui;
        self.output.has_analytics |= module.has_analytics;
        self.output.has_asset_types |= module.has_asset_types;
        self.output.right_shifts.append(&mut module.right_shifts);
        self.output.has_spatial |= module.has_spatial;
        self.output.has_engine |= module.has_engine;
        self.output.remote_uses.append(&mut module.remote_uses);
        self.output.has_scopes |= module.has_scopes;
        if root {
            self.output.decoders = std::mem::take(&mut module.decoders);
            self.output.factories = std::mem::take(&mut module.factories);
            self.output.marketplace_authorized = package.capabilities.contains(&Effect::Io("marketplace"));
            self.output.store_authorized = package.realm == packages::Realm::Server
                && [Effect::Io("datastore"), Effect::Yields].iter().all(|e| package.capabilities.contains(e));
        }
        if root && package.capabilities.contains(&Effect::Io("remotes")) {
            self.output.transport_realm = Some(package.realm);
        }
        for mut remote in module.remotes {
            remote.source = Some(source.clone());
            if self.output.remotes.iter().any(|r| r.name.text == remote.name.text) {
                return Err(located(error("E0202", remote.name.span, "duplicate remote endpoint name in project")));
            }
            self.output.remotes.push(remote);
        }
        self.output.serves.extend(module.serves);
        self.output.functions.extend(module.functions);
        self.output.applied = module.applied;
        let first = self.output.declarations.len();
        self.output.declarations.extend(module.declarations);
        self.declaration_ranges
            .insert(directory.to_owned(), first..self.output.declarations.len());
        self.output.tests.extend(module.tests);
        // Hash exactly the source snapshot and resolved imports used by this build,
        // including packages that export only types.
        self.output.proof_inputs.add(format!("{package:?}").as_bytes());
        self.output.proof_inputs.add(source.text.as_bytes());
        if package.verify {
            self.output.verify_package(offset).map_err(InputError::Verification)?;
        }
        self.aliases.insert(directory.to_owned(), module.aliases);
        self.exports.insert(directory.to_owned(), exports);
        Ok(())
    }
}

/// A file is standalone. A directory explicitly selects its resolved graph.
pub fn compile_input(path: &Path) -> BuildResult<Module> {
    if !path.is_dir() {
        let source = SourceFile::load(path.to_owned())?;
        let mut module =
            compile_source(&source.text, Some(&source.path)).map_err(|d| InputError::Source(d.at(&Some(source.clone()))))?;
        for f in &mut module.functions {
            f.source = Some(source.clone());
        }
        for t in &mut module.tests {
            t.source = Some(source.clone());
        }
        return Ok(module);
    }
    let graph = packages::resolve(path, false).map_err(InputError::Load)?;
    Ok(compile_graph(&graph)?.0)
}

pub(crate) fn compile_graph(
    graph: &packages::Resolution,
) -> BuildResult<(Module, BTreeMap<PathBuf, std::ops::Range<usize>>)> {
    let mut build = Build {
        graph,
        declaration_ranges: Default::default(),
        aliases: Default::default(),
        exports: BTreeMap::new(),
        output: Module {
            project: true,
            ..Default::default()
        },
    };
    build.output.proof_inputs.add(b"project");
    build.output.proof_inputs.add(graph.root.as_os_str().as_encoded_bytes());
    let root = &graph.packages[&graph.root];
    let realm = match root.realm {
        packages::Realm::Server => "server",
        packages::Realm::Client => "client",
        packages::Realm::Plugin => "plugin",
        packages::Realm::Shared => "shared",
    };
    guarantees::source_names(graph, &graph.root, String::new(), &mut build.output.source_routes, &mut Vec::new());
    build.package(&graph.root, &format!("{realm}/{}", root.name))?;
    if !build.output.serves.is_empty() {
        for (dir, ids) in &build.declaration_ranges {
            let file = &build.output.source_routes[&dir.join("src/lib.pr")];
            build.output.serve_type_sources.extend(ids.clone().map(|id| (id, file.clone())));
        }
    }
    build.output.assets = contracts::Assets::resolve(&mut build.output, Some(&graph.root)).map_err(InputError::Source)?;
    if let Some(config) = &root.store {
        build.output.configure_store(&graph.root, config, root.release).map_err(InputError::Load)?;
    }
    build.output.release = root.release;
    for binding in &build.output.serves {
        if !build.output.remotes.iter().any(|r| r.request == binding.request && r.name.text == binding.endpoint.text) {
            return Err(InputError::Load(format!("unknown served remote {}", binding.endpoint.text)));
        }
        if matches!(binding.backend, serve::Backend::Store { .. }) && build.output.store_binding.is_none() {
            return Err(InputError::Load("durable serve requires a configured [store]".into()));
        }
    }
    Ok((build.output, build.declaration_ranges))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_location_handles_synthetic_offsets() {
        let source = Arc::new(SourceFile { path: "real.pr".into(), text: "雪\n".into() });
        let file = GeneratedSource::new("logical.pr".into(), source);
        assert_eq!(file.location(1), "logical.pr at byte 1");
        assert_eq!(file.location(99), "logical.pr at byte 99");
        assert_eq!(file.location(4), "logical.pr:2:1 at byte 4");
    }
}
