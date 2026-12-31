//! Offline linker for a resolved Rojo place. Source markers identify slots,
//! never their realm, location, ClassName, or execution context.
use crate::packages::{self, Realm};
use crate::project::{compile_graph, InputError};
use crate::{strings::luau_literal, EmitOptions, Module, Type};
use roxmltree::{Document, Node};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;

mod chunks;
mod live;
mod sourcemap;

type Result<T> = std::result::Result<T, String>;
type Element<'a> = Node<'a, 'a>;

const CHUNK_PREFIX: &str = "__Pristine_";

pub(crate) fn chunk_name(index: usize) -> String {
    format!("{CHUNK_PREFIX}{index:03}")
}

fn is_chunk_name(name: &str) -> bool {
    name.strip_prefix(CHUNK_PREFIX)
        .and_then(|suffix| suffix.parse::<usize>().ok())
        .is_some_and(|index| index > 0 && name == chunk_name(index))
}

pub(crate) struct Part<'a> {
    pub source: PathBuf,
    embedded: &'a BTreeSet<PathBuf>,
    pub root: bool,
    realm: Realm,
    dev_blocked_wait_ms: Option<std::num::NonZeroU32>,
    name: &'a str,
    requires: Vec<&'a str>,
    declarations: Vec<Range<usize>>,
}

impl<'a> Part<'a> {
    pub fn includes_source(&self, path: &Path) -> bool {
        path == self.source || (self.root && self.embedded.contains(path))
    }

    pub fn has_declaration(&self, id: Type) -> bool {
        matches!(id, Type::Nominal(n) if self.declarations.iter().any(|r| r.contains(&n)))
    }

    pub fn write_prelude(&self, code: &mut String, analytics: bool) {
        if self.root {
            code.push_str(include_str!("nominal_state.luau"));
            code.push_str(include_str!("maps_state.luau"));
            code.push_str(include_str!("atom_state.luau"));
            code.push_str("local atom_watchers = setmetatable({} :: {[any]: {[any]: () -> ()}}, {__mode = \"k\"})\n");
            code.push_str(&crate::tasks::embedded_host(crate::tasks::Platform::Roblox));
            code.push_str("local realm_runtime = (function()\n");
            let realm_luau = include_str!("realm.luau");
            code.push_str(realm_luau.strip_prefix("--!strict\n").unwrap_or(realm_luau));
            code.push_str("\nend)()\n");
            code.push_str("local _in_actor: boolean = (_G :: any).__pristine_actor_vm == true\n");
            let bind = if self.realm == Realm::Server {
                "function(handler) if not _in_actor then game:BindToClose(function(_reason) handler() end) end end"
            } else {
                "nil"
            };
            let mut instrument = "nil";
            if let (Realm::Server, Some(ms)) = (self.realm, self.dev_blocked_wait_ms) {
                code.push_str(include_str!("realm_diagnostics.luau"));
                writeln!(code, "local instrument = blockedWaitDiagnostic({ms} / 1000, task.delay, task.cancel, warn)").unwrap();
                instrument = "instrument";
            }
            writeln!(code, "local realm = realm_runtime.new(task_runtime, task_enqueue, {bind}, function(fault) warn(realm_runtime.formatPanic(fault)) end, {instrument}, nil)").unwrap();
            code.push_str("local state = {functions = {} :: any, loaded = {} :: {[string]: boolean}, nominal_types = nominal_types, map_sizes = map_sizes, present_none = present_none, atom_values = atom_values, atom_watchers = atom_watchers, in_actor = _in_actor}\n");
            if self.realm == Realm::Server {
                if analytics {
                    code.push_str("state.analyticsService = function() return game:GetService('AnalyticsService') end\n");
                }
                code.push_str(
                    "state.playersService = function() return game:GetService('Players') end\n",
                );
            }
            code.push_str("state.task_state = task_state\nstate.realm = realm\nstate.formatPanic = realm_runtime.formatPanic\n");
        } else {
            code.push_str("return function(state: any)\n");
            let name = luau_literal(self.name);
            writeln!(
                code,
                "if state.loaded[{name}] then return end\nstate.loaded[{name}] = true"
            )
            .unwrap();
        }
    }

