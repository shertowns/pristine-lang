use super::*;
use chunks::Chunk;

fn display_expr(ty: Type, value: &str) -> String {
    match ty {
        Type::Nominal(_) | Type::Applied(_) => format!("show.{}({value})", ty.luau()),
        Type::Number | Type::Refined(_) => format!("string.format('%.17g', {value})"),
        Type::Int | Type::I32 | Type::U32 => {
            format!("(if {value} == 0 then '0' else string.format('%.0f', {value} :: number))")
        }
        Type::Bytes => strings::luau_hex_display(value),
        Type::String | Type::Asset(_) => value.to_owned(),
        Type::Ui(_) | Type::Realm(_) => "'<realm value>'".into(),
        Type::Spatial(_) => "'<SpatialValue>'".into(),
        Type::Owner(_) | Type::Engine(_) | Type::Roblox(_) => "'<Instance>'".into(),
        Type::Unit => "'()'".into(),
        Type::Bool | Type::Param(_) => format!("tostring({value})"),
    }
}

fn emit_plain_body(emitter: &mut Emitter<'_>, f: &Function) -> String {
    let mut b = emitter.block(&f.body, "  ");
    if f.result == Type::Unit
        && f.body.value.is_none()
        && !crate::check::block_always_returns(&f.body)
    {
        b.push_str("  return true\n");
    }
    b
}

fn spatial_ret_stmts(
    call: &str,
    kind: Option<SpatialWrap>,
    fails: bool,
    sep: &str,
    indent: &str,
) -> String {
    match kind {
        Some(k) if fails => format!(
            "{indent}local _ok, _r = {call}{sep}{indent}if _ok then _r = {} end{sep}{indent}return _ok, _r",
            wrap_spatial_value("_r", k)
        ),
        Some(k) => format!("{indent}return {}", wrap_spatial_value(call, k)),
        None => format!("{indent}return {call}"),
    }
}

impl Module {
    // shared.immutable_snapshot separately checks the actual private type
    // brand and the frozen root. Do not extend this list to a field that can
    // carry an unowned table. Map values are snapshotted on insertion and
    // concrete record values are sealed by construction and the decoders.
    fn immutable_publication_map(&self, shape: &Applied) -> bool {
        match shape {
            Applied::Map(Type::Int | Type::String, Type::Int) => true,
            Applied::Map(Type::Applied(key), Type::Int) => matches!(
                &self.applied[*key],
                Applied::Tuple(parts) if parts == &[Type::Int, Type::Int]
            ),
            Applied::Map(Type::String, t @ Type::Nominal(_)) => self
                .declarations
                .iter()
                .find(|d| d.id == *t && !d.resource)
                .is_some_and(|d| {
                    matches!(&d.shape, Shape::Record(fields)
                    if fields.iter().all(|(_, f)| matches!(f, Type::Bool | Type::Unit |
                        Type::Number | Type::Refined(_) | Type::Int | Type::I32 |
                        Type::U32 | Type::String | Type::Bytes)))
                }),
            _ => false,
        }
    }