    pub fn write_requires(&self, code: &mut String) {
        for target in &self.requires {
            writeln!(code, "require({target})(state)").unwrap();
        }
    }
}

fn property<'a>(item: Element<'a>, key: &str) -> Option<Element<'a>> {
    item.children()
        .find(|c| c.has_tag_name("Properties"))?
        .children()
        .find(|p| p.attribute("name") == Some(key))
}

fn prop_text<'a>(item: Element<'a>, key: &str) -> Option<&'a str> {
    property(item, key).and_then(|p| p.text())
}

fn class(item: Element<'_>) -> &str {
    item.attribute("class").unwrap_or("")
}

struct Slot<'a> {
    service: String,
    path: String,
    class: String,
    context: String,
    enabled: bool,
    source: Element<'a>,
    marker: &'a str,
    children: BTreeMap<&'a str, Element<'a>>,
    ancestry: Vec<String>,
    starter: bool,
}

impl<'a> Slot<'a> {
    fn resolve(
        item: Element<'a>,
        source: Element<'a>,
        marker: &'a str,
        children: BTreeMap<&'a str, Element<'a>>,
    ) -> Result<Self> {
        let chain: Vec<_> = item
            .ancestors()
            .filter(|n| n.has_tag_name("Item"))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let service = class(chain[0]);
        if !matches!(
            service,
            "ServerScriptService"
                | "ServerStorage"
                | "ReplicatedStorage"
                | "ReplicatedFirst"
                | "StarterPlayer"
                | "StarterGui"
                | "StarterPack"
        ) || chain.len() < 2
        {
            return Err(format!("unsupported script ancestry in {service}"));
        }
        if chain[0]
            .parent()
            .unwrap()
            .children()
            .filter(|n| n.has_tag_name("Item") && class(*n) == service)
            .count()
            != 1
        {
            return Err(format!("ambiguous service {service}"));
        }
        let mut path = format!("game:GetService({})", luau_literal(service));
        let mut ancestry = vec![prop_text(chain[0], "Name").unwrap_or(service).to_owned()];
        for (index, node) in chain.iter().copied().enumerate() {
            for (key, ty) in [
                ("Name", "string"),
                ("RunContext", "token"),
                ("Enabled", "bool"),
                ("Disabled", "bool"),
                ("Sandboxed", "bool"),
                ("DefinesCapabilities", "bool"),
            ] {
                if property(node, key).is_some_and(|p| !p.has_tag_name(ty) || p.text().is_none()) {
                    return Err(format!("invalid {key} property at {path}"));
                }
            }
            if ["Sandboxed", "DefinesCapabilities"]
                .iter()
                .any(|prop| prop_text(node, prop).is_some_and(|v| v != "false"))
            {
                return Err(format!("unsupported capability sandbox at {path}"));
            }
            if index == 0 {
                continue;
            }
            let name = prop_text(node, "Name").ok_or("instance has no Name")?;
            ancestry.push(name.to_owned());
            if node
                .parent()
                .unwrap()
                .children()
                .filter(|n| n.has_tag_name("Item") && prop_text(*n, "Name") == Some(name))
                .count()
                != 1
            {
                return Err(format!("ambiguous child {name:?} in {path}"));
            }
            write!(path, ":WaitForChild({})", luau_literal(name)).unwrap();
            let player_container = service == "StarterPlayer"
                && index == 1
                && matches!(
                    class(node),
                    "StarterPlayerScripts" | "StarterCharacterScripts"
                );
            if index + 1 < chain.len() && class(node) != "Folder" && !player_container {
                return Err(format!("unsupported script ancestry at {path}"));
            }
        }
        let starter = matches!(service, "StarterGui" | "StarterPack")
            || (service == "StarterPlayer"
                && matches!(
                    class(chain[1]),
                    "StarterPlayerScripts" | "StarterCharacterScripts"
                ));
        Ok(Self {
            class: class(item).into(),
            context: prop_text(item, "RunContext").unwrap_or("0").into(),
            enabled: prop_text(item, "Disabled").unwrap_or("false") == "false"
                && prop_text(item, "Enabled").unwrap_or("true") == "true",
            path,
            source,
            marker,
            children,
            ancestry,
            service: service.into(),
            starter,
        })
    }

    fn linked(&self, code: String, children: Vec<(String, String)>) -> LinkedScript {
        LinkedScript {
            range: self.source.range(),
            ancestry: self.ancestry.clone(),
            marker: self.marker.to_owned(),
            original: self.source.text().unwrap_or_default().to_owned(),
            code,
            children,
            previous_children: self
                .children
                .iter()
                .map(|(&name, &node)| {
                    (
                        name.to_owned(),
                        prop_text(node, "Source").unwrap().to_owned(),
                    )
                })
                .collect(),
        }
    }

    fn server_only(&self) -> bool {
        matches!(
            self.service.as_str(),
            "ServerScriptService" | "ServerStorage"
        )
    }

    fn require_from(&self, realm: Realm) -> Result<&str> {
        if matches!(
            self.service.as_str(),
            "ReplicatedStorage" | "ReplicatedFirst"
        ) || (realm == Realm::Server && self.server_only())
        {
            Ok(&self.path)
        } else {
            Err(format!(
                "{realm:?} require target inaccessible at {}",
                self.path
            ))
        }
    }

    fn bootstrap(&self, realm: Realm) -> Result<()> {
        let runnable = match (realm, self.class.as_str(), self.context.as_str()) {
            (Realm::Server, "Script", "0" | "1") => self.service == "ServerScriptService",
            (Realm::Client, "LocalScript", "0") => {
                self.service == "ReplicatedFirst" || self.starter
            }
            (Realm::Client, "Script", "2") => matches!(
                self.service.as_str(),
                "ReplicatedStorage" | "ReplicatedFirst"
            ),
            _ => false,
        };
        if runnable && self.enabled {
            Ok(())
        } else {
            Err(format!(
                "{realm:?} bootstrap cannot execute once at {} ({} RunContext {}, enabled {})",
                self.path, self.class, self.context, self.enabled
            ))
        }
    }
}

fn validate_scene(document: &Document<'_>, scene: &crate::contracts::Scene) -> Result<()> {
    let path = scene.path.join("/");
    let mut parent = document.root_element();
    for (index, name) in scene.path.iter().enumerate() {
        let mut children = parent.children().filter(|n| {
            n.has_tag_name("Item")
                && if index == 0 {
                    class(*n) == name
                } else {
                    prop_text(*n, "Name") == Some(name)
                }
        });
        let child = children
            .next()
            .ok_or_else(|| format!("scene {path}: missing {name:?}"))?;
        if children.next().is_some() {
            return Err(format!("scene {path}: ambiguous {name:?}"));
        }
        if index + 1 == scene.path.len() && class(child) != scene.class.name() {
            return Err(format!(
                "scene {path}: expected {}, found {}",
                scene.class.name(),
                class(child)
            ));
        }
        if index > 0 && index + 1 < scene.path.len() && !matches!(class(child), "Folder" | "Model")
        {
            return Err(format!(
                "scene {path}: unreviewed ancestor {} at {name:?}",
                class(child)
            ));
        }
        parent = child;
    }
    Ok(())
}

fn served_event_slot(document: &Document<'_>, name: &str) -> Result<()> {
    let path = [
        ("ReplicatedStorage", "ReplicatedStorage"),
        ("Remotes", "Folder"),
        (name, "RemoteEvent"),
    ];
    let mut parent = document.root_element();
    for (instance, expected) in path {
        let mut matches = parent.children().filter(|n| {
            n.has_tag_name("Item")
                && if expected == "ReplicatedStorage" {
                    class(*n) == expected
                } else {
                    prop_text(*n, "Name") == Some(instance)
                }
        });
        let Some(child) = matches.next() else {
            return Err(format!(
                "serve {name}: missing {instance} in ReplicatedStorage.Remotes.{name}"
            ));
        };
        if class(child) != expected || matches.next().is_some() {
            return Err(format!(
                "serve {name}: expected exactly one {expected} named {instance}"
            ));
        }
        parent = child;
    }
    Ok(())
}