    /// Display needs static field types since an unboxed option loses its tag at runtime.
    fn display_result(&self, result: Type) -> String {
        let mut out = String::from("local show: {[string]: (any) -> string} = {}\n");
        for (i, shape) in self.applied.iter().enumerate() {
            let body = match *shape {
                Applied::Completion(_) | Applied::Admission(_) | Applied::Outcome(_) | Applied::Endpoint(..) => "return '<endpoint>'".into(),
                Applied::Callable(_) => "return '<function>'".into(),
                Applied::Array(t) => {
                    if super::array_uses_sentinel(t, &self.applied) {
                        format!(
                            "local parts = {{}}; for _, raw_item in v do local item = if raw_item == present_none then nil else raw_item; table.insert(parts, {}) end; return '[' .. table.concat(parts, ', ') .. ']'",
                            display_expr(t, "item")
                        )
                    } else {
                        format!(
                            "local parts = {{}}; for _, item in v do table.insert(parts, {}) end; return '[' .. table.concat(parts, ', ') .. ']'",
                            display_expr(t, "item")
                        )
                    }
                }
                Applied::Set(_) if composite_set(shape).is_some() => "return 'Set(len = ' .. tostring(map_sizes[v]) .. ')'".into(),
                Applied::Set(_) => "local n = 0; for _ in v do n += 1 end; return 'Set(len = ' .. tostring(n) .. ')'".into(),
                Applied::Atom(_) => "return '<atom>'".into(),
                Applied::Map(..) => "return 'Map(len = ' .. tostring(map_sizes[v]) .. ')'".into(),
                Applied::Tuple(ref ts) => format!("return '(' .. {} .. ')'",ts.iter().enumerate().map(|(i,t)| display_expr(*t,&format!("v.f_{i}"))).collect::<Vec<_>>().join(" .. ', ' .. ")),
                Applied::Option(t) => {
                    let inner = display_expr(
                        t,
                        if shape.boxed(&self.applied) {
                            "v.p_0"
                        } else {
                            "v"
                        },
                    );
                    format!("return if v == nil then 'None' else 'Some(' .. {inner} .. ')'")
                }
                Applied::Result(ok, err) => format!(
                    "return v.tag .. '(' .. (if v.tag == 'Ok' then {} else {}) .. ')'",
                    display_expr(ok, "v.p_0"),
                    display_expr(err, "v.p_0")
                ),
            };
            emitln!(out, "show.G_{i} = function(v: any) {body} end");
        }
        for d in &self.declarations {
            let name = &d.name.text;
            emitln!(out, "show.{} = function(v: any)", d.id.luau());
            match &d.shape {
                Shape::Record(fields) => {
                    let mut fields = fields.iter().collect::<Vec<_>>();
                    fields.sort_by_key(|(n, _)| &n.text);
                    let parts = fields
                        .into_iter()
                        .map(|(n, t)| {
                            format!(
                                "'{}: ' .. {}",
                                n.text,
                                display_expr(*t, &format!("v.f_{}", n.text))
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    emitln!(
                        out,
                        "return '{name} {{ ' .. table.concat({{{parts}}}, ', ') .. ' }}'"
                    );
                }
                Shape::Enum(variants) => {
                    for (n, fields) in variants {
                        let payload = if fields.is_empty() {
                            String::new()
                        } else {
                            let parts = fields
                                .iter()
                                .enumerate()
                                .map(|(i, (_, t))| display_expr(*t, &format!("v.p_{i}")))
                                .collect::<Vec<_>>()
                                .join(", ");
                            format!(" .. '(' .. table.concat({{{parts}}}, ', ') .. ')'")
                        };
                        emitln!(
                            out,
                            "if v.tag == '{0}' then return '{name}.{0}'{payload} end",
                            n.text
                        );
                    }
                    out.push_str("error('invalid variant')\n");
                }
            }
            out.push_str("end\n");
        }
        emitln!(out, "print({})", display_expr(result, "result"));
        out
    }

    pub fn emit(&self, target: Target<'_>, optimize: Option<u8>) -> Result<String> {
        self.emit_with_options(target, self.default_emit_options(optimize))
    }

    pub fn emit_with_options(&self, target: Target<'_>, options: EmitOptions) -> Result<String> {
        self.emit_with_copy_report_options(target, options)
            .map(|(code, _)| code)
    }

    pub fn emit_with_copy_report(
        &self,
        target: Target<'_>,
        optimize: Option<u8>,
    ) -> Result<(String, Vec<String>)> {
        self.emit_with_copy_report_options(target, self.default_emit_options(optimize))
    }

    pub fn emit_with_copy_report_options(
        &self,
        target: Target<'_>,
        options: EmitOptions,
    ) -> Result<(String, Vec<String>)> {
        self.emit_reported(
            target,
            options,
            Destination::Direct,
            false,
            false,
            Chunk::Whole,
        )
        .map(|(code, copies, _, _)| (code, copies))
    }

    /// Emit Luau along with a Luau-line -> Pristine file:line:col source map.
    pub fn emit_with_sourcemap(
        &self,
        target: Target<'_>,
        optimize: Option<u8>,
    ) -> Result<(String, sourcemap::SourceMap)> {
        self.emit_with_sourcemap_options(target, self.default_emit_options(optimize))
    }

    pub fn emit_with_sourcemap_options(
        &self,
        target: Target<'_>,
        options: EmitOptions,
    ) -> Result<(String, sourcemap::SourceMap)> {
        self.emit_reported(
            target,
            options,
            Destination::Direct,
            false,
            true,
            Chunk::Whole,
        )
        .map(|(code, _, _, map)| (code, map))
    }

    pub fn uses_native_roblox(&self) -> bool {
        self.features.has_native || self.test_features.has_native
    }

    pub fn r_engine_context(&self) -> &'static str {
        match self.root_realm {
            packages::Realm::Server => "server",
            packages::Realm::Plugin => "edit",
            packages::Realm::Client | packages::Realm::Shared => "client",
        }
    }

    pub fn emit_for_r_engine(
        &self,
        target: Target<'_>,
        options: EmitOptions,
    ) -> Result<(String, sourcemap::SourceMap)> {
        self.emit_reported(
            target,
            options,
            Destination::REngine,
            false,
            true,
            Chunk::Whole,
        )
        .map(|(code, _, _, map)| (code, map))
    }

    /// Arithmetic check decisions from the same pass that emits each operation.
    pub fn emit_with_check_report(
        &self,
        target: Target<'_>,
        optimize: Option<u8>,
    ) -> Result<(String, Vec<release_checks::CheckSite>)> {
        self.emit_reported(
            target,
            EmitOptions::dev(optimize),
            Destination::Direct,
            true,
            false,
            Chunk::Whole,
        )
        .map(|(code, _, checks, _)| (code, checks))
    }

    pub(super) fn emit_reported(
        &self,
        target: Target<'_>,
        options: EmitOptions,
        destination: Destination<'_>,
        report: bool,
        collect_map: bool,
        mut chunk: Chunk<'_>,
    ) -> Result<(
        String,
        Vec<String>,
        Vec<release_checks::CheckSite>,
        sourcemap::SourceMap,
    )> {
        let (part, host) = match destination {
            Destination::Linked(part) => (Some(part), engine::Host::Linked),
            Destination::REngine => (None, engine::Host::REngine),
            Destination::Direct if matches!(target, Target::Module | Target::ModelTrace { .. }) => {
                (None, engine::Host::Standalone)
            }
            Destination::Direct => (None, engine::Host::Lune),
        };
        let mut out = String::new();
        if options.native {
            out.push_str("--!native\n");
        }
        if let Some(level) = options.optimize {
            if level > 2 {
                return Err(error(
                    "E0302",
                    Span { start: 0, end: 0 },
                    "optimization level must be 0, 1 or 2",
                ));
            }
            emitln!(out, "--!optimize {level}");
        }
        out.push_str("--!strict\n");
        let mut called_internally = HashSet::new();
        let mut forward_called = HashSet::new();
        let mut table_only = HashSet::new();
        let mut fn_callees: HashMap<String, HashSet<String>> = HashMap::new();
        let mut extern_fns = HashSet::new();
        let empty_extern = HashSet::new();
        let mut seen_fns = HashSet::new();
        for &idx in &self.order {
            let f = &self.functions[idx];
            let mut body_callees = HashSet::new();
            collect_block_info(&f.body, &mut body_callees, &mut table_only);
            let runtime_clauses = f.runtime_clauses();
            for clause in runtime_clauses.clone() {
                collect_expr_info(clause, &mut body_callees, &mut table_only);
            }
            let direct_extern = f.acquires
                || f.deinit
                || f.effects.invocation.iter().any(|e| {
                    matches!(
                        e,
                        Effect::Writes | Effect::Yields | Effect::Awaits | Effect::Io(_)
                    )
                })
                || f.params
                    .iter()
                    .any(|(_, ty)| matches!(ty, Type::Owner(_)) || self.is_owned_record(*ty))
                || block_has_extern(&f.body, &empty_extern, &self.applied, &self.declarations)
                || runtime_clauses
                    .clone()
                    .any(|e| expr_has_extern(e, &empty_extern, &self.applied, &self.declarations));
            if direct_extern {
                extern_fns.insert(f.name.text.clone());
            }
            for c in &body_callees {
                if c != &f.name.text && !seen_fns.contains(c) {
                    forward_called.insert(c.clone());
                }
            }
            called_internally.extend(body_callees.iter().cloned());
            fn_callees.insert(f.name.text.clone(), body_callees);
            seen_fns.insert(f.name.text.clone());
        }
        loop {
            let mut changed = false;
            for (fname, callees) in &fn_callees {
                if !extern_fns.contains(fname) && callees.iter().any(|c| extern_fns.contains(c)) {
                    extern_fns.insert(fname.clone());
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let receives_pub_inout = self.compute_receives_pub_inout();
        if target.is_tests() {
            for t in &self.tests {
                collect_block_info(&t.body, &mut called_internally, &mut table_only);
            }
        }
        for init in self.initializers.values() {
            table_only.insert(init.clone());
        }
        // Keep private model roots addressable through the typed table ABI.
        // The driver receives only a choice vector and re-evaluates all four
        // functions independently of the reference interpreter.
        let mut entries = Vec::new();
        if let Target::ModelTrace { model, choices } = &target {
            let at = Span { start: 0, end: 0 };
            let machine = self.machine(model).map_err(|why| error("E0253", at, why))?;
            if choices.len() > explore::MAX_DEPTH
                || choices.iter().any(|i| *i >= explore::MAX_ACTIONS)
            {
                return Err(error("E0253", at, "invalid model trace"));
            }
            for f in [
                machine.initial,
                machine.actions,
                machine.step,
                machine.invariant,
            ] {
                entries.push(f.name.text.as_str());
                called_internally.insert(f.name.text.clone());
                table_only.insert(f.name.text.clone());
                forward_called.insert(f.name.text.clone());
            }
        }
        let (sealed_nominals, sealed_applied, seal_all) = self.compute_sealed_types(part.is_some());
        let external_entry = match target {
            Target::Call(name, _) => Some(name),
            _ => None,
        };
        let include_tests = target.is_tests();
        let model_trace = matches!(target, Target::ModelTrace { .. });
        let is_root = |f: &Function| !model_trace && f.emission_root(part.is_some());
        entries.extend(external_entry);
        let required = if model_trace {
            // The driver, rather than the module exports, defines the only
            // entry points. No initializer or ordinary test runs here.
            Self::transitive_callees(entries.clone(), &fn_callees)
        } else if !include_tests && self.functions.iter().any(|f| !is_root(f)) {
            self.reachable_functions(part.is_some(), external_entry, &fn_callees)
        } else {
            HashSet::new()
        };
        let mut features = if model_trace {
            self.witness_features(&required)
        } else {
            self.features
        };
        if target.is_tests() {
            features.merge(self.test_features);
        }
        let installer = matches!(chunk, Chunk::Installer(_));
        let order: &[usize] = match &chunk {
            Chunk::Coordinator(..) => &[],
            Chunk::Installer(group) => &self.order[group.functions.clone()],
            _ => &self.order,
        };
        // An installer keeps the slot's source and declaration ownership
        // but consumes state like a linked dependency, even for the root.
        let slot = part.filter(|_| !installer);
        let imports = installer || part.is_some_and(|p| !p.root);
        if installer {
            out.push_str("return function(state: any)\n");
        } else if let Some(part) = slot {
            part.write_prelude(&mut out, features.has_analytics);
            if features.has_ui && part.root {
                out.push_str(include_str!("../ui_roblox.luau"));
                out.push_str(include_str!("../ui.luau"));
                out.push_str("state.ui = ui_runtime\n");
            }
            if !part.root {
                part.write_requires(&mut out);
            }
        }
        let provided = target.is_tests() && self.tests.iter().any(|t| t.providers.is_some());
        let has_engine = features.has_engine || provided;
        let injectable = matches!(target, Target::Module)
            && part.is_none()
            && (features.has_scopes || has_engine);
        // An engine adapter needs its host in the prelude. For other modules
        // decide after pruning whether anything still consumes the host.
        let deferred_host = injectable && !has_engine;
        const DEFAULT_HOST: &str =
            "local task_state: any = {engine = function(call: () -> any) return call() end}\n";
        if part.is_none() && !deferred_host && (features.has_scopes || has_engine && !model_trace) {
            if (features.has_client_engine || features.has_native)
                && matches!(target, Target::Module)
            {
                if features.has_scheduler || features.has_ui {
                    out.push_str(&tasks::embedded_host(tasks::Platform::Standalone));
                } else {
                    out.push_str(include_str!("../connection_host.luau"));
                }
            } else if matches!(target, Target::Module) || !features.has_scopes {
                // A standalone native module can receive the scheduler host after loading.
                out.push_str(DEFAULT_HOST);
                if !matches!(target, Target::Module) {
                    out.push_str("task_state.virtualTime = 0\n");
                }
            } else {
                out.push_str(&tasks::embedded_host(tasks::Platform::Lune));
            }
        }
        if has_engine && !model_trace {
            if imports {
                out.push_str("type EngineHandle = typeof(newproxy(false))\n");
            } else {
                engine::emit_runtime(&mut out, host, features, &target);
            }
        }
        if provided {
            out.push_str(if host == engine::Host::REngine {
                include_str!("../r_engine_players.luau")
            } else {
                "local function testPlayer(world: any, id: number): any\n    local player = world.newInstance('Player')\n    player.UserId = id\n    return player\nend\n"
            });
            out.push_str(include_str!("../test_providers.luau"));
        }
        if !model_trace
            && matches!(chunk, Chunk::Whole | Chunk::Measure(_))
            && self.functions.iter().any(|f| f.scene().is_some())
        {
            out.push_str(if part.is_some() {
                "local sceneRoot: any = game\n"
            } else {
                "local sceneRoot: any = nil\n"
            });
            out.push_str(include_str!("../scene.luau"));
        }
        if options.release {
            strip_tail_comments(&mut out, 0);
        }
        let header_len = out.len();
        let mut unavailable_types = HashSet::new();
        if !model_trace && !has_engine && self.test_features.has_engine {
            for (id, shape) in self.applied.iter().enumerate() {
                let mut uses_handles = false;
                shape.for_each_argument(|ty| {
                    uses_handles |= match ty {
                        Type::Engine(_) => true,
                        Type::Applied(arg) => unavailable_types.contains(&arg),
                        _ => false,
                    }
                });
                if uses_handles {
                    unavailable_types.insert(id);
                }
            }
        }
        let has_callables = self
            .applied
            .iter()
            .any(|a| matches!(a, Applied::Callable(_)));
        let has_seal = features.has_spatial
            || !self.declarations.is_empty()
            || !self.applied.is_empty()
            || self.functions.iter().any(|f| f.type_params > 0);
        let mut callable_bounds = String::new();
        if has_seal {
            if has_callables {
                if slot.is_some_and(|p| p.root) {
                    out.push_str(
                        "state.callable_impl = setmetatable({} :: {[any]: any}, {__mode = 'k'})\n",
                    );
                }
                callable_bounds
                    .push_str("local callable_bounds: {[number]: {[number]: boolean}} = {}\n");
                for (id, shape) in self.applied.iter().enumerate() {
                    let Applied::Callable(target) = shape else {
                        continue;
                    };
                    let allowed = self
                        .applied
                        .iter()
                        .enumerate()
                        .filter_map(|(i, actual)| {
                            let Applied::Callable(actual) = actual else {
                                return None;
                            };
                            generic::callable_matches(actual, target, &self.applied)
                                .then(|| format!("[-{}] = true", i + 1))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    emitln!(
                        callable_bounds,
                        "callable_bounds[-{}] = {{{allowed}}}",
                        id + 1
                    );
                }
            }
            for (id, shape) in self.applied.iter().enumerate() {
                if unavailable_types.contains(&id)
                    || generic::open(Type::Applied(id), &self.applied)
                {
                    continue;
                }
                let body = match shape {
                    Applied::Outcome(t) => format!("{{tag: 'Done', value: {}}} | {{tag: 'Cancelled'}} | {{tag: 'Panicked', panic: any}}", t.luau()),
                    Applied::Completion(t) => format!("{{await: () -> ({{tag: 'Done', value: {}}} | {{tag: 'Cancelled'}} | {{tag: 'Panicked', panic: any}})}}", t.luau()),
                    Applied::Admission(c) => format!("{{tag: 'Ok', completion: {}}} | {{tag: 'Err', work: {{drop: () -> ()}}}}", c.luau()),
                    Applied::Endpoint(..) => "any".into(),
                    // Nested tables are invariant in Luau. Include the opaque
                    // identity used for both named functions and closures.
                    Applied::Callable(c) => format!(
                        "{{identity: unknown, invoke: ({}) -> {}}}",
                        c.params
                            .iter()
                            .map(|t| t.luau())
                            .collect::<Vec<_>>()
                            .join(", "),
                        c.result.luau()
                    ),
                    Applied::Array(t) => {
                        if super::array_uses_sentinel(*t, &self.applied) {
                            "{any}".into()
                        } else {
                            format!("{{{}}}", t.luau())
                        }
                    }
                    Applied::Atom(_) | Applied::Set(_) | Applied::Map(..) => "{[any]: any}".into(),
                    Applied::Tuple(ts) => format!(
                        "{{{}}}",
                        ts.iter()
                            .enumerate()
                            .map(|(i, t)| format!("f_{i}: {}", t.luau()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    Applied::Option(t) if shape.boxed(&self.applied) => {
                        format!("{{p_0: {}}}?", t.luau())
                    }
                    Applied::Option(t) => format!("{}?", t.luau()),
                    Applied::Result(t, e) => format!(
                        "{{tag: 'Ok', p_0: {}}} | {{tag: 'Err', p_0: {}}}",
                        t.luau(),
                        e.luau()
                    ),
                };
                emitln!(out, "type G_{id} = {body}");
            }
            for d in &self.declarations {
                if part.is_some_and(|part| !part.has_declaration(d.id)) {
                    emitln!(out, "type {} = any", d.id.luau());
                    continue;
                }
                let body = match &d.shape {
                    Shape::Record(fs) => format!(
                        "{{ {} }}",
                        fs.iter()
                            .map(|(n, t)| format!("f_{}: {}", n.text, t.luau()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    Shape::Enum(vs) => vs
                        .iter()
                        .map(|(v, fs)| {
                            let mut fields = vec![format!("tag: '{}'", v.text)];
                            fields.extend(
                                fs.iter()
                                    .enumerate()
                                    .map(|(i, (_, t))| format!("p_{i}: {}", t.luau())),
                            );
                            format!("{{ {} }}", fields.join(", "))
                        })
                        .collect::<Vec<_>>()
                        .join(" | "),
                };
                let rhs = if body.is_empty() { "never" } else { &body };
                if !options.release {
                    emitln!(out, "-- {}", d.name.text);
                }
                emitln!(out, "type {} = {rhs}", d.id.luau());
            }
        }
        let composite_sets = self
            .applied
            .iter()
            .enumerate()
            .filter_map(|(id, shape)| composite_set(shape).map(|key| (id, key)))
            .collect::<Vec<_>>();
        let has_maps = !composite_sets.is_empty()
            || self.applied.iter().any(|t| matches!(t, Applied::Map(..)));
        let has_opt_array = self.applied.iter().any(|t| {
            matches!(t, Applied::Array(item) if super::array_uses_sentinel(*item, &self.applied))
        });
        let has_present_none = has_maps || has_opt_array;
        let maps_offset = has_maps.then_some(out.len());
        let emit_remotes = !model_trace && !imports && !self.remotes.is_empty();
        if emit_remotes {
            remote::emit(
                self,
                features,
                &mut out,
                part.is_some(),
                !matches!(target, Target::Module),
            );
        }
        if self
            .applied
            .iter()
            .any(|t| matches!(t, Applied::Atom(_) | Applied::Set(_)))
        {
            if imports {
                out.push_str("local atom_values = state.atom_values\nlocal atom_watchers = state.atom_watchers\n");
            }
            out.push_str("local frozen_snapshot_types: {[number]: boolean} = {");
            for (id, ty) in self.applied.iter().enumerate() {
                let immutable_map = options.release && self.immutable_publication_map(ty);
                if immutable_map || matches!(ty, Applied::Set(_) | Applied::Atom(_)) {
                    write!(out, "[-{}] = true, ", id + 1).unwrap();
                }
            }
            out.push_str("}\n");
            if has_maps {
                out.push_str("local atom_map_sizes = map_sizes\n");
            } else {
                out.push_str("local atom_map_sizes: {[any]: number}? = nil\n");
            }
            out.push_str(include_str!("../shared.luau"));
        }
        let mut map_helpers = HashSet::new();
        if !composite_sets.is_empty() {
            map_helpers.insert("map_set".to_owned());
            out.push_str(include_str!("../value_set.luau"));
            let declarations = self
                .declarations
                .iter()
                .map(|d| {
                    let Type::Nominal(id) = d.id else {
                        unreachable!()
                    };
                    (id, d.clone())
                })
                .collect();
            for (id, key) in composite_sets {
                let paths = maps::KeyPaths::build(
                    key,
                    &self.applied,
                    &declarations,
                    Span { start: 0, end: 0 },
                )?;
                emitln!(
                    out,
                    "value_set.paths[-{}] = {}",
                    id + 1,
                    paths.luau_function(key)
                );
            }
        }
        if options.release {
            strip_tail_comments(&mut out, maps_offset.unwrap_or(header_len));
        }
        let mutation_offset = out.len();
        let mut int_proofs = release_checks::Proofs::for_module(self, &entries, include_tests);
        let parallel_worker_prefix = part
            .map(|p| {
                // Each installer starts at a distinct position in the
                // module-wide order, independent of the checkout path.
                if let Chunk::Installer(group) = &chunk {
                    return format!("group{}_", group.functions.start);
                }
                let mut h: u32 = 2166136261;
                for b in p.source.to_string_lossy().as_bytes() {
                    h ^= *b as u32;
                    h = h.wrapping_mul(16777619);
                }
                format!("{h:08x}_")
            })
            .unwrap_or_default();
        let mut inline_fns = HashMap::new();
        if options.release && part.is_none() && !report && !table_only.contains("$profile_scope") {
            for f in &self.functions {
                if !f.checked_entry
                    && !f.checked_return
                    && f.type_params == 0
                    && !f.inout.contains(&true)
                    && !f.early_returns
                    && !f.propagates
                    && f.effects.invocation.is_empty()
                    && f.body.statements.is_empty()
                {
                    if let Some(body_expr) = &f.body.value {
                        let mut count = 0usize;
                        if is_trivial_inline_expr(body_expr, &mut count) && count <= 24 {
                            inline_fns.insert(f.name.text.clone(), f);
                        }
                    }
                }
            }
        }
        let mut emitter = Box::new(Emitter {
            applied: &self.applied,
            declarations: &self.declarations,
            float_proofs: release_checks::FloatProofs::for_module(self, &entries, include_tests),
            map_helpers,
            has_callables,
            parallel_worker_prefix,
            inline_fns,
            extern_fns,
            release: options.release,
            model_trace,
            check_sites: report.then(Vec::new),
            sealed_nominals,
            sealed_applied,
            seal_all,
            has_spatial: features.has_spatial,
            sroa_enabled: features.has_spatial && options.release && part.is_none() && !report,
            ..Default::default()
        });
        let do_mangle = options.mangle && !target.is_tests();
        let mut local_fn_map: HashMap<String, String> = HashMap::new();
        let mut next_fn_id = 0usize;
        let mut raw_map: Vec<sourcemap::RawEntry> = Vec::new();
        let mut optional_locals = Vec::new();
        let mut host_entries = HashSet::new();
        let mut register_named_callables = false;
        emitter.checked_returns = self
            .functions
            .iter()
            .filter(|f| f.checked_return)
            .map(|f| f.name.text.clone())
            .collect();
        let mut installer_scene = false;
        for (position, &idx) in order.iter().enumerate() {
            let f = &self.functions[idx];
            if !include_tests && !is_root(f) && !required.contains(f.name.text.as_str()) {
                continue;
            }
            if part.is_some_and(|p| {
                f.source
                    .as_ref()
                    .is_none_or(|s| !p.includes_source(&s.path))
            }) {
                continue;
            }
            installer_scene |= installer && f.scene().is_some();
            let start = out.len();
            let worker_start = emitter.parallel_worker_defs.len();
            // Luau limits a chunk to 200 locals. Leave room for the runtime,
            // codecs and the test harness. Additional functions use the same
            // table dispatch as linked modules, including for inout calls.
            const MAX_LOCAL_FUNCTIONS: usize = 64;
            let emit_local = part.is_none()
                && emitter.local_fns.len() < MAX_LOCAL_FUNCTIONS
                && !table_only.contains("$profile_scope")
                && !forward_called.contains(&f.name.text)
                && !f.checked_entry
                && !f.checked_return
                && !f.effects.invocation.contains(&Effect::Awaits)
                && (f.public && called_internally.contains(&f.name.text)
                    || (!f.public && !table_only.contains(&f.name.text)));
            if emit_local {
                // Allow direct self-recursion inside `local function fn_<name>`.
                emitter.local_fns.insert(f.name.text.clone());
                if do_mangle {
                    local_fn_map.insert(f.name.text.clone(), format!("F{next_fn_id}"));
                    next_fn_id += 1;
                }
            }
            emitter.proofs = Default::default();
            if report {
                emitter.function.clone_from(&f.name.text);
                emitter.file = f.source.as_ref().map(|s| s.path.clone());
            }
            emitter.source = f
                .source
                .as_ref()
                .and_then(|s| self.generated_sources.get(&s.path));
            emitter.checked_caller = f.checked_entry;
            emitter.bounds = &f.bounds;
            let inout_set: HashSet<String> = f
                .params
                .iter()
                .zip(&f.inout)
                .filter(|(_, io)| **io)
                .map(|((n, _), _)| n.text.clone())
                .collect();
            let has_owner_wrap = f.params.iter().any(|(_, ty)| {
                (matches!(ty, Type::Nominal(_)) && self.is_owned_record(*ty))
                    || matches!(
                        Applied::of(*ty, &self.applied),
                        Some(Applied::Endpoint(kind, _, one)) if kind != channels::Kind::Sender || one
                    )
            }) || matches!(f.params.first(), Some((_, Type::Owner(_))));
            emitter.spare_locals =
                stmt::spare_locals(&f.body, f.params.len() + 2 * inout_set.len());
            let direct_return = f.early_returns
                && emitter.spare_locals > 0
                && !f.propagates
                && !f.effects.invocation.contains(&Effect::Fails)
                && !f.checked_return
                && !has_owner_wrap
                && iteration::direct_return_block(&f.body);
            let direct_inout = emit_local
                && !emitter.extern_fns.contains(&f.name.text)
                && !f.effects.invocation.contains(&Effect::Yields)
                && !f.effects.invocation.contains(&Effect::Fails)
                && !f.propagates
                && (!f.early_returns || direct_return)
                && !inout_set.is_empty()
                && f.params
                    .iter()
                    .all(|(_, ty)| !matches!(ty, Type::Owner(_)) && !self.is_owned_record(*ty));
            let dual_inout =
                direct_inout && (f.public || receives_pub_inout.contains(&f.name.text));
            if direct_inout {
                emitter.direct_inout_fns.insert(
                    f.name.text.clone(),
                    (f.result == Type::Unit, f.inout.clone()),
                );
            }
            if dual_inout {
                emitter.dual_inout_fns.insert(f.name.text.clone());
            }
            let scalar_sig = if emitter.sroa_enabled
                && emitter.spare_locals > 0
                && emit_local
                && (f.public || external_entry != Some(f.name.text.as_str()))
                && f.type_params == 0
                && !has_owner_wrap
                && !f.effects.invocation.contains(&Effect::Fails)
                && !f.propagates
            {
                let param_vec3: Vec<bool> = f
                    .params
                    .iter()
                    .zip(&f.inout)
                    .map(|((_, ty), io)| *ty == Type::Spatial(spatial::Kind::Vector) && !*io)
                    .collect();
                let v3_count = param_vec3.iter().filter(|&&b| b).count();
                let return_vec3 = f.result == Type::Spatial(spatial::Kind::Vector)
                    && !direct_inout
                    && (!f.early_returns || direct_return)
                    && !stmt::block_has_owners_deep(&f.body);
                if (v3_count > 0 || return_vec3)
                    && f.params.len() + 2 * v3_count <= 100
                    && v3_count <= emitter.vec3_local_budget()
                {
                    let sig = ScalarVec3Sig {
                        param_vec3,
                        return_vec3,
                    };
                    emitter
                        .scalar_vec3_fns
                        .insert(f.name.text.clone(), sig.clone());
                    Some(sig)
                } else {
                    None
                }
            } else {
                None
            };
            emitter.reset_fn_state(
                Some(&inout_set),
                scalar_sig.as_ref().is_some_and(|s| s.return_vec3),
                false,
                None,
            );
            // In F: fn(A) -> B, the callable may be the only input that
            // determines B. Keep F's identity and expose its signature to
            // Luau, except for layouts without an open Luau representation.
            let parameter_type = |ty: Type| {
                let annotation = ty.annotation(&self.applied);
                let Type::Param(index) = ty else {
                    return annotation;
                };
                match f.bounds.get(index as usize).copied().flatten() {
                    Some(bound)
                        if generic::open(bound, &self.applied)
                            && !specialize::needs_layout(bound, &self.applied) =>
                    {
                        format!("{annotation} & {}", bound.annotation(&self.applied))
                    }
                    _ => annotation,
                }
            };
            let params = f
                .params
                .iter()
                .map(|(n, t)| {
                    let t = parameter_type(*t);
                    if inout_set.contains(&n.text) {
                        format!("v_{}: {{get: () -> {t}, set: ({t}) -> ()}}", n.text)
                    } else {
                        format!("v_{}: {t}", n.text)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let local_params = if let Some(sig) = &scalar_sig {
                let mut parts = Vec::with_capacity(f.params.len() + 6);
                for ((n, t), &is_v3) in f.params.iter().zip(&sig.param_vec3) {
                    if is_v3 {
                        let names = emitter.alloc_vec3_names();
                        parts.push(format!(
                            "{}: number, {}: number, {}: number",
                            names[0], names[1], names[2]
                        ));
                        emitter.vec3_locals.insert(n.text.clone(), names);
                    } else if !direct_inout && inout_set.contains(&n.text) {
                        let ann = t.annotation(&self.applied);
                        parts.push(format!(
                            "v_{}: {{get: () -> {ann}, set: ({ann}) -> ()}}",
                            n.text
                        ));
                    } else {
                        parts.push(format!("v_{}: {}", n.text, t.annotation(&self.applied)));
                    }
                }
                parts.join(", ")
            } else if direct_inout {
                f.params
                    .iter()
                    .map(|(n, t)| format!("v_{}: {}", n.text, parameter_type(*t)))
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                params.clone()
            };
            if emitter.sroa_enabled {
                emitter.non_sroa_vec3 = spatial_sroa::collect_non_sroa_vec3(
                    &f.body,
                    &emitter.scalar_vec3_fns,
                    &emitter.inline_fns,
                    emitter.return_vec3,
                );
            }
            let mut guards = if f.guard_arguments {
                emitter.entry_guards(f.params.iter().map(|(n, ty)| (n, *ty)), false)
            } else {
                String::new()
            };
            // Typed calls may pass values such as Panic that a native caller
            // cannot construct. Keep the table ABI available to typed callers
            // across package boundaries and after the local-function limit.
            // Preconditions and shutdown restrictions apply to both entries.
            let host_guards = (f.guard_arguments
                && called_internally.contains(&f.name.text)
                && (!emit_local || dual_inout || table_only.contains(&f.name.text)))
            .then(|| std::mem::take(&mut guards));
            if f.effects.invocation.contains(&Effect::Awaits) && part.is_some() {
                let msg = err_msg(
                    options.release,
                    "E0222",
                    "awaits requires a BindToClose handler",
                );
                emitln!(
                    guards,
                    "    assert(state.realm.inShutdownHandler(), '{msg}')"
                );
            }
            let mut pre_marks = StatementMarks::new();
            if f.checked_entry {
                for pre in &f.requires {
                    let start = guards.len();
                    let cond = emitter.expr(pre);
                    let msg = err_msg(
                        options.release && !model_trace,
                        "R0003",
                        &format!("precondition false at {}", emitter.location(pre.span.start)),
                    );
                    emitln!(guards, "    assert({cond}, \"{msg}\")");
                    if collect_map {
                        pre_marks.push((start, guards.len(), pre.span));
                    }
                }
            }
            emitter.proofs = int_proofs.remove(&f.name.text).unwrap_or_default();
            emitter.stmt_spans = collect_map.then(Vec::new);
            emitter.direct_return = direct_return;
            emitter.direct_inout_ret = if direct_inout {
                let ios = f
                    .params
                    .iter()
                    .zip(&f.inout)
                    .filter(|(_, io)| **io)
                    .map(|((n, _), _)| n.text.clone())
                    .collect();
                Some((f.result == Type::Unit, ios))
            } else {
                None
            };
            // Track the local variant separately from any mandatory public
            // wrapper. A direct inout variant may itself be the sole caller
            // of another otherwise unused direct variant.
            let optional = emit_local
                && !include_tests
                && external_entry != Some(f.name.text.as_str())
                && (dual_inout
                    || (emitter.inline_fns.contains_key(&f.name.text)
                        && !f.public
                        && !table_only.contains(&f.name.text)));
            let previous_uses = optional.then(|| std::mem::take(&mut emitter.used_local_fns));
            let mut body_prefix_len = 0usize;
            let mut body = if direct_inout {
                emitter.inout.clear();
                let mut prolog = String::new();
                for ((n, ty), io) in f.params.iter().zip(&f.inout) {
                    if *io && matches!(Applied::of(*ty, &self.applied), Some(Applied::Array(_))) {
                        emitln!(
                            prolog,
                            "  if table.isfrozen(v_{0}) then v_{0} = table.clone(v_{0}) end",
                            n.text
                        );
                        emitter.unfrozen_locals.insert(n.text.clone());
                        emitter.mutable_arrays.insert(n.text.clone());
                    }
                }
                let tail_is_return = matches!(
                    f.body.value.as_deref().map(|e| &e.kind),
                    Some(ExprKind::Return(_))
                );
                let capture_val =
                    f.body.value.is_some() && f.result != Type::Unit && !tail_is_return;
                let mode = if capture_val {
                    BlockMode::CaptureRet
                } else {
                    BlockMode::Discard
                };
                let mut inner = emitter.scoped_block(&f.body, "  ", mode);
                if !crate::check::block_always_returns(&f.body) {
                    let mut ret_vals = Vec::new();
                    if capture_val {
                        ret_vals.push("__ret".to_owned());
                    }
                    for ((n, _), io) in f.params.iter().zip(&f.inout) {
                        if *io {
                            ret_vals.push(format!("v_{}", n.text));
                        }
                    }
                    emitln!(inner, "  return {}", ret_vals.join(", "));
                }
                format!("{prolog}{inner}")
            } else {
                emit_plain_body(&mut emitter, f)
            };
            emitter.direct_return = false;
            emitter.direct_inout_ret = None;
            emitter.return_vec3 = false;
            emitter.vec3_locals.clear();
            emitter.non_sroa_vec3.clear();
            emitter.vec3_pre = None;
            let mut fn_marks = emitter.take_statement_marks(&mut body, &f.source, &f.name.text);
            let mut wrap_body = |pre: &str| {
                body_prefix_len += pre.len();
                body = format!("{pre}{body}    end)\n");
            };
            for (name, ty) in f.params.iter().rev() {
                if matches!(ty, Type::Nominal(_)) && self.is_owned_record(*ty) {
                    wrap_body(&format!(
                        "    return task_state.withPayload((v_{0} :: any).move(), function(v_{0}: any)\n",
                        name.text
                    ));
                }
                if matches!(Applied::of(*ty, &self.applied), Some(Applied::Endpoint(kind, _, one)) if kind != channels::Kind::Sender || one)
                {
                    wrap_body(&format!(
                        "    return task_state.withEndpoint(v_{0}, function(v_{0}: any)\n",
                        name.text
                    ));
                }
            }
            if let Some((n, Type::Owner(_))) = f.params.first() {
                wrap_body(&format!("    return v_{}.withOwner(function()\n", n.text));
            }
            if f.early_returns && !direct_return {
                emitter.need_early_return = true;
                wrap_body("    return catch_return(function()\n");
            }
            if f.propagates {
                emitter.need_try_result = true;
                let Type::Applied(id) = f.result else {
                    unreachable!()
                };
                wrap_body(&format!(
                    "    return catch_result(-{}, function()\n",
                    id + 1
                ));
            }
            let mut result = f.result.annotation(&self.applied);
            if f.effects.invocation.contains(&Effect::Fails) {
                emitter.need_attempt = true;
                wrap_body("    return attempt(function()\n");
                result = format!("(boolean, {result}?)");
            }
            let local_uses =
                previous_uses.map(|uses| std::mem::replace(&mut emitter.used_local_fns, uses));
            let type_params = if f.type_params > 0 {
                format!(
                    "<{}>",
                    (0..f.type_params)
                        .map(|i| format!("P{i}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            } else {
                String::new()
            };
            let local_result = if scalar_sig.as_ref().is_some_and(|s| s.return_vec3) {
                "(number, number, number)".to_owned()
            } else if direct_inout {
                let mut ret_types = Vec::new();
                if f.result != Type::Unit {
                    ret_types.push(result.clone());
                }
                for ((_, ty), io) in f.params.iter().zip(&f.inout) {
                    if *io {
                        ret_types.push(ty.annotation(&self.applied));
                    }
                }
                if ret_types.len() == 1 {
                    ret_types.pop().unwrap()
                } else {
                    format!("({})", ret_types.join(", "))
                }
            } else {
                result.clone()
            };
            let mut wrapper_map = None;
            let (raw_fn, body_offset_in_fn, public_wrapper) = if emit_local {
                let fn_header = format!(
                    "local function f_{}{}({local_params}): {}\n",
                    f.name.text, type_params, local_result
                );
                let body_offset = fn_header.len() + body_prefix_len;
                let chunk = format!("{fn_header}{body}end\n");
                let sp_wrap = if features.has_spatial && f.public && host_guards.is_none() {
                    spatial_wrap_kind(f.result, &self.applied, &self.declarations)
                } else {
                    None
                };
                let wrapper = if dual_inout {
                    // Emit standalone `{get, set}` body for external / forwarded inout callers
                    // to preserve eager write-back on panic and zero spurious `.set()` calls.
                    emitter.reset_fn_state(Some(&inout_set), false, direct_return, None);
                    if emitter.sroa_enabled {
                        emitter.non_sroa_vec3 = spatial_sroa::collect_non_sroa_vec3(
                            &f.body,
                            &emitter.scalar_vec3_fns,
                            &emitter.inline_fns,
                            false,
                        );
                    }
                    emitter.stmt_spans = collect_map.then(Vec::new);
                    let mut pub_body = emit_plain_body(&mut emitter, f);
                    let pub_marks =
                        emitter.take_statement_marks(&mut pub_body, &f.source, &f.name.text);
                    emitter.direct_return = false;
                    emitter.vec3_locals.clear();
                    emitter.non_sroa_vec3.clear();
                    emitter.vec3_pre = None;
                    // This is a separate lowering of the same source. The direct
                    // local can disappear entirely after reachability pruning.
                    let wrap_guards = if f.public { guards.as_str() } else { "" };
                    let mut wrapper = format!(
                        "function functions.f_{}{}({params}): {}\n{wrap_guards}",
                        f.name.text, type_params, result
                    );
                    if sp_wrap.is_some() {
                        emitln!(wrapper, "    local _r = (function(): {result}");
                    }
                    if f.early_returns && !direct_return {
                        emitter.need_early_return = true;
                        wrapper.push_str("    return catch_return(function()\n");
                    }
                    wrapper_map = Some((wrapper.len(), pub_marks));
                    wrapper.push_str(&pub_body);
                    if f.early_returns && !direct_return {
                        wrapper.push_str("    end)\n");
                    }
                    if let Some(kind) = sp_wrap {
                        emitln!(
                            wrapper,
                            "    end)()\n    return {}",
                            wrap_spatial_value("_r", kind)
                        );
                    }
                    wrapper.push_str("end\n");
                    Some(wrapper)
                } else if f.public {
                    let arg_names = if let Some(sig) = &scalar_sig {
                        f.params
                            .iter()
                            .zip(&sig.param_vec3)
                            .map(|((n, _), &is_v3)| {
                                if is_v3 {
                                    format!("v_{0}[1], v_{0}[2], v_{0}[3]", n.text)
                                } else {
                                    format!("v_{}", n.text)
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(", ")
                    } else {
                        f.params
                            .iter()
                            .map(|(n, _)| format!("v_{}", n.text))
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    let call = format!("f_{}({arg_names})", f.name.text);
                    let ret_body = if scalar_sig.as_ref().is_some_and(|s| s.return_vec3) {
                        emitter.need_spatial_helpers.insert("sp_vec_raw");
                        format!("    local _rx, _ry, _rz = {call}\n    return table.freeze(sp_vec_raw(_rx, _ry, _rz))\n")
                    } else {
                        format!(
                            "{}\n",
                            spatial_ret_stmts(
                                &call,
                                sp_wrap,
                                f.effects.invocation.contains(&Effect::Fails),
                                "\n",
                                "    "
                            )
                        )
                    };
                    Some(format!(
                        "function functions.f_{}{}({params}): {}\n{guards}{ret_body}end\n",
                        f.name.text, type_params, result
                    ))
                } else {
                    None
                };
                (chunk, body_offset, wrapper)
            } else {
                let fn_header = format!(
                    "function functions.f_{}{}({params}): {}\n",
                    f.name.text, type_params, result
                );
                // Checked entry points have no local variant. Rebase body
                // marks to the start of the guards so individual requires
                // clauses and ordinary statements share one coordinate space.
                let body_offset = fn_header.len();
                let prefix = guards.len() + body_prefix_len;
                for (start, end, _) in &mut fn_marks {
                    *start += prefix;
                    *end += prefix;
                }
                fn_marks.extend(pre_marks);
                let chunk = format!("{fn_header}{guards}{body}end\n");
                (chunk, body_offset, None)
            };
            let names = do_mangle.then_some(&local_fn_map);
            let name_variant = |chunk: String| name_luau_chunk(chunk, names, false).0;
            let map_source = emitter.source;
            let mut write_variant = |out: &mut String,
                                     raw_fn: String,
                                     body_offset_in_fn: usize,
                                     fn_marks: StatementMarks| {
                let fn_start = out.len();
                let (emitted_fn, offset_map) = name_luau_chunk(raw_fn, names, collect_map);
                out.push_str(&emitted_fn);
                let fn_end = out.len();
                if collect_map {
                    let (file, pr_line, pr_col) =
                        sourcemap::resolve_location(&f.source, map_source, f.name.span);
                    raw_map.push(sourcemap::RawEntry {
                        start_byte: fn_start,
                        end_byte: fn_end,
                        file,
                        pr_line,
                        pr_col,
                        symbol: f.name.text.clone(),
                    });
                    for (rel_start, rel_end, span) in fn_marks {
                        let (file, pr_line, pr_col) =
                            sourcemap::resolve_location(&f.source, map_source, span);
                        let raw_start = body_offset_in_fn + rel_start;
                        let raw_end = body_offset_in_fn + rel_end;
                        let (mapped_start, mapped_end) = if !offset_map.is_empty() {
                            (
                                fn_start + offset_map[raw_start],
                                fn_start + offset_map[raw_end],
                            )
                        } else {
                            (fn_start + raw_start, fn_start + raw_end)
                        };
                        raw_map.push(sourcemap::RawEntry {
                            start_byte: mapped_start,
                            end_byte: mapped_end,
                            file,
                            pr_line,
                            pr_col,
                            symbol: f.name.text.clone(),
                        });
                    }
                }
                fn_start..fn_end
            };
            let direct_range = write_variant(&mut out, raw_fn, body_offset_in_fn, fn_marks);
            if emitter.inline_fns.contains_key(&f.name.text) {
                let p = std::mem::take(&mut emitter.proofs);
                emitter.inline_proofs.insert(f.name.text.clone(), p);
            }
            if let Some(uses) = local_uses {
                optional_locals.push((f.name.text.clone(), direct_range, uses));
            }
            if let Some(wrapper) = public_wrapper {
                if let Some((offset, marks)) = wrapper_map {
                    write_variant(&mut out, wrapper, offset, marks);
                } else {
                    out.push_str(&name_variant(wrapper));
                }
            }
            if let Some(guards) = host_guards {
                let name = &f.name.text;
                host_entries.insert(name.as_str());
                let args = f
                    .params
                    .iter()
                    .map(|(n, _)| format!("v_{}", n.text))
                    .collect::<Vec<_>>()
                    .join(", ");
                let kind = features
                    .has_spatial
                    .then(|| spatial_wrap_kind(f.result, &self.applied, &self.declarations))
                    .flatten();
                let ret = spatial_ret_stmts(
                    &format!("functions.f_{name}({args})"),
                    kind,
                    f.effects.invocation.contains(&Effect::Fails),
                    "\n",
                    "    ",
                );
                out.push_str(&name_variant(format!(
                    "function functions.entry_{name}{type_params}({params}): {result}\n{guards}{ret}\nend\n"
                )));
                if has_callables && table_only.contains(name) {
                    register_named_callables = true;
                    emitln!(
                        out,
                        "callable_impl[functions.entry_{name}] = functions.f_{name}"
                    );
                }
            }
            if f.checked_return {
                let mut wrapper = String::new();
                let mut post_marks = StatementMarks::new();
                emitter.proofs = Default::default();
                for (index, place) in f.snapshots.iter().enumerate() {
                    let ty = f
                        .params
                        .iter()
                        .find(|(n, _)| n.text == place.root.text)
                        .and_then(|(_, t)| match t {
                            Type::Nominal(id) => match &self.declarations[*id].shape {
                                Shape::Record(fields) => fields
                                    .iter()
                                    .find(|(n, _)| n.text == place.fields[0].text)
                                    .map(|(_, t)| *t),
                                _ => None,
                            },
                            _ => None,
                        });
                    let raw_old = emitter.raw(place);
                    let captured = match ty {
                        Some(t)
                            if matches!(Applied::of(t, &self.applied), Some(Applied::Map(..))) =>
                        {
                            format!("{}({raw_old})", emitter.map_helper("map_snapshot"))
                        }
                        Some(
                            Type::Spatial(_) | Type::Param(_) | Type::Nominal(_) | Type::Applied(_),
                        ) => {
                            format!("snapshot({raw_old})")
                        }
                        _ => raw_old,
                    };
                    emitln!(wrapper, "    local contract_old_{index} = {captured}");
                    let kind = if matches!(ty, Some(Type::Applied(_))) {
                        "collection"
                    } else {
                        "scalar"
                    };
                    emitter.copies.push(format!(
                        "{} {}.{}: capture one {kind} at contract entry",
                        emitter.location(place.root.span.start),
                        place.root.text,
                        place.fields[0].text
                    ));
                }
                let args = f
                    .params
                    .iter()
                    .map(|(p, _)| format!("v_{}", p.text))
                    .collect::<Vec<_>>()
                    .join(", ");
                emitln!(
                    wrapper,
                    "    local v_result = functions.f_{}({args})",
                    f.name.text
                );
                for post in &f.ensures {
                    if let Some(sites) = &mut emitter.check_sites {
                        sites.push(release_checks::CheckSite {
                            file: emitter.file.clone(),
                            function: emitter.function.clone(),
                            span: post.span,
                            operation: "postcondition",
                            status: "retained",
                            proof: None,
                            float_proof: None,
                        });
                    }
                    let start = wrapper.len();
                    let cond = emitter.expr(post);
                    let msg = err_msg(
                        options.release && !model_trace,
                        "R0006",
                        &format!(
                            "postcondition false at {}",
                            emitter.location(post.span.start)
                        ),
                    );
                    emitln!(wrapper, "    assert({cond}, \"{msg}\")");
                    if collect_map {
                        post_marks.push((start, wrapper.len(), post.span));
                    }
                }
                let header = format!(
                    "function functions.post_{}({params}): {result}\n",
                    f.name.text
                );
                let post_fn = format!("{header}{wrapper}    return v_result\nend\n");
                write_variant(&mut out, post_fn, header.len(), post_marks);
            }
            if let Chunk::Measure(plan) = &mut chunk {
                plan.record(
                    position,
                    &out[start..],
                    &emitter.parallel_worker_defs[worker_start..],
                );
            }
        }
        match &mut chunk {
            Chunk::Measure(plan) => {
                plan.hosts
                    .extend(host_entries.iter().copied().map(str::to_owned));
                plan.units.clone_from(&emitter.unit_enum_singletons);
            }
            Chunk::Coordinator(plan, _) => {
                host_entries.extend(plan.hosts.iter().map(String::as_str));
                emitter.unit_enum_singletons.clone_from(&plan.units);
            }
            _ => {}
        }
        emitter.proofs = Default::default();
        emitter.checked_caller = false;
        emitter.bounds = &[];
        emitter.inout.clear();
        // Locals can only call earlier locals, so a reverse pass suffices.
        for (name, range, uses) in optional_locals.into_iter().rev() {
            if emitter.used_local_fns.contains(&name) {
                emitter.used_local_fns.extend(uses);
            } else {
                // Keep source maps identical to the actual optimized chunk.
                // Reverse order keeps each remaining removal range stable.
                raw_map.retain_mut(|entry| {
                    if entry.start_byte >= range.end {
                        entry.start_byte -= range.len();
                        entry.end_byte -= range.len();
                        true
                    } else {
                        entry.start_byte < range.start
                    }
                });
                out.replace_range(range, "");
            }
        }
        let workers_offset = out.len();
        // Dependency initializers can call into the engine, send messages,
        // or use bundled helpers. Install all three before loading packages.
        if let Chunk::Coordinator(plan, path) = &chunk {
            plan.install(&mut out, path);
        }
        if let Some(root) = slot.filter(|p| p.root) {
            root.write_requires(&mut out);
        }
        if let Some(init) = slot.and_then(|part| self.initializers.get(&part.source)) {
            emitln!(
                out,
                "if not (state :: any).in_actor then functions.f_{init}(state.realm.app) end"
            );
        }
        let task_entry = features.has_scopes && !matches!(target, Target::Module);
        if task_entry {
            out.push_str("task_entry(function()\n");
        }
        match target {
            Target::Module if imports => out.push_str("end\n"),
            Target::Module => {
                if part.is_some()
                    && self
                        .functions
                        .iter()
                        .any(|f| f.public && f.name.text == "start")
                {
                    out.push_str("if not (state :: any).in_actor then functions.f_start() end\n");
                }
                out.push_str("return {\n");
                for constant in self.constants.iter().filter(|c| c.public) {
                    constant.emit_export(&mut out);
                }
                if emit_remotes {
                    out.push_str("    [\"$remotes\"] = remote_endpoints,\n");
                }
                if part.is_some() {
                    out.push_str("    [\"$realm\"] = state.realm,\n");
                    out.push_str("    [\"$parallel\"] = (state :: any).parallel_ops,\n");
                }
                if emitter.profile_runtime && part.is_none() {
                    out.push_str("    [\"$profileEvents\"] = profile_events,\n    [\"$profileCalls\"] = profile_calls,\n");
                }
                if emitter.need_parallel && part.is_none() {
                    out.push_str("    [\"$parallel\"] = parallel_ops,\n");
                }
                if features.has_ui && part.is_none() {
                    out.push_str("    [\"$uiHost\"] = ui_host,\n");
                }
                if features.has_analytics && part.is_none() {
                    out.push_str("    [\"$analyticsEvents\"] = engine.analyticsEvents,\n");
                }
                if features.has_engine {
                    out.push_str("    [\"$engineHandle\"] = engine.wrap,\n");
                    out.push_str("    [\"$engineCounts\"] = engine.counts,\n");
                }
                if features.has_spatial {
                    for helper in [
                        "fromVector3",
                        "fromCFrame",
                        "toVector3",
                        "toCFrame",
                        "toColor3",
                    ] {
                        emitln!(out, "    [\"${helper}\"] = engine.spatial.{helper},");
                    }
                }
                for f in &self.functions {
                    if f.public {
                        if host_entries.contains(f.name.text.as_str()) {
                            emitln!(out, "    [\"{0}\"] = functions.entry_{0},", f.name.text);
                            continue;
                        }
                        let need_export_freeze =
                            features.has_spatial && !emitter.local_fns.contains(&f.name.text);
                        let wrap_kind = if need_export_freeze {
                            spatial_wrap_kind(f.result, &self.applied, &self.declarations)
                        } else {
                            None
                        };
                        if let Some(kind) = wrap_kind {
                            let fails = f.effects.invocation.contains(&Effect::Fails);
                            let call = format!("(functions.f_{} :: any)(...)", f.name.text);
                            let sig = if fails { "(boolean, any)" } else { "any" };
                            let body = spatial_ret_stmts(&call, Some(kind), fails, "; ", "");
                            emitln!(
                                out,
                                "    [\"{}\"] = function(...: any): {sig} {body} end,",
                                f.name.text
                            );
                        } else {
                            emitln!(out, "    [\"{0}\"] = functions.f_{0},", f.name.text);
                        }
                    }
                }
                // Leave the last export until runtime_bindings has counted
                // host reads, without counting the setter itself.
                if !injectable {
                    out.push_str("}\n");
                }
            }
            Target::Tests
            | Target::SeededTests(_)
            | Target::FilteredTests(..)
            | Target::PlannedTests { .. }
            | Target::ReportedTests { .. } => {
                let structured = matches!(
                    target,
                    Target::ReportedTests { .. } | Target::PlannedTests { .. }
                );
                let root_only = matches!(
                    target,
                    Target::ReportedTests {
                        root_only: true,
                        ..
                    }
                );
                let (seed, filter, collect_outcomes) = match target {
                    Target::PlannedTests { seed, plan } => (seed, plan.filter, true),
                    Target::Tests => (property::DEFAULT_PROPERTY_SEED, None, false),
                    Target::SeededTests(seed) => (seed, None, false),
                    Target::FilteredTests(seed, filter)
                    | Target::ReportedTests { seed, filter, .. } => (seed, filter, true),
                    _ => unreachable!(),
                };
                let plan = match target {
                    Target::PlannedTests { plan, .. } => plan,
                    _ => TestPlan {
                        filter,
                        root_only,
                        ..TestPlan::default()
                    },
                };
                if let Some(schedule) = plan.schedule {
                    schedule.emit(&mut out, task_entry)?;
                }
                if collect_outcomes {
                    out.push_str(
                        "local function __pr_escape(s: string): string\n    return (string.gsub(string.gsub(string.gsub(string.gsub(s, '\\\\', '\\\\\\\\'), '\\n', '\\\\n'), '\\r', '\\\\r'), '\\t', '\\\\t'))\nend\n",
                    );
                }
                if structured {
                    out.push_str(include_str!("../test_report.luau"));
                }
                for (index, t) in self.planned_tests(plan) {
                    if report {
                        emitter.function.clone_from(&t.name.text);
                        emitter.file = t.source.as_ref().map(|s| s.path.clone());
                    }
                    emitter.reset_fn_state(None, false, false, None);
                    emitter.spare_locals =
                        stmt::spare_locals(&t.body, t.params.as_ref().map_or(0, Vec::len));
                    if emitter.sroa_enabled {
                        emitter.non_sroa_vec3 = spatial_sroa::collect_non_sroa_vec3(
                            &t.body,
                            &emitter.scalar_vec3_fns,
                            &emitter.inline_fns,
                            false,
                        );
                    }
                    emitter.source = t
                        .source
                        .as_ref()
                        .and_then(|s| self.generated_sources.get(&s.path));
                    emitter.stmt_spans = collect_map.then(Vec::new);
                    let mut code = String::new();
                    let cases = t.params.as_ref().map(|params| {
                        let cases = property::Cases::new(self, params, seed);
                        cases.emit_bindings(params, &mut code);
                        cases
                    });
                    code.push_str(&emitter.block(&t.body, "    "));
                    let mut code = name_luau_chunk(code, None, false).0;
                    let test_marks = emitter.take_statement_marks(
                        &mut code,
                        &t.source,
                        &format!("test \"{}\"", t.name.text),
                    );
                    let test_start = out.len();
                    if plan.schedule.is_some() {
                        out.push_str("__pr_order.start()\n");
                    }
                    if features.has_scopes {
                        out.push_str("task_state.virtualTime = 0\n");
                    }
                    if let Some(config) = &t.providers {
                        let time = config
                            .time
                            .map_or_else(|| "nil".into(), |n| format!("{n:?}"));
                        let input = config.services.contains(&crate::providers::Service::Input);
                        emitln!(out, "do\n    local __original = engine\n    local __time = task_state.virtualTime\n    local __provided: any\n    engine, __provided = __provide({time},{input})");
                    }
                    if structured {
                        out.push_str("do\n    local __pr_row = '-'\n    local __ok, __err = xpcall(function()\n");
                    } else if collect_outcomes {
                        out.push_str("do\n    local __ok, __err = xpcall(function()\n");
                    }
                    let body_start = if let Some(cases) = cases {
                        let location = emitter.source.map(|s| s.location(t.name.span.start));
                        let start = cases.emit(t, seed, location, &code, &mut out, structured);
                        structured.then_some(start)
                    } else if t.body.value.is_some() {
                        out.push_str(if collect_outcomes {
                            "    local _ = (function()\n"
                        } else {
                            "do local _ = (function()\n"
                        });
                        let start = out.len();
                        out.push_str(&code);
                        out.push_str(if collect_outcomes {
                            "    end)()\n"
                        } else {
                            "end)() end\n"
                        });
                        Some(start)
                    } else {
                        if !collect_outcomes {
                            out.push_str("do\n");
                        }
                        let start = out.len();
                        out.push_str(&code);
                        if !collect_outcomes {
                            out.push_str("end\n");
                        }
                        Some(start)
                    };
                    if collect_outcomes {
                        // Keep xpcall's second result present even on success.
                        out.push_str("    return nil\n");
                    }
                    let describe = if task_entry {
                        "task_runtime.describe"
                    } else {
                        "function(e: any): string return debug.traceback(tostring(e), 2) end"
                    };
                    if structured {
                        let schedule = if plan.schedule.is_some() {
                            ", __pr_order.report()"
                        } else {
                            ""
                        };
                        emitln!(out, "    end, {describe})\n    __pr_report({index}, {}, __ok, __err, __pr_row{schedule})\nend", strings::luau_literal(&t.name.text));
                    } else if collect_outcomes {
                        emitln!(
                            out,
                            "    end, {describe})\n    if __ok then\n        print('__PRISTINE_TEST_PASS__\\t' .. __pr_escape({0:?}))\n    else\n        print('__PRISTINE_TEST_FAIL__\\t' .. __pr_escape({0:?}) .. '\\t' .. __pr_escape(tostring(__err)))\n    end\nend",
                            t.name.text
                        );
                    }
                    if t.providers.is_some() {
                        if host == engine::Host::REngine {
                            out.push_str("    __provided.close()\n");
                        }
                        out.push_str(
                            "    engine = __original\n    task_state.virtualTime = __time\nend\n",
                        );
                    }
                    let test_end = out.len();
                    if collect_map {
                        let label = format!("test \"{}\"", t.name.text);
                        let (file, pr_line, pr_col) =
                            sourcemap::resolve_location(&t.source, emitter.source, t.name.span);
                        raw_map.push(sourcemap::RawEntry {
                            start_byte: test_start,
                            end_byte: test_end,
                            file,
                            pr_line,
                            pr_col,
                            symbol: label.clone(),
                        });
                        if let Some(body_start) = body_start {
                            for (rel_start, rel_end, span) in test_marks {
                                let (file, pr_line, pr_col) =
                                    sourcemap::resolve_location(&t.source, emitter.source, span);
                                raw_map.push(sourcemap::RawEntry {
                                    start_byte: body_start + rel_start,
                                    end_byte: body_start + rel_end,
                                    file,
                                    pr_line,
                                    pr_col,
                                    symbol: label.clone(),
                                });
                            }
                        }
                    }
                }
            }
            Target::ModelTrace { model, choices } => {
                let machine = self.machine(model).expect("checked above");
                let none = if super::array_uses_sentinel(machine.step.params[1].1, &self.applied) {
                    "present_none"
                } else {
                    "nil"
                };
                let roots = [
                    machine.initial,
                    machine.actions,
                    machine.step,
                    machine.invariant,
                ]
                .map(|f| format!("functions.f_{}", f.name.text))
                .join(", ");
                let trace = choices
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                out.push_str(include_str!("../explore/replay.luau"));
                emitln!(out, "replay_model({roots}, {{{trace}}}, {none})");
            }
            Target::Call(name, args) => {
                self.check_entry(name, args)?;
                let f = self.functions.iter().find(|f| f.name.text == name).unwrap();
                self.check_cli_result(f)?;
                if args.iter().any(Value::contains_engine) {
                    return Err(error(
                        "E0302",
                        f.name.span,
                        "engine handles require a native module host",
                    ));
                }
                let direct_cli = !f.public && emitter.direct_inout_fns.contains_key(name);
                let args = args
                    .iter()
                    .zip(&f.inout).zip(&f.params).map(|((v, io), (_, t))| {
                        emitter.require_literal_helpers(v);
                        let literal = v.luau_literal(&self.applied);
                        if !io || direct_cli { return literal; }
                        let ty = t.luau();
                        format!("(function() local value: {ty} = {literal}; return {{get = function() return value end, set = function(x: {ty}) value = x end}} end)()")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let callee = if f.public && host_entries.contains(name) {
                    format!("functions.entry_{name}")
                } else if !f.public && emitter.local_fns.contains(name) {
                    if let Some(mangled) = local_fn_map.get(name) {
                        mangled.clone()
                    } else {
                        format!("f_{name}")
                    }
                } else {
                    format!("functions.f_{name}")
                };
                if f.effects.invocation.contains(&Effect::Fails) {
                    emitln!(out, "local ok, payload = {callee}({args})");
                    let msg = err_msg(options.release, "R0004", "operation failed");
                    emitln!(out, "assert(ok, '{msg}')");
                    emitln!(
                        out,
                        "local result = payload :: {}",
                        f.result.annotation(&self.applied)
                    );
                } else if direct_cli && f.result == Type::Unit {
                    emitln!(out, "local _ = {callee}({args})\nlocal result: true = true");
                } else {
                    emitln!(
                        out,
                        "local result: {} = {callee}({args})",
                        f.result.annotation(&self.applied)
                    );
                }
                if matches!(f.result, Type::Applied(_) | Type::Nominal(_)) {
                    out.push_str(&self.display_result(f.result));
                } else {
                    emitln!(out, "print({})", display_expr(f.result, "result"));
                }
            }
        }
        if task_entry {
            out.push_str("end)\n");
        }
        if !emitter.parallel_worker_defs.is_empty() {
            // Each worker is a separate closure. Name it independently and
            // rebase its marks after all preceding workers have been rewritten.
            let mut defs = String::new();
            let mut marks = emitter.worker_marks.drain(..);
            let ordinary = raw_map.len();
            for worker in emitter.parallel_worker_defs.drain(..) {
                let entries = marks.next().unwrap_or_default();
                let (code, offsets) = name_luau_chunk(
                    worker,
                    do_mangle.then_some(&local_fn_map),
                    !entries.is_empty(),
                );
                let base = workers_offset + defs.len();
                let rebase = |i: usize| base + if offsets.is_empty() { i } else { offsets[i] };
                for mut entry in entries {
                    entry.start_byte = rebase(entry.start_byte);
                    entry.end_byte = rebase(entry.end_byte);
                    raw_map.push(entry);
                }
                defs.push_str(&code);
            }
            let defs_len = defs.len();
            out.insert_str(workers_offset, &defs);
            for entry in &mut raw_map[..ordinary] {
                if entry.start_byte >= workers_offset {
                    entry.start_byte += defs_len;
                    entry.end_byte += defs_len;
                }
            }
        }
        let pre_insert_len = out.len();
        let insert_rt = |out: &mut String, at: usize, chunk: &str| {
            if options.release {
                out.insert_str(at, &strip_luau_comments(chunk));
            } else {
                out.insert_str(at, chunk);
            }
        };
        let (valid_array_luau, array_snapshot_luau) = include_str!("../array.luau")
            .split_once("-- Snapshot")
            .unwrap();
        let (array_ops_luau, array_at_luau) = include_str!("../array_ops.luau")
            .split_once("-- ArrayAt\n")
            .unwrap();
        if emitter.need_array_at {
            insert_rt(&mut out, mutation_offset, array_at_luau);
        }
        if emitter.need_arr_at_or {
            out.insert_str(
                mutation_offset,
                "local function arr_at_or(items: any, index: number, fallback: any): any\n    local item = items[index + 1]\n    if item ~= nil then return item end\n    return fallback\nend\n",
            );
        }
        if !emitter.unit_enum_singletons.is_empty() {
            // Share one module local and one closure capture regardless of
            // how many unit variants a function mentions.
            let mut singletons = String::from("local UE_values = table.freeze({\n");
            for &(id, ref variant) in &emitter.unit_enum_singletons {
                let tbl = format!("{{tag = '{variant}' :: '{variant}'}}");
                let rhs = if installer {
                    format!("state.package.units.v_{id}_{variant}")
                } else if emitter.needs_seal(Type::Nominal(id)) {
                    format!("seal({id}, {tbl})")
                } else {
                    format!("table.freeze({tbl})")
                };
                emitln!(singletons, "    v_{id}_{variant} = {rhs} :: T_{id},");
            }
            singletons.push_str("})\n");
            out.insert_str(mutation_offset, &singletons);
        }
        if emitter.need_empty_array {
            out.insert_str(
                mutation_offset,
                if installer {
                    "local empty_array: any = state.package.empty_array\n"
                } else {
                    "local empty_array: any = table.freeze({})\n"
                },
            );
        }
        if emitter.need_int_text {
            out.insert_str(
                mutation_offset,
                "local function n_int_text(v: number): string\n    if v == 0 then return \"0\" end\n    if v >= -9999999999999 and v <= 9999999999999 then return tostring(v) end\n    return string.format(\"%.0f\", v)\nend\n",
            );
        }
        let oob_msg = err_msg(
            options.release && !model_trace,
            "R0001",
            "array index out of bounds",
        );
        if emitter.need_arr_set_raw {
            out.insert_str(
                mutation_offset,
                &format!(
                    "local function arr_set_raw<T>(items: {{T}}, index: number, value: T)\n    if items[index + 1] == nil then error(\"{oob_msg}\", 0) end\n    items[index + 1] = value\nend\n"
                ),
            );
        }
        if emitter.need_arr_set_local {
            out.insert_str(
                mutation_offset,
                &format!(
                    "local function arr_set_local<T>(items: {{T}}, index: number, value: T): {{T}}\n    if items[index + 1] == nil then error(\"{oob_msg}\", 0) end\n    if table.isfrozen(items) then items = table.clone(items) end\n    items[index + 1] = value\n    return items\nend\n"
                ),
            );
        }
        if emitter.need_arr_dec {
            out.insert_str(
                mutation_offset,
                "local function arr_dec(v: any): any return if v == present_none then nil else v end\n",
            );
        }
        if emitter.need_arr_enc {
            out.insert_str(
                mutation_offset,
                "local function arr_enc(v: any): any return if v == nil then present_none else v end\n",
            );
        }
        if emitter.need_arr_push_local {
            out.insert_str(
                mutation_offset,
                "local function arr_push_local<T>(items: {T}, value: T): {T}\n    if table.isfrozen(items) then items = table.clone(items) end\n    table.insert(items, value)\n    return items\nend\n",
            );
        }
        let (try_result_luau, early_return_luau) = include_str!("../try_result.luau")
            .split_once("-- EarlyReturn\n")
            .unwrap();
        if emitter.need_early_return {
            insert_rt(&mut out, mutation_offset, early_return_luau);
        }
        if emitter.need_try_result {
            insert_rt(&mut out, mutation_offset, try_result_luau);
        }
        if emitter.need_callable_body {
            let mut callable = format!("{}\n", include_str!("../callable.luau"));
            if options.release {
                callable = strip_luau_comments(&callable)
                    .replace("\"E0301: invalid callable\"", "\"E0301\"");
            }
            out.insert_str(mutation_offset, &callable);
        }
        if emitter.need_seal_closure {
            insert_rt(&mut out, mutation_offset, include_str!("../closure.luau"));
        }
        if emitter.need_seal_closure || emitter.need_callable_body || register_named_callables {
            out.insert_str(
                mutation_offset,
                if part.is_some() {
                    "local callable_impl = state.callable_impl\n"
                } else {
                    "local callable_impl = setmetatable({} :: {[any]: any}, {__mode = 'k'})\n"
                },
            );
        }
        if !emitter.need_spatial_helpers.is_empty() {
            let sp_code = emit_spatial_helpers(
                &emitter.need_spatial_helpers,
                options.release && !model_trace,
            );
            insert_rt(&mut out, mutation_offset, &sp_code);
        }
        if emitter.need_parallel {
            let init = if part.is_some() {
                format!(
                    "{}local _par_state: any = state\nlocal parallel_workers: {{[string]: (any, any) -> any}} = _par_state.parallel_workers or {{}}\n_par_state.parallel_workers = parallel_workers\nlocal parallel_codecs: {{[string]: any}} = _par_state.parallel_codecs or {{}}\n_par_state.parallel_codecs = parallel_codecs\nlocal parallel_ops = _par_state.parallel_ops or new_parallel_ops(parallel_workers, parallel_codecs)\n_par_state.parallel_ops = parallel_ops\n",
                    parallel::RUNTIME_LUAU
                )
            } else {
                format!(
                    "{}local parallel_workers: {{[string]: (any, any) -> any}} = {{}}\nlocal parallel_codecs: {{[string]: any}} = {{}}\nlocal parallel_ops = new_parallel_ops(parallel_workers, parallel_codecs)\n",
                    parallel::RUNTIME_LUAU
                )
            };
            insert_rt(&mut out, mutation_offset, &init);
        }
        if emitter.need_array_ops {
            let mut ops = array_ops_luau.to_owned();
            if options.release && !model_trace {
                ops = strip_luau_comments(&ops)
                    .replace("\"R0001: array index out of bounds\"", "\"R0001\"");
            }
            out.insert_str(mutation_offset, &ops);
        }
        let (json_aot_code, needs_decimal) =
            json_aot::emit_aot_codecs(&mut emitter, has_present_none);
        if !json_aot_code.is_empty() {
            out.insert_str(mutation_offset, &json_aot_code);
        }
        if emitter.need_json_codec {
            let seal_arg = if has_seal { "seal" } else { "nil" };
            let map_sizes_arg = if has_maps { "map_sizes" } else { "nil" };
            let present_none_arg = if has_present_none {
                "present_none"
            } else {
                "nil"
            };
            let json_luau = format!(
                "{}local json_codec = newJsonCodec({seal_arg}, {map_sizes_arg}, {present_none_arg})\n{}",
                include_str!("../json_codec.luau"),
                emitter.json_schemas.definitions
            );
            insert_rt(&mut out, mutation_offset, &json_luau);
        }
        if emitter.need_json_codec || needs_decimal {
            insert_rt(
                &mut out,
                mutation_offset,
                include_str!("../json_number.luau"),
            );
        }
        if emitter.need_array_snapshot_1 {
            // Infer the whole table, since inferring just the element
            // widens {true} to the incompatible invariant type {boolean}.
            out.insert_str(
                mutation_offset,
                "local function array_snapshot_1<T>(items: T & {}): T\n    return if table.isfrozen(items) then items else table.freeze(table.clone(items)) :: typeof(items)\nend\n",
            );
        }
        if emitter.need_array_snapshot {
            insert_rt(
                &mut out,
                mutation_offset,
                &format!("-- Snapshot{array_snapshot_luau}"),
            );
        }
        if emitter.need_valid_array {
            insert_rt(&mut out, mutation_offset, valid_array_luau);
        }
        if emitter.need_same_value {
            let (_, same_value_luau) = include_str!("../nominal.luau")
                .split_once("\nlocal function same_value")
                .unwrap();
            insert_rt(
                &mut out,
                mutation_offset,
                &format!("local function same_value{same_value_luau}"),
            );
        }
        if !emitter.map_helpers.is_empty() {
            let map_code =
                runtime_helpers(include_str!("../maps.luau"), &mut emitter.map_helpers).concat();
            insert_rt(
                &mut out,
                maps_offset.expect("map helper requires map state"),
                &map_code,
            );
        }
        if emitter.need_realm_host {
            out.insert_str(
                header_len,
                if part.is_some() {
                    "local realm_host: any = state.realm\n"
                } else {
                    "local realm_host: any = nil\n"
                },
            );
        }
        if emitter.string_runtime {
            insert_rt(&mut out, header_len, include_str!("../string_ops.luau"));
        }
        if emitter.byte_runtime {
            insert_rt(&mut out, header_len, include_str!("../byte_ops.luau"));
        }
        if emitter.loop_runtime {
            insert_rt(
                &mut out,
                header_len,
                include_str!("../finite_iteration.luau"),
            );
        }
        if installer_scene {
            insert_rt(
                &mut out,
                header_len,
                concat!(
                    "local sceneRoot: any = game\n",
                    include_str!("../scene.luau")
                ),
            );
        }
        let need_failure = emitter.need_failure_token
            || emitter.need_succeed
            || emitter.need_propagate
            || emitter.need_attempt;
        let control = emitter.loop_runtime
            || need_failure
            || emitter.need_try_result
            || emitter.need_early_return;
        let (bindings, uses_engine, uses_tasks) = emitter.runtime_bindings(
            &out[header_len..],
            part,
            installer,
            &callable_bounds,
            self.has_asset_types.then_some(&self.assets),
        );
        let task_host = features.has_scopes || has_engine && (!model_trace || uses_engine);
        insert_rt(&mut out, header_len, &bindings);
        out.insert_str(header_len, &emitter.runtime(installer));
        insert_rt(
            &mut out,
            header_len,
            &profile::runtime(part.is_some(), task_host, emitter.profile_runtime, control),
        );
        let install_host = !deferred_host || uses_tasks || emitter.profile_runtime || control;
        if deferred_host && install_host {
            out.insert_str(header_len, DEFAULT_HOST);
        }
        if model_trace {
            // Optimization can lower even a complete vector operation to
            // scalars. Bind the datatype adapter only if a real use survived.
            if uses_engine {
                let mut adapter = String::new();
                if !features.has_scopes {
                    adapter.push_str(DEFAULT_HOST);
                }
                engine::emit_runtime(&mut adapter, host, features, &target);
                insert_rt(&mut out, header_len, &adapter);
            } else if self.features.has_engine || self.test_features.has_engine {
                // Shared type IDs can still refer to the opaque handle alias.
                out.insert_str(header_len, "type EngineHandle = typeof(newproxy(false))\n");
            }
        }
        // Only prepended helpers move source positions. An unused setter
        // remains callable for hosts that install it on every scope module.
        let shift = out.len() - pre_insert_len;
        if injectable {
            out.push_str(if install_host {
                "    [\"$setTaskHost\"] = function(host: any) task_state = host end,\n}\n"
            } else {
                "    [\"$setTaskHost\"] = function(_host: any) end,\n}\n"
            });
        }
        let map = if collect_map {
            sourcemap::SourceMap::from_raw(&out, shift, raw_map)
        } else {
            sourcemap::SourceMap::default()
        };
        Ok((
            out,
            emitter.copies,
            emitter.check_sites.unwrap_or_default(),
            map,
        ))
    }

    fn compute_sealed_types(&self, linked: bool) -> (HashSet<usize>, HashSet<usize>, bool) {
        if linked {
            return (HashSet::new(), HashSet::new(), true);
        }
        let mut sealed = (HashSet::new(), HashSet::new());
        fn mark(
            ty: Type,
            applied: &[Applied],
            declarations: &[Declaration],
            out: &mut (HashSet<usize>, HashSet<usize>),
        ) {
            match ty {
                Type::Nominal(id) => {
                    if !out.0.insert(id) {
                        return;
                    }
                    if let Some(decl) = declarations.iter().find(|d| d.id == Type::Nominal(id)) {
                        match &decl.shape {
                            Shape::Record(fields) => {
                                for (_, ft) in fields {
                                    mark(*ft, applied, declarations, out);
                                }
                            }
                            Shape::Enum(variants) => {
                                for (_, fields) in variants {
                                    for (_, ft) in fields {
                                        mark(*ft, applied, declarations, out);
                                    }
                                }
                            }
                        }
                    }
                }
                Type::Applied(id) => {
                    if !out.1.insert(id) {
                        return;
                    }
                    match &applied[id] {
                        Applied::Array(t)
                        | Applied::Option(t)
                        | Applied::Atom(t)
                        | Applied::Set(t)
                        | Applied::Completion(t)
                        | Applied::Admission(t)
                        | Applied::Outcome(t)
                        | Applied::Endpoint(_, t, _) => mark(*t, applied, declarations, out),
                        Applied::Map(a, b) | Applied::Result(a, b) => {
                            mark(*a, applied, declarations, out);
                            mark(*b, applied, declarations, out);
                        }
                        Applied::Tuple(ts) => {
                            for &t in ts {
                                mark(t, applied, declarations, out);
                            }
                        }
                        Applied::Callable(c) => {
                            for &p in &c.params {
                                mark(p, applied, declarations, out);
                            }
                            mark(c.result, applied, declarations, out);
                        }
                    }
                }
                _ => {}
            }
        }
        for d in &self.declarations {
            if d.resource {
                mark(d.id, &self.applied, &self.declarations, &mut sealed);
            }
        }
        for (id, shape) in self.applied.iter().enumerate() {
            if matches!(
                shape,
                Applied::Atom(_)
                    | Applied::Set(_)
                    | Applied::Map(..)
                    | Applied::Endpoint(..)
                    | Applied::Completion(_)
                    | Applied::Admission(_)
                    | Applied::Outcome(_)
                    | Applied::Callable(_)
            ) {
                mark(
                    Type::Applied(id),
                    &self.applied,
                    &self.declarations,
                    &mut sealed,
                );
            }
        }
        for c in &self.constants {
            if c.public {
                mark(c.ty, &self.applied, &self.declarations, &mut sealed);
            }
        }
        for r in &self.remotes {
            mark(r.request, &self.applied, &self.declarations, &mut sealed);
        }
        let generic_fns: HashSet<&str> = self
            .functions
            .iter()
            .filter(|f| f.type_params > 0)
            .map(|f| f.name.text.as_str())
            .collect();
        for f in &self.functions {
            if f.public || f.guard_arguments {
                for (_, ty) in &f.params {
                    mark(*ty, &self.applied, &self.declarations, &mut sealed);
                }
                mark(f.result, &self.applied, &self.declarations, &mut sealed);
            }
        }
        fn collect_field_mut_roots(b: &Block, roots: &mut HashSet<String>) {
            b.walk(|node| match node {
                AstNode::Expr(Expr {
                    kind: ExprKind::Inout(p),
                    ..
                })
                | AstNode::Stmt(
                    Statement::Assign(p, _)
                    | Statement::ArraySet(p, _, _)
                    | Statement::IndexSet(p, _, _)
                    | Statement::MapSet(p, _, _, _)
                    | Statement::MapRemove(p, _, _),
                ) if !p.fields.is_empty() => {
                    roots.insert(p.root.text.clone());
                }
                _ => {}
            });
        }
        fn mark_sealed_node(
            node: AstNode<'_>,
            applied: &[Applied],
            declarations: &[Declaration],
            generic_fns: &HashSet<&str>,
            field_muts: &HashSet<String>,
            out: &mut (HashSet<usize>, HashSet<usize>),
        ) {
            match node {
                AstNode::Stmt(Statement::Var(n, _, e)) => {
                    if field_muts.contains(&n.text) {
                        if let Some(ty) = e.ty {
                            mark(ty, applied, declarations, out);
                        }
                    }
                }
                AstNode::Expr(e) => match &e.kind {
                    ExprKind::Bin(Op::Eq | Op::Ne, a, b) => {
                        if let Some(ty) = a.ty {
                            mark(ty, applied, declarations, out);
                        }
                        if let Some(ty) = b.ty {
                            mark(ty, applied, declarations, out);
                        }
                    }
                    ExprKind::JsonEncode(x) => {
                        if let Some(ty) = x.ty {
                            mark(ty, applied, declarations, out);
                        }
                    }
                    ExprKind::JsonDecode(t, _, _, _) => mark(*t, applied, declarations, out),
                    ExprKind::Parallel(_, args) => {
                        if let Some(ty) = e.ty {
                            mark(ty, applied, declarations, out);
                        }
                        for a in args {
                            if let Some(ty) = a.ty {
                                mark(ty, applied, declarations, out);
                            }
                        }
                    }
                    ExprKind::Call(n, args) | ExprKind::Bracket(n, args)
                        if generic_fns.contains(n.text.as_str()) =>
                    {
                        if let Some(ty) = e.ty {
                            mark(ty, applied, declarations, out);
                        }
                        for a in args {
                            if let Some(ty) = a.ty {
                                mark(ty, applied, declarations, out);
                            }
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        for f in &self.functions {
            let mut field_muts = HashSet::new();
            collect_field_mut_roots(&f.body, &mut field_muts);
            for ((p, ty), io) in f.params.iter().zip(&f.inout) {
                if *io || field_muts.contains(&p.text) {
                    mark(*ty, &self.applied, &self.declarations, &mut sealed);
                }
            }
            f.body.walk(|n| {
                mark_sealed_node(
                    n,
                    &self.applied,
                    &self.declarations,
                    &generic_fns,
                    &field_muts,
                    &mut sealed,
                );
            });
            for clause in f.requires.iter().chain(&f.ensures) {
                clause.walk(|n| {
                    mark_sealed_node(
                        n,
                        &self.applied,
                        &self.declarations,
                        &generic_fns,
                        &field_muts,
                        &mut sealed,
                    );
                });
            }
        }
        for t in &self.tests {
            let mut field_muts = HashSet::new();
            collect_field_mut_roots(&t.body, &mut field_muts);
            t.body.walk(|n| {
                mark_sealed_node(
                    n,
                    &self.applied,
                    &self.declarations,
                    &generic_fns,
                    &field_muts,
                    &mut sealed,
                );
            });
        }
        (sealed.0, sealed.1, false)
    }

    fn compute_receives_pub_inout(&self) -> HashSet<String> {
        let mut receives_pub_inout: HashSet<String> = HashSet::new();
        for f in &self.functions {
            if f.public && f.inout.contains(&true) {
                receives_pub_inout.insert(f.name.text.clone());
            }
        }
        loop {
            let mut changed = false;
            for f in &self.functions {
                if !receives_pub_inout.contains(&f.name.text) {
                    continue;
                }
                let io_names: HashSet<&str> = f
                    .params
                    .iter()
                    .zip(&f.inout)
                    .filter(|(_, io)| **io)
                    .map(|((n, _), _)| n.text.as_str())
                    .collect();
                if io_names.is_empty() {
                    continue;
                }
                let mut forwarded = HashSet::new();
                collect_forwarded_inout_callees(&f.body, &io_names, &mut forwarded);
                for callee in forwarded {
                    if receives_pub_inout.insert(callee) {
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        receives_pub_inout
    }
}

fn collect_forwarded_inout_callees(b: &Block, io_names: &HashSet<&str>, out: &mut HashSet<String>) {
    b.walk(|node| {
        if let AstNode::Expr(Expr {
            kind:
                ExprKind::Call(n, args)
                | ExprKind::Bracket(n, args)
                | ExprKind::Instantiate(n, _, _, args),
            ..
        }) = node
        {
            if args.iter().any(|a| {
                matches!(&a.kind, ExprKind::Inout(p) if io_names.contains(p.root.text.as_str()))
            }) {
                out.insert(n.text.clone());
            }
        }
    });
}

fn is_trivial_inline_expr(e: &Expr, count: &mut usize) -> bool {
    use ExprKind::*;
    *count += 1;
    if *count > 24 {
        return false;
    }
    match &e.kind {
        Int(_) | Number(_) | Bool(_) | String(_) | Unit | Name(_) => true,
        Not(x) | Neg(x) | BitNot(x) | Field(x, _) | NumericUnary(_, x) => {
            is_trivial_inline_expr(x, count)
        }
        Bin(_, a, b) => is_trivial_inline_expr(a, count) && is_trivial_inline_expr(b, count),
        MathOp(_, xs) | Tuple(xs) => xs.iter().all(|x| is_trivial_inline_expr(x, count)),
        Engine(engine::Operation::Spatial(sp), xs) if sp.binding().is_none() => {
            xs.iter().all(|x| is_trivial_inline_expr(x, count))
        }
        Construct(Type::Nominal(_), _, fields, None) => {
            fields.iter().all(|(_, v)| is_trivial_inline_expr(v, count))
        }
        If(c, yes, no) => {
            yes.statements.is_empty()
                && no.statements.is_empty()
                && is_trivial_inline_expr(c, count)
                && yes
                    .value
                    .as_deref()
                    .is_some_and(|v| is_trivial_inline_expr(v, count))
                && no
                    .value
                    .as_deref()
                    .is_some_and(|v| is_trivial_inline_expr(v, count))
        }
        _ => false,
    }
}

#[derive(Clone, Copy)]
pub(super) enum SpatialWrap {
    Direct,
    Deep,
    Completion,
}

pub(super) fn spatial_wrap_kind(
    ty: Type,
    applied: &[Applied],
    declarations: &[Declaration],
) -> Option<SpatialWrap> {
    if matches!(
        ty,
        Type::Spatial(spatial::Kind::Vector | spatial::Kind::Pose)
    ) {
        return Some(SpatialWrap::Direct);
    }
    if let Type::Applied(id) = ty {
        match &applied[id] {
            Applied::Completion(t) => {
                return spatial_freeze_kind(*t, applied, declarations)
                    .map(|_| SpatialWrap::Completion);
            }
            // Both named and inline callables freeze returns at construction,
            // including when nested in a collection. Rewrapping an exported
            // callable would lose its private typed implementation.
            Applied::Callable(_) => return None,
            _ => {}
        }
    }
    spatial_freeze_kind(ty, applied, declarations).map(|direct| {
        if direct {
            SpatialWrap::Direct
        } else {
            SpatialWrap::Deep
        }
    })
}

pub(super) fn wrap_spatial_value(expr: &str, kind: SpatialWrap) -> String {
    match kind {
        SpatialWrap::Direct => format!("engine.spatial.freeze({expr})"),
        SpatialWrap::Deep => format!("engine.spatial.freezeDeep({expr})"),
        SpatialWrap::Completion => format!(
            "(function(_c: any): any if type(_c) ~= 'table' or type(_c.await) ~= 'function' then return _c end; local _aw = _c.await; local _w = table.freeze({{await = function(): any return engine.spatial.freezeDeep(_aw()) end}}); nominal_types[_w] = nominal_types[_c]; return _w end)({expr})"
        ),
    }
}

/// Returns `Some(true)` if `ty` is directly `Vector3` or `CFrame`, `Some(false)` if `ty`
/// transitively contains `Vector3`/`CFrame` (or an open type parameter), or `None` otherwise.
fn spatial_freeze_kind(
    ty: Type,
    applied: &[Applied],
    declarations: &[Declaration],
) -> Option<bool> {
    fn contains(
        ty: Type,
        applied: &[Applied],
        declarations: &[Declaration],
        seen: &mut Vec<Type>,
    ) -> bool {
        if seen.contains(&ty) {
            return false;
        }
        seen.push(ty);
        match ty {
            Type::Spatial(spatial::Kind::Vector | spatial::Kind::Pose) | Type::Param(_) => true,
            Type::Applied(id) => match &applied[id] {
                Applied::Array(t)
                | Applied::Option(t)
                | Applied::Set(t)
                | Applied::Outcome(t)
                | Applied::Completion(t) => contains(*t, applied, declarations, seen),
                Applied::Result(a, b) | Applied::Map(a, b) => {
                    contains(*a, applied, declarations, seen)
                        || contains(*b, applied, declarations, seen)
                }
                Applied::Tuple(items) => items
                    .iter()
                    .any(|t| contains(*t, applied, declarations, seen)),
                _ => false,
            },
            Type::Nominal(id) => declarations
                .iter()
                .find(|d| d.id == Type::Nominal(id))
                .is_some_and(|decl| match &decl.shape {
                    Shape::Record(fields) => fields
                        .iter()
                        .any(|(_, ft)| contains(*ft, applied, declarations, seen)),
                    Shape::Enum(variants) => variants.iter().any(|(_, fields)| {
                        fields
                            .iter()
                            .any(|(_, ft)| contains(*ft, applied, declarations, seen))
                    }),
                }),
            _ => false,
        }
    }
    match ty {
        Type::Spatial(spatial::Kind::Vector | spatial::Kind::Pose) => Some(true),
        _ if contains(ty, applied, declarations, &mut Vec::new()) => Some(false),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpHelperKind {
    VecRaw,
    VecChecked,
    ScalarChecked,
}

fn emit_spatial_helpers(used: &HashSet<&'static str>, release: bool) -> String {
    use SpHelperKind::*;
    const HELPERS: &[(&str, SpHelperKind, &str, &str)] = &[
        ("sp_vec_raw", VecRaw, "x: number, y: number, z: number", "x, y, z"),
        ("sp_vec", VecChecked, "x: number, y: number, z: number", ""),
        ("sp_add", VecChecked, "a: {number}, b: {number}", "    local x, y, z = a[1] + b[1], a[2] + b[2], a[3] + b[3]\n"),
        ("sp_delta", VecChecked, "a: {number}, b: {number}", "    local x, y, z = a[1] - b[1], a[2] - b[2], a[3] - b[3]\n"),
        ("sp_scale", VecChecked, "v: {number}, s: number", "    local x, y, z = v[1] * s, v[2] * s, v[3] * s\n"),
        ("sp_cross", VecChecked, "a: {number}, b: {number}", "    local x, y, z = a[2] * b[3] - a[3] * b[2], a[3] * b[1] - a[1] * b[3], a[1] * b[2] - a[2] * b[1]\n"),
        ("sp_dot", ScalarChecked, "a: {number}, b: {number}", "    local r = a[1] * b[1] + a[2] * b[2] + a[3] * b[3]\n"),
        ("sp_dot3", ScalarChecked, "ax: number, ay: number, az: number, bx: number, by: number, bz: number", "    local r = ax * bx + ay * by + az * bz\n"),
        ("sp_mag", ScalarChecked, "v: {number}", "    local r = math.sqrt(v[1] * v[1] + v[2] * v[2] + v[3] * v[3])\n"),
        ("sp_mag3", ScalarChecked, "x: number, y: number, z: number", "    local r = math.sqrt(x * x + y * y + z * z)\n"),
        ("sp_dist", ScalarChecked, "a: {number}, b: {number}", "    local dx, dy, dz = a[1] - b[1], a[2] - b[2], a[3] - b[3]\n    local r = math.sqrt(dx * dx + dy * dy + dz * dz)\n"),
        ("sp_dist3", ScalarChecked, "ax: number, ay: number, az: number, bx: number, by: number, bz: number", "    local dx, dy, dz = ax - bx, ay - by, az - bz\n    local r = math.sqrt(dx * dx + dy * dy + dz * dz)\n"),
        ("sp_right", VecRaw, "p: {number}", "p[4], p[7], p[10]"),
        ("sp_up", VecRaw, "p: {number}", "p[5], p[8], p[11]"),
        ("sp_look", VecRaw, "p: {number}", "-p[6], -p[9], -p[12]"),
        ("sp_pos", VecRaw, "p: {number}", "p[1], p[2], p[3]"),
        ("sp_lerp_vec", VecChecked, "a: {number}, b: {number}, t: number", "    local x, y, z = a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, a[3] + (b[3] - a[3]) * t\n"),
        ("sp_dir_local", VecChecked, "p: {number}, v: {number}", "    local vx, vy, vz = v[1], v[2], v[3]\n    local x, y, z = p[4] * vx + p[7] * vy + p[10] * vz, p[5] * vx + p[8] * vy + p[11] * vz, p[6] * vx + p[9] * vy + p[12] * vz\n"),
        ("sp_dir_world", VecChecked, "p: {number}, v: {number}", "    local vx, vy, vz = v[1], v[2], v[3]\n    local x, y, z = p[4] * vx + p[5] * vy + p[6] * vz, p[7] * vx + p[8] * vy + p[9] * vz, p[10] * vx + p[11] * vy + p[12] * vz\n"),
        ("sp_pt_local", VecChecked, "p: {number}, v: {number}", "    local vx, vy, vz = v[1] - p[1], v[2] - p[2], v[3] - p[3]\n    local x, y, z = p[4] * vx + p[7] * vy + p[10] * vz, p[5] * vx + p[8] * vy + p[11] * vz, p[6] * vx + p[9] * vy + p[12] * vz\n"),
        ("sp_pt_world", VecChecked, "p: {number}, v: {number}", "    local vx, vy, vz = v[1], v[2], v[3]\n    local x, y, z = p[4] * vx + p[5] * vy + p[6] * vz + p[1], p[7] * vx + p[8] * vy + p[9] * vz + p[2], p[10] * vx + p[11] * vy + p[12] * vz + p[3]\n"),
    ];
    let mut out = String::new();
    let err = err_msg(release, "R0001", "nonfinite spatial component");
    if HELPERS
        .iter()
        .any(|&(name, kind, _, _)| kind != ScalarChecked && used.contains(name))
    {
        out.push_str("local sp_mt_v3: any = engine.spatial.mtVec3\n");
    }
    for &(name, kind, params, body) in HELPERS {
        if !used.contains(name) {
            continue;
        }
        match kind {
            VecRaw => emitln!(
                out,
                "local function {name}({params}): {{number}}\n    return setmetatable({{{body}}}, sp_mt_v3) :: any\nend"
            ),
            VecChecked => emitln!(
                out,
                "local function {name}({params}): {{number}}\n{body}    if x - x ~= 0 or y - y ~= 0 or z - z ~= 0 then error(\"{err}\", 0) end\n    return setmetatable({{x, y, z}}, sp_mt_v3) :: any\nend"
            ),
            ScalarChecked => emitln!(
                out,
                "local function {name}({params}): number\n{body}    if r - r ~= 0 then error(\"{err}\", 0) end\n    return r\nend"
            ),
        }
    }
    out
}