fn slots<'a>(
    document: &'a Document<'a>,
    namespace: Option<&str>,
) -> Result<(BTreeMap<String, Slot<'a>>, Slot<'a>)> {
    let mut modules = BTreeMap::new();
    let mut bootstrap = None;
    let mut managed = HashSet::new();
    for node in document.descendants().filter(|n| n.has_tag_name("Item")) {
        if managed.remove(&node.id()) {
            continue;
        }
        let Some(source) = property(node, "Source") else {
            continue;
        };
        let Some(marker) = live::marker(source.text().unwrap_or_default())
            .map_err(|why| format!("{}: {why}", prop_text(node, "Name").unwrap_or(class(node))))?
        else {
            continue;
        };
        let (kind, argument) = marker.split_once(' ').unwrap_or((marker, ""));
        // Descendants follow their parent in document order. Only chunks
        // validated as direct children of their owning module can be skipped.
        if kind == "chunk" {
            return Err(format!(
                "unrecognized Pristine chunk outside its module: {marker}"
            ));
        }
        let children = if kind == "module" && !argument.is_empty() {
            let children = chunks::managed_children(node, marker)?;
            managed.extend(children.values().map(|child| child.id()));
            children
        } else {
            BTreeMap::new()
        };
        let name = match (kind, namespace) {
            ("bootstrap", Some(realm)) => {
                if !matches!(argument, "client" | "server") {
                    return Err(
                        "two-realm builds require bootstrap server and bootstrap client markers"
                            .into(),
                    );
                }
                if argument != realm {
                    continue;
                }
                ""
            }
            ("module", Some(realm)) => {
                let (owner, name) = argument
                    .split_once('/')
                    .ok_or("two-realm module markers require server/ or client/")?;
                if !matches!(owner, "client" | "server") || name.is_empty() {
                    return Err(format!("invalid two-realm module slot {argument}"));
                }
                if owner != realm {
                    continue;
                }
                name
            }
            ("bootstrap", None) if argument.is_empty() => "",
            ("module", None) if !argument.is_empty() => argument,
            (_, None) => continue,
            _ => return Err(format!("unrecognized Pristine slot: {marker}")),
        };
        let slot = Slot::resolve(node, source, marker, children)?;
        if kind == "bootstrap" {
            if bootstrap.replace(slot).is_some() {
                return Err("multiple bootstrap slots".into());
            }
        } else {
            if slot.class != "ModuleScript" {
                return Err(format!("{name}: expected ModuleScript at {}", slot.path));
            }
            if modules.insert(name.to_owned(), slot).is_some() {
                return Err(format!("multiple module slots for {name}"));
            }
        }
    }
    Ok((modules, bootstrap.ok_or("missing bootstrap slot")?))
}

fn reachable<'a>(graph: &'a packages::Resolution, dir: &'a Path, visited: &mut BTreeSet<&'a Path>) {
    if visited.insert(dir) {
        for dep in graph.packages[dir].dependencies.values() {
            reachable(graph, dep, visited);
        }
    }
}

// A bundled package can be placed explicitly even when its parent is
// embedded. Follow unplaced edges up to the next physical module, deduplicating
// diamonds. Each initializer then sees all its own dependencies installed.
fn required_modules<'a>(
    graph: &'a packages::Resolution,
    package: &'a packages::Package,
    placed: &BTreeMap<&Path, &str>,
) -> BTreeSet<&'a Path> {
    let mut pending = package.dependencies.values().collect::<Vec<_>>();
    let mut visited = BTreeSet::new();
    let mut required = BTreeSet::new();
    while let Some(dir) = pending.pop() {
        if !visited.insert(dir) {
            continue;
        }
        if placed.contains_key(dir.as_path()) {
            required.insert(dir.as_path());
        } else {
            pending.extend(graph.packages[dir].dependencies.values());
        }
    }
    required
}

struct CompiledRealm {
    graph: packages::Resolution,
    module: crate::Module,
    ranges: BTreeMap<PathBuf, Range<usize>>,
}

fn compile_realm(
    project: &Path,
    expected: Option<Realm>,
) -> std::result::Result<CompiledRealm, InputError> {
    let err = InputError::Load;
    let graph = packages::resolve(project, false).map_err(err)?;
    let root = &graph.packages[&graph.root];
    if !matches!(root.realm, Realm::Client | Realm::Server) {
        return Err(err(format!(
            "place build needs a client or server root, found {:?}",
            root.realm
        )));
    }
    if let Some(realm) = expected {
        if root.realm != realm {
            return Err(err(format!(
                "expected a {realm:?} root at {}",
                project.display()
            )));
        }
    }
    let (module, ranges) = compile_graph(&graph)?;
    if let Some(start) = module
        .functions
        .iter()
        .find(|f| f.public && f.name.text == "start")
    {
        if start.result == Type::Owner(crate::OwnerKind::Connection)
            || module.is_owned_record(start.result)
        {
            return Err(err("bootstrap start must consume its owned result".into()));
        }
        if !start.params.is_empty()
            || start
                .effects
                .invocation
                .contains(&packages::effects::Effect::Fails)
            || start
                .effects
                .invocation
                .contains(&packages::effects::Effect::Awaits)
            || start.type_params > 0
        {
            return Err(err(
                "bootstrap start must be a non-failing, non-generic function with no arguments and cannot await"
                    .into(),
            ));
        }
    }
    Ok(CompiledRealm {
        graph,
        module,
        ranges,
    })
}

struct LinkedScript {
    range: Range<usize>,
    ancestry: Vec<String>,
    marker: String,
    original: String,
    code: String,
    children: Vec<(String, String)>,
    previous_children: BTreeMap<String, String>,
}

fn link_realm(
    compiled: &CompiledRealm,
    document: &Document<'_>,
    namespace: Option<&str>,
    dev_blocked_wait_ms: Option<std::num::NonZeroU32>,
    options: EmitOptions,
) -> std::result::Result<Vec<LinkedScript>, InputError> {
    let CompiledRealm {
        graph,
        module,
        ranges,
    } = compiled;
    let err = InputError::Load;
    let root = &graph.packages[&graph.root];
    for f in &module.functions {
        if let Some((scene, span)) = f.scene() {
            validate_scene(document, scene).map_err(|why| {
                InputError::Source(crate::error("E0260", span, why).at(&f.source))
            })?;
        }
    }
    let (slots, bootstrap) = slots(document, namespace).map_err(err)?;
    bootstrap.bootstrap(root.realm).map_err(err)?;
    let endpoints: BTreeSet<&str> = module.remote_uses.iter().map(String::as_str).collect();
    if !endpoints.is_empty() && module.transport_realm.is_none() {
        return Err(err(format!(
            "place root {} needs the remotes capability for linked transport",
            root.name
        )));
    }
    for endpoint in endpoints {
        served_event_slot(document, endpoint).map_err(err)?;
    }
    // Reserve all authored package names first. Legacy bare standard-library
    // markers remain valid unless an authored package owns that name.
    let authored: BTreeSet<_> = graph
        .packages
        .values()
        .filter(|p| p.embedded_source.is_none())
        .map(|p| p.name.as_str())
        .collect();
    let mut placed = BTreeMap::new();
    let mut embedded = BTreeSet::new();
    for package in graph.packages.values() {
        let key = if package.embedded_source.is_some() {
            let qualified = package.logical_id();
            if let Some((key, _)) = slots.get_key_value(&qualified) {
                key.as_str()
            } else if !authored.contains(package.name.as_str()) && slots.contains_key(&package.name)
            {
                package.name.as_str()
            } else {
                let source = package.directory.join("src/lib.pr");
                if module.initializers.contains_key(&source) {
                    return Err(err(format!(
                        "missing module slot for {qualified} with initializer"
                    )));
                }
                embedded.insert(source);
                continue;
            }
        } else {
            if !slots.contains_key(&package.name) {
                return Err(err(format!("missing module slot for {}", package.name)));
            }
            package.name.as_str()
        };
        placed.insert(package.directory.as_path(), key);
    }
    if slots.len() != placed.len() {
        return Err(err(
            "module slot for a package outside this graph or duplicate standard module".into(),
        ));
    }
    let mut replacements = Vec::new();
    for (&directory, &name) in &placed {
        let package = &graph.packages[directory];
        let slot = &slots[name];
        if package.realm == Realm::Server && !slot.server_only() {
            return Err(err(format!(
                "server module {} exposed at {}",
                package.name, slot.path
            )));
        }
        let mut requires = Vec::new();
        for dep in required_modules(graph, package, &placed) {
            let dependency = &slots[placed[dep]];
            requires.push(dependency.require_from(root.realm).map_err(err)?);
        }
        let mut deps = BTreeSet::new();
        reachable(graph, &package.directory, &mut deps);
        let part = Part {
            source: package.directory.join("src/lib.pr"),
            name,
            embedded: &embedded,
            root: package.directory == graph.root,
            realm: root.realm,
            dev_blocked_wait_ms,
            requires,
            declarations: deps.into_iter().map(|d| ranges[d].clone()).collect(),
        };
        let (source, children) = module
            .emit_linked_chunks(options, &part, &slot.path)
            .map_err(InputError::Source)?;
        replacements.push(slot.linked(source, children));
    }
    let target = slots[&root.name].require_from(root.realm).map_err(err)?;
    replacements.push(bootstrap.linked(format!("--!strict\nrequire({target})\n"), Vec::new()));
    Ok(replacements)
}

pub enum LinkOutput<'a> {
    Check,
    Place(&'a Path),
    SourceTree,
}

fn resolve_place(project: &Path) -> Result<String> {
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let place = scratch.path().join("resolved.rbxlx");
    let result = Command::new(std::env::var_os("PRISTINE_ROJO").unwrap_or_else(|| "rojo".into()))
        .arg("build")
        .arg(project)
        .arg("-o")
        .arg(&place)
        .output()
        .map_err(|e| format!("run rojo build: {e}"))?;
    if !result.status.success() {
        return Err(format!(
            "rojo build: {}",
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    fs::read_to_string(place).map_err(|e| e.to_string())
}

fn verify_live_sources(project: &Path, scripts: &[LinkedScript]) -> Result<()> {
    let xml = resolve_place(project)?;
    let document = Document::parse(&xml).map_err(|e| format!("invalid Rojo place XML: {e}"))?;
    for script in scripts {
        let mut item = document.root_element();
        for name in &script.ancestry {
            let mut matching = item.children().filter(|n| {
                n.has_tag_name("Item") && prop_text(*n, "Name").unwrap_or(class(*n)) == name
            });
            item = matching
                .next()
                .ok_or_else(|| format!("Rojo no longer maps {:?}", script.ancestry))?;
            if matching.next().is_some() {
                return Err(format!("ambiguous Rojo path {:?}", script.ancestry));
            }
        }
        if prop_text(item, "Source") != Some(live::render(script)?.as_str()) {
            return Err(format!(
                "Rojo did not use the generated file at {:?}. Check for a Source override in the project or .meta.json",
                script.ancestry
            ));
        }
        if script.marker.starts_with("module ") {
            chunks::verify_live_children(item, script)?;
        }
    }
    Ok(())
}

pub fn link_realms(
    first: &Path,
    client: Option<&Path>,
    rojo_project: &Path,
    output: LinkOutput<'_>,
    dev_blocked_wait_ms: Option<std::num::NonZeroU32>,
) -> std::result::Result<(), InputError> {
    link_realms_with_profiles(
        first,
        client,
        rojo_project,
        output,
        dev_blocked_wait_ms,
        |module| module.default_emit_options(None),
    )
}

pub fn link_realms_with_options(
    first: &Path,
    client: Option<&Path>,
    rojo_project: &Path,
    output: LinkOutput<'_>,
    dev_blocked_wait_ms: Option<std::num::NonZeroU32>,
    options: EmitOptions,
) -> std::result::Result<(), InputError> {
    link_realms_with_profiles(
        first,
        client,
        rojo_project,
        output,
        dev_blocked_wait_ms,
        |_| options,
    )
}

/// Select emission options per root after resolving each realm's manifest.
pub fn link_realms_with_profiles(
    first: &Path,
    client: Option<&Path>,
    rojo_project: &Path,
    output: LinkOutput<'_>,
    dev_blocked_wait_ms: Option<std::num::NonZeroU32>,
    options: impl Fn(&Module) -> EmitOptions,
) -> std::result::Result<(), InputError> {
    link_realms_report(
        first,
        client,
        rojo_project,
        output,
        dev_blocked_wait_ms,
        options,
    )
    .map(|_| ())
    .map_err(|why| match why {
        LinkError::Input(e) | LinkError::ClientInput(e) => e,
        LinkError::Rojo(msg) | LinkError::Link(msg) => InputError::Load(msg),
    })
}

pub enum LinkError {
    Input(InputError),
    ClientInput(InputError),
    Rojo(String),
    Link(String),
}

impl From<InputError> for LinkError {
    fn from(error: InputError) -> Self {
        Self::Input(error)
    }
}

/// Report the options actually used for each realm, including the client native override.
pub fn link_realms_report(
    first: &Path,
    client: Option<&Path>,
    rojo_project: &Path,
    output: LinkOutput<'_>,
    dev_blocked_wait_ms: Option<std::num::NonZeroU32>,
    options: impl Fn(&Module) -> EmitOptions,
) -> std::result::Result<Vec<(Realm, EmitOptions)>, LinkError> {
    let err = LinkError::Link;
    let link_error = |error| match error {
        InputError::Load(message) => LinkError::Link(message),
        other => LinkError::Input(other),
    };
    let profile = |compiled: &CompiledRealm| {
        let realm = compiled.graph.packages[&compiled.graph.root].realm;
        let mut opts = options(&compiled.module);
        if realm == Realm::Client {
            opts.native = false;
        }
        (realm, opts)
    };
    let mut profiles = Vec::new();
    let primary = compile_realm(first, client.map(|_| Realm::Server))?;
    let secondary = client
        .map(|path| compile_realm(path, Some(Realm::Client)).map_err(LinkError::ClientInput))
        .transpose()?;
    if let Some(other) = &secondary {
        // Compare resolved wire types, including types imported into the schema package.
        for endpoint in &primary.module.remotes {
            if let Some(peer) = other
                .module
                .remotes
                .iter()
                .find(|r| r.name.text == endpoint.name.text)
            {
                if !endpoint.agrees_with(&primary.module, peer, &other.module) {
                    return Err(err(format!(
                        "remote {} has incompatible wire contracts across realms",
                        endpoint.name.text
                    )));
                }
            }
        }
    }
    let xml = resolve_place(rojo_project).map_err(LinkError::Rojo)?;
    let document =
        Document::parse(&xml).map_err(|e| err(format!("invalid Rojo place XML: {e}")))?;
    profiles.push(profile(&primary));
    let mut replacements = link_realm(
        &primary,
        &document,
        client.map(|_| "server"),
        dev_blocked_wait_ms,
        profiles[0].1,
    )
    .map_err(link_error)?;
    if let Some(other) = secondary {
        profiles.push(profile(&other));
        replacements.extend(
            link_realm(&other, &document, Some("client"), None, profiles[1].1)
                .map_err(link_error)?,
        );
    }
    let path = match output {
        LinkOutput::Check => return Ok(profiles),
        LinkOutput::SourceTree => {
            drop(document);
            drop(xml);
            return live::publish(rojo_project, &replacements, || {
                verify_live_sources(rojo_project, &replacements)
            })
            .map(|()| profiles)
            .map_err(err);
        }
        LinkOutput::Place(path) => path,
    };
    if path.extension().is_none_or(|x| x != "rbxlx") {
        return Err(err("place output must end in .rbxlx".into()));
    }
    let xml = chunks::render_place(&document, &replacements);
    let mut tmp = tempfile::NamedTempFile::new_in(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )
    .map_err(|e| err(e.to_string()))?;
    tmp.write_all(xml.as_bytes())
        .map_err(|e| err(format!("{}: {e}", path.display())))?;
    tmp.persist(path)
        .map_err(|e| err(format!("{}: {e}", path.display())))?;
    Ok(profiles)
}
