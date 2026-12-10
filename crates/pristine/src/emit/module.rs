use super::*;

impl Module {

    /// Display needs static field types since an unboxed option loses its tag at runtime.
    fn display_result(&self, result: Type) -> String {
        fn display(ty: Type, value: &str) -> String {
            match ty {
                Type::Nominal(_) | Type::Applied(_) => format!("show.{}({value})", ty.luau()),
                Type::Number | Type::Refined(_) => format!("string.format('%.17g', {value})"),
                Type::Int | Type::I32 | Type::U32 => {
                    format!("(if {value} == 0 then '0' else string.format('%.0f', {value}))")
                }
                Type::Bytes => strings::luau_hex_display(value),
                Type::String | Type::Asset(_) => value.to_owned(),
                Type::Ui(_) | Type::Realm(_) => "'<realm value>'".into(),
                Type::Spatial(_) => "'<SpatialValue>'".into(),
                Type::Owner(_) | Type::Engine(_) => "'<Instance>'".into(),
                Type::Unit => "'()'".into(),
                Type::Bool | Type::Param(_) => format!("tostring({value})"),
            }
        }
        let mut out = String::from("local show: {[string]: (any) -> string} = {}\n");
        for (i, shape) in self.applied.iter().enumerate() {
            let body = match *shape {
                Applied::Completion(_) | Applied::Admission(_) | Applied::Outcome(_) | Applied::Endpoint(..) => "return '<endpoint>'".into(),
                Applied::Callable(_) => "return '<function>'".into(),
                Applied::Array(t) => {
                    if super::array_uses_sentinel(t, &self.applied) {
                        format!(
                            "local parts = {{}}; for _, raw_item in v do local item = if raw_item == present_none then nil else raw_item; table.insert(parts, {}) end; return '[' .. table.concat(parts, ', ') .. ']'",
                            display(t, "item")
                        )
                    } else {
                        format!(
                            "local parts = {{}}; for _, item in v do table.insert(parts, {}) end; return '[' .. table.concat(parts, ', ') .. ']'",
                            display(t, "item")
                        )
                    }
                }
                Applied::Set(_) if composite_set(shape).is_some() => "return 'Set(len = ' .. tostring(map_sizes[v]) .. ')'".into(),
                Applied::Set(_) => "local n = 0; for _ in v do n += 1 end; return 'Set(len = ' .. tostring(n) .. ')'".into(),
                Applied::Atom(_) => "return '<atom>'".into(),
                Applied::Map(..) => "return 'Map(len = ' .. tostring(map_sizes[v]) .. ')'".into(),
                Applied::Tuple(ref ts) => format!("return '(' .. {} .. ')'",ts.iter().enumerate().map(|(i,t)| display(*t,&format!("v.f_{i}"))).collect::<Vec<_>>().join(" .. ', ' .. ")),
                Applied::Option(t) => {
                    let inner = display(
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
                    display(ok, "v.p_0"),
                    display(err, "v.p_0")
                ),
            };
            writeln!(out, "show.G_{i} = function(v: any) {body} end").unwrap();
        }
        for d in &self.declarations {
            let name = &d.name.text;
            writeln!(out, "show.{} = function(v: any)", d.id.luau()).unwrap();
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
                                display(*t, &format!("v.f_{}", n.text))
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    writeln!(
                        out,
                        "return '{name} {{ ' .. table.concat({{{parts}}}, ', ') .. ' }}'"
                    )
                    .unwrap();
                }
                Shape::Enum(variants) => {
                    for (n, fields) in variants {
                        let payload = if fields.is_empty() {
                            String::new()
                        } else {
                            let parts = fields
                                .iter()
                                .enumerate()
                                .map(|(i, (_, t))| display(*t, &format!("v.p_{i}")))
                                .collect::<Vec<_>>()
                                .join(", ");
                            format!(" .. '(' .. table.concat({{{parts}}}, ', ') .. ')'")
                        };
                        writeln!(
                            out,
                            "if v.tag == '{}' then return '{name}.{}'{payload} end",
                            n.text, n.text
                        )
                        .unwrap();
                    }
                    out.push_str("error('invalid variant')\n");
                }
            }
            out.push_str("end\n");
        }
        writeln!(out, "print({})", display(result, "result")).unwrap();
        out
    }

    pub fn emit(&self, target: Target<'_>, optimize: Option<u8>) -> Result<String> {
        self.emit_with_options(target, EmitOptions::dev(optimize))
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
        self.emit_with_copy_report_options(target, EmitOptions::dev(optimize))
    }

    pub fn emit_with_copy_report_options(
        &self,
        target: Target<'_>,
        options: EmitOptions,
    ) -> Result<(String, Vec<String>)> {
        self.emit_linked_options(target, options, None)
    }

    /// Emit Luau along with a Luau-line -> Pristine file:line:col source map.
    pub fn emit_with_sourcemap(
        &self,
        target: Target<'_>,
        optimize: Option<u8>,
    ) -> Result<(String, sourcemap::SourceMap)> {
        self.emit_with_sourcemap_options(target, EmitOptions::dev(optimize))
    }

    pub fn emit_with_sourcemap_options(
        &self,
        target: Target<'_>,
        options: EmitOptions,
    ) -> Result<(String, sourcemap::SourceMap)> {
        self.emit_reported(target, options, None, false, true)
            .map(|(code, _, _, map)| (code, map))
    }

    pub(crate) fn emit_linked_options(
        &self,
        target: Target<'_>,
        options: EmitOptions,
        part: Option<&placement::Part<'_>>,
    ) -> Result<(String, Vec<String>)> {
        self.emit_reported(target, options, part, false, false)
            .map(|(code, copies, _, _)| (code, copies))
    }

    /// Arithmetic check decisions from the same pass that emits each operation.
    pub fn emit_with_check_report(&self, target: Target<'_>, optimize: Option<u8>)
        -> Result<(String, Vec<release_checks::CheckSite>)> {
        self.emit_reported(target, EmitOptions::dev(optimize), None, true, false)
            .map(|(code, _, checks, _)| (code, checks))
    }

    pub(crate) fn emit_reported(&self, target: Target<'_>, options: EmitOptions,
        part: Option<&placement::Part<'_>>, report: bool, collect_map: bool)
        -> Result<(String, Vec<String>, Vec<release_checks::CheckSite>, sourcemap::SourceMap)> {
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
            writeln!(out, "--!optimize {level}").unwrap();
        }
        out.push_str("--!strict\n");
        if let Some(part) = part {
            part.write_prelude(&mut out, self.has_analytics);
            if self.has_ui && part.root {
                out.push_str(include_str!("../ui_roblox.luau"));
                out.push_str(include_str!("../ui.luau"));
                out.push_str("state.ui = ui_runtime\n");
            }
            if self.remotes.is_empty() || !part.root { part.write_requires(&mut out); }
        }
        if self.has_ui {
            match part {
                None => {
                    out.push_str(include_str!("../atom_state.luau"));
                    out.push_str("local atom_watchers = setmetatable({} :: {[any]: {[any]: () -> ()}}, {__mode = \"k\"})\n");
                    out.push_str(include_str!("../ui_fake.luau"));
                    out.push_str(include_str!("../ui.luau"));
                }
                Some(p) if !p.root => out.push_str("local ui_runtime = state.ui\n"),
                _ => (),
            }
        }
        if self.has_scopes || self.has_engine {
            if part.is_some() {
                out.push_str("local task_state = state.task_state\n");
            } else if self.has_client_engine && matches!(target, Target::Module) {
                if self.has_scheduler || self.has_ui {
                    out.push_str(&tasks::embedded_host(tasks::Platform::Roblox));
                } else {
                    out.push_str(include_str!("../connection_host.luau"));
                }
            } else if matches!(target, Target::Module) || !self.has_scopes {
                // A standalone native module can receive the scheduler host after loading.
                out.push_str("local task_state: any = {engine = function(call: () -> any) return call() end}\n");
            } else {
                out.push_str(&tasks::embedded_host(tasks::Platform::Lune));
            }
        }
        if self.has_engine {
            engine::emit_runtime(
                &mut out,
                part.is_some(),
                self.has_analytics,
                self.has_spatial,
                self.has_client_engine,
                &target,
            );
        }
        if self.functions.iter().any(|f| f.scene().is_some()) {
            out.push_str(if part.is_some() { "local sceneRoot: any = game\n" } else { "local sceneRoot: any = nil\n" });
            out.push_str(include_str!("../scene.luau"));
        }
        if options.release {
            strip_tail_comments(&mut out, 0);
        }
        let header_len = out.len();
        let has_seal = self.has_spatial
            || !self.declarations.is_empty()
            || !self.applied.is_empty()
            || self.functions.iter().any(|f| f.type_params > 0);
        if has_seal {
            out.push_str(if part.is_some() {
                "local nominal_types = state.nominal_types\n"
            } else {
                include_str!("../nominal_state.luau")
            });
            let (seal_luau, _) = include_str!("../nominal.luau").split_once("\nlocal function same_value").unwrap();
            out.push_str(seal_luau);
            out.push('\n');
            if self
                .applied
                .iter()
                .any(|a| matches!(a, Applied::Callable(_)))
            {
                out.push_str("local callable_bounds: {[number]: {[number]: boolean}} = {}\n");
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
                    writeln!(out, "callable_bounds[-{}] = {{{allowed}}}", id + 1).unwrap();
                }
            }
            for (id, shape) in self.applied.iter().enumerate() {
                if generic::open(Type::Applied(id), &self.applied) {
                    continue;
                }
                let body = match shape {
                    Applied::Outcome(t) => format!("{{tag: 'Done', value: {}}} | {{tag: 'Cancelled'}} | {{tag: 'Panicked', panic: any}}", t.luau()),
                    Applied::Completion(t) => format!("{{await: () -> ({{tag: 'Done', value: {}}} | {{tag: 'Cancelled'}} | {{tag: 'Panicked', panic: any}})}}", t.luau()),
                    Applied::Admission(c) => format!("{{tag: 'Ok', completion: {}}} | {{tag: 'Err', work: {{drop: () -> ()}}}}", c.luau()),
                    Applied::Endpoint(..) => "any".into(),
                    Applied::Callable(c) => format!(
                        "{{invoke: ({}) -> {}}}",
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
                writeln!(out, "type G_{id} = {body}").unwrap();
            }
            for d in &self.declarations {
                if part.is_some_and(|part| !part.has_declaration(d.id)) {
                    writeln!(out, "type {} = any", d.id.luau()).unwrap();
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
                if options.release {
                    writeln!(
                        out,
                        "type {} = {}",
                        d.id.luau(),
                        if body.is_empty() { "never" } else { &body }
                    )
                    .unwrap();
                } else {
                    writeln!(
                        out,
                        "-- {}\ntype {} = {}",
                        d.name.text,
                        d.id.luau(),
                        if body.is_empty() { "never" } else { &body }
                    )
                    .unwrap();
                }
            }
        }
        let composite_sets = self.applied.iter().enumerate()
            .filter_map(|(id, shape)| composite_set(shape).map(|key| (id, key)))
            .collect::<Vec<_>>();
        let has_maps = !composite_sets.is_empty() || self.applied.iter().any(|t| matches!(t, Applied::Map(..)));
        let has_opt_array = self.applied.iter().any(|t| {
            matches!(t, Applied::Array(item) if super::array_uses_sentinel(*item, &self.applied))
        });
        let has_present_none = has_maps || has_opt_array;
        let mut maps_offset = None;
        if has_maps {
            out.push_str(if part.is_some() {
                "local present_none = state.present_none\nlocal map_sizes = state.map_sizes\n"
            } else {
                include_str!("../maps_state.luau")
            });
            if options.release {
                strip_tail_comments(&mut out, header_len);
            }
            maps_offset = Some(out.len());
        } else if has_present_none {
            out.push_str(if part.is_some() {
                "local present_none = state.present_none\n"
            } else {
                "local function present_none() end\n"
            });
            maps_offset = Some(out.len());
        }
        let emit_remotes = !self.remotes.is_empty() && part.is_none_or(|p| p.root);
        if emit_remotes {
            remote::emit(self, &mut out, part.is_some(), !matches!(target, Target::Module));
            // Dependency initializers may call a client sender.
            if let Some(part) = part { part.write_requires(&mut out); }
        } else if !self.remotes.is_empty() {
            out.push_str("local wire_senders: {[string]: (any) -> true} = state.wireSenders\nlocal wire_transport: {[string]: any} = state.wireTransport\n");
        }
        if self.applied.iter().any(|t| matches!(t, Applied::Atom(_) | Applied::Set(_))) {
            if part.is_some() {
                out.push_str("local atom_values = state.atom_values\nlocal atom_watchers = state.atom_watchers\n");
            } else if !self.has_ui {
                out.push_str(include_str!("../atom_state.luau"));
                out.push_str("local atom_watchers = setmetatable({} :: {[any]: {[any]: () -> ()}}, {__mode = \"k\"})\n");
            }
            out.push_str("local immutable_handles: {[number]: boolean} = {");
            for (id, ty) in self.applied.iter().enumerate() {
                if matches!(ty, Applied::Set(_) | Applied::Atom(_)) {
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
        if !composite_sets.is_empty() {
            out.push_str(include_str!("../value_set.luau"));
            let declarations = self.declarations.iter().map(|d| {
                let Type::Nominal(id) = d.id else { unreachable!() };
                (id, d.clone())
            }).collect();
            for (id, key) in composite_sets {
                let paths = maps::KeyPaths::build(key, &self.applied, &declarations, Span { start: 0, end: 0 })?;
                writeln!(out, "value_set.paths[-{}] = {}", id + 1, paths.luau_function(key)).unwrap();
            }
        }
        if options.release {
            strip_tail_comments(&mut out, maps_offset.unwrap_or(header_len));
        }
        let mutation_offset = out.len();
        out.push_str(if part.is_some() {
            "local functions = state.functions\n"
        } else {
            "local functions = {}\n"
        });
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
            for pre in &f.requires {
                collect_expr_info(pre, &mut body_callees, &mut table_only);
            }
            for post in &f.ensures {
                collect_expr_info(post, &mut body_callees, &mut table_only);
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
                || f.requires.iter().chain(&f.ensures).any(|e| {
                    expr_has_extern(e, &empty_extern, &self.applied, &self.declarations)
                });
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
        if matches!(target, Target::Tests | Target::SeededTests(_) | Target::FilteredTests(_, _)) {
            for t in &self.tests {
                collect_block_info(&t.body, &mut called_internally, &mut table_only);
            }
        }
        for init in self.initializers.values() {
            table_only.insert(init.clone());
        }
        let (sealed_nominals, sealed_applied, seal_all) = self.compute_sealed_types(part.is_some());
        let external_entry = match target {
            Target::Call(name, _) => Some(name),
            _ => None,
        };
        let include_tests = matches!(
            target,
            Target::Tests | Target::SeededTests(_) | Target::FilteredTests(_, _)
        );
        let mut int_proofs =
            release_checks::Proofs::for_module(self, external_entry, include_tests);
        let parallel_worker_prefix = part
            .map(|p| {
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
            float_proofs: release_checks::FloatProofs::for_module(
                self,
                external_entry,
                include_tests,
            ),
            need_failure_token: has_maps,
            parallel_worker_prefix,
            inline_fns,
            extern_fns,
            release: options.release,
            check_sites: report.then(Vec::new),
            sealed_nominals,
            sealed_applied,
            seal_all,
            has_spatial: self.has_spatial,
            sroa_enabled: self.has_spatial && options.release && part.is_none() && !report,
            ..Default::default()
        });
        let do_mangle = options.mangle
            && !matches!(
                target,
                Target::Tests | Target::SeededTests(_) | Target::FilteredTests(_, _)
            );
        let mut local_fn_map: HashMap<String, String> = HashMap::new();
        let mut next_fn_id = 0usize;
        let mut raw_map: Vec<sourcemap::RawEntry> = Vec::new();
        let mut inlinable_local_ranges: Vec<(String, usize, usize)> = Vec::new();
        emitter.checked_returns = self.functions.iter().filter(|f| f.checked_return).map(|f| f.name.text.clone()).collect();
        for &idx in &self.order {
            let f = &self.functions[idx];
            if part.is_some_and(|p| f.source.as_ref().is_none_or(|s| s.path != p.source)) {
                continue;
            }
            let emit_local = part.is_none()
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
            emitter.source = f.source.as_ref().and_then(|s| self.generated_sources.get(&s.path));
            emitter.checked_caller = f.checked_entry;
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
            let direct_return = f.early_returns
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
                emitter
                    .direct_inout_fns
                    .insert(f.name.text.clone(), (f.result == Type::Unit, f.inout.clone()));
            }
            if dual_inout {
                emitter.dual_inout_fns.insert(f.name.text.clone());
            }
            let scalar_sig = if emitter.sroa_enabled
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
                if (v3_count > 0 || return_vec3) && f.params.len() + 2 * v3_count <= 100 {
                    let sig = ScalarVec3Sig {
                        param_vec3,
                        return_vec3,
                    };
                    emitter.scalar_vec3_fns.insert(f.name.text.clone(), sig.clone());
                    Some(sig)
                } else {
                    None
                }
            } else {
                None
            };
            emitter.inout.clone_from(&inout_set);
            emitter.mutable.clone_from(&inout_set);
            emitter.unfrozen_locals.clear();
            emitter.frozen_locals.clear();
            emitter.mutable_arrays.clear();
            emitter.vec3_locals.clear();
            emitter.non_sroa_vec3.clear();
            emitter.vec3_pre = None;
            emitter.return_vec3 = scalar_sig.as_ref().is_some_and(|s| s.return_vec3);
            let params = f
                .params
                .iter()
                .map(|(n, t)| {
                    let t = t.annotation(&self.applied);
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
                    } else if direct_inout {
                        parts.push(format!("v_{}: {}", n.text, t.annotation(&self.applied)));
                    } else if inout_set.contains(&n.text) {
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
                    .map(|(n, t)| format!("v_{}: {}", n.text, t.annotation(&self.applied)))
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
                emitter.entry_guards(f)
            } else {
                String::new()
            };
            if f.effects.invocation.contains(&Effect::Awaits) && part.is_some() {
                if options.release {
                    guards.push_str("    assert(state.realm.inShutdownHandler(), 'E0222')\n");
                } else {
                    guards.push_str("    assert(state.realm.inShutdownHandler(), 'E0222: awaits requires a BindToClose handler')\n");
                }
            }
            if f.checked_entry {
                for pre in &f.requires {
                    let cond = emitter.expr(pre);
                    if options.release {
                        writeln!(guards, "    assert({cond}, \"R0003\")").unwrap();
                    } else {
                        writeln!(
                            guards,
                            "    assert({cond}, \"R0003: precondition false at {}\")",
                            emitter.location(pre.span.start)
                        )
                        .unwrap();
                    }
                }
            }
            emitter.proofs = int_proofs.remove(&f.name.text).unwrap_or_default();
            emitter.stmt_marks = collect_map.then(Vec::new);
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
            let mut body_prefix_len = 0usize;
            let mut body = if direct_inout {
                emitter.inout.clear();
                let mut prolog = String::new();
                for ((n, ty), io) in f.params.iter().zip(&f.inout) {
                    if *io && matches!(Applied::of(*ty, &self.applied), Some(Applied::Array(_))) {
                        writeln!(
                            prolog,
                            "  if table.isfrozen(v_{0}) then v_{0} = table.clone(v_{0}) end",
                            n.text
                        )
                        .unwrap();
                        emitter.unfrozen_locals.insert(n.text.clone());
                        emitter.mutable_arrays.insert(n.text.clone());
                    }
                }
                body_prefix_len += prolog.len();
                let tail_is_return = matches!(
                    f.body.value.as_deref().map(|e| &e.kind),
                    Some(ExprKind::Return(_))
                );
                let capture_val = f.body.value.is_some() && f.result != Type::Unit && !tail_is_return;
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
                    writeln!(inner, "  return {}", ret_vals.join(", ")).unwrap();
                }
                format!("{prolog}{inner}")
            } else {
                let mut b = emitter.block(&f.body, "  ");
                if f.result == Type::Unit && f.body.value.is_none() && !crate::check::block_always_returns(&f.body) {
                    b.push_str("  return true\n");
                }
                b
            };
            emitter.direct_return = false;
            emitter.direct_inout_ret = None;
            emitter.return_vec3 = false;
            emitter.vec3_locals.clear();
            emitter.non_sroa_vec3.clear();
            emitter.vec3_pre = None;
            let fn_marks = emitter.stmt_marks.take().unwrap_or_default();
            for (name, ty) in f.params.iter().rev() {
                if matches!(ty,Type::Nominal(_)) && self.is_owned_record(*ty) {
                    let pre = format!("    return task_state.withPayload((v_{0} :: any).move(), function(v_{0}: any)\n", name.text);
                    body_prefix_len += pre.len();
                    body = format!("{pre}{body}    end)\n");
                }
                if matches!(Applied::of(*ty,&self.applied), Some(Applied::Endpoint(kind,_,one)) if kind!=channels::Kind::Sender || one)
                {
                    let pre = format!("    return task_state.withEndpoint(v_{0}, function(v_{0}: any)\n", name.text);
                    body_prefix_len += pre.len();
                    body = format!("{pre}{body}    end)\n");
                }
            }
            if let Some((n, Type::Owner(_))) = f.params.first() {
                let pre = format!("    return v_{}.withOwner(function()\n", n.text);
                body_prefix_len += pre.len();
                body = format!("{pre}{body}    end)\n");
            }
            if f.early_returns && !direct_return {
                emitter.need_early_return = true;
                let pre = "    return catch_return(function()\n";
                body_prefix_len += pre.len();
                body = format!("{pre}{body}    end)\n");
            }
            if f.propagates {
                emitter.need_try_result = true;
                let Type::Applied(id) = f.result else {
                    unreachable!()
                };
                let pre = format!("    return catch_result(-{}, function()\n", id + 1);
                body_prefix_len += pre.len();
                body = format!("{pre}{body}    end)\n");
            }
            let mut result = f.result.annotation(&self.applied);
            if f.effects.invocation.contains(&Effect::Fails) {
                emitter.need_attempt = true;
                let pre = "    return attempt(function()\n";
                body_prefix_len += pre.len();
                body = format!("{pre}{body}    end)\n");
                result = format!("(boolean, {result}?)");
            }
            let fn_start = out.len();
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
            let (raw_fn, body_offset_in_fn, public_wrapper) = if emit_local {
                let fn_header = format!(
                    "local function f_{}{}({local_params}): {}\n",
                    f.name.text,
                    type_params,
                    local_result
                );
                let body_offset = fn_header.len() + body_prefix_len;
                let chunk = format!("{fn_header}{body}end\n");
                let sp_wrap = if self.has_spatial && f.public {
                    spatial_wrap_kind(f.result, &self.applied, &self.declarations)
                } else {
                    None
                };
                let wrapper = if dual_inout {
                    // Emit standalone `{get, set}` body for external / forwarded inout callers
                    // to preserve eager write-back on panic and zero spurious `.set()` calls.
                    emitter.inout.clone_from(&inout_set);
                    emitter.mutable.clone_from(&inout_set);
                    emitter.unfrozen_locals.clear();
                    emitter.frozen_locals.clear();
                    emitter.mutable_arrays.clear();
                    emitter.vec3_locals.clear();
                    emitter.non_sroa_vec3.clear();
                    emitter.vec3_pre = None;
                    emitter.return_vec3 = false;
                    emitter.direct_return = direct_return;
                    emitter.direct_inout_ret = None;
                    if emitter.sroa_enabled {
                        emitter.non_sroa_vec3 = spatial_sroa::collect_non_sroa_vec3(
                            &f.body,
                            &emitter.scalar_vec3_fns,
                            &emitter.inline_fns,
                            false,
                        );
                    }
                    let mut pub_body = emitter.block(&f.body, "  ");
                    if f.result == Type::Unit
                        && f.body.value.is_none()
                        && !crate::check::block_always_returns(&f.body)
                    {
                        pub_body.push_str("  return true\n");
                    }
                    emitter.direct_return = false;
                    emitter.vec3_locals.clear();
                    emitter.non_sroa_vec3.clear();
                    emitter.vec3_pre = None;
                    if f.early_returns && !direct_return {
                        emitter.need_early_return = true;
                        pub_body = format!("    return catch_return(function()\n{pub_body}    end)\n");
                    }
                    let wrap_guards = if f.public { guards.as_str() } else { "" };
                    let fn_body = match sp_wrap {
                        Some(kind) => format!(
                            "    local _r = (function(): {result}\n{pub_body}    end)()\n    return {}\n",
                            wrap_spatial_value("_r", kind)
                        ),
                        None => pub_body,
                    };
                    Some(format!(
                        "function functions.f_{}{}({params}): {}\n{wrap_guards}{fn_body}end\n",
                        f.name.text, type_params, result
                    ))
                } else if f.public {
                    let arg_names = if let Some(sig) = &scalar_sig {
                        let mut parts = Vec::with_capacity(f.params.len() + 6);
                        for ((n, _), &is_v3) in f.params.iter().zip(&sig.param_vec3) {
                            if is_v3 {
                                parts.push(format!("v_{0}[1], v_{0}[2], v_{0}[3]", n.text));
                            } else {
                                parts.push(format!("v_{}", n.text));
                            }
                        }
                        parts.join(", ")
                    } else {
                        f.params
                            .iter()
                            .map(|(n, _)| format!("v_{}", n.text))
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    let call = format!("f_{}({arg_names})", f.name.text);
                    if scalar_sig.as_ref().is_some_and(|s| s.return_vec3) {
                        emitter.need_spatial_helpers.insert("sp_vec_raw");
                        Some(format!(
                            "function functions.f_{}{}({params}): {}\n{guards}    local _rx, _ry, _rz = {call}\n    return table.freeze(sp_vec_raw(_rx, _ry, _rz))\nend\n",
                            f.name.text, type_params, result
                        ))
                    } else {
                        let ret_body = match sp_wrap {
                            Some(kind) if f.effects.invocation.contains(&Effect::Fails) => format!(
                                "    local _ok, _r = {call}\n    if _ok then _r = {} end\n    return _ok, _r\n",
                                wrap_spatial_value("_r", kind)
                            ),
                            Some(kind) => {
                                format!("    return {}\n", wrap_spatial_value(&call, kind))
                            }
                            None => format!("    return {call}\n"),
                        };
                        Some(format!(
                            "function functions.f_{}{}({params}): {}\n{guards}{ret_body}end\n",
                            f.name.text, type_params, result
                        ))
                    }
                } else {
                    None
                };
                (chunk, body_offset, wrapper)
            } else {
                let fn_header = format!(
                    "function functions.f_{}{}({params}): {}\n",
                    f.name.text,
                    type_params,
                    result
                );
                let body_offset = fn_header.len() + guards.len() + body_prefix_len;
                let chunk = format!("{fn_header}{guards}{body}end\n");
                (chunk, body_offset, None)
            };
            let (emitted_fn, offset_map) = if do_mangle {
                mangle_luau_chunk(&raw_fn, &local_fn_map, collect_map)
            } else {
                (raw_fn, Vec::new())
            };
            out.push_str(&emitted_fn);
            let fn_end = out.len();
            if emitter.inline_fns.contains_key(&f.name.text) {
                let p = std::mem::take(&mut emitter.proofs);
                emitter.inline_proofs.insert(f.name.text.clone(), p);
                if emit_local
                    && !f.public
                    && !table_only.contains(&f.name.text)
                    && external_entry != Some(f.name.text.as_str())
                {
                    inlinable_local_ranges.push((f.name.text.clone(), fn_start, fn_end));
                }
            }
            if let Some(wrapper) = public_wrapper {
                if do_mangle {
                    let (mangled_wrap, _) = mangle_luau_chunk(&wrapper, &local_fn_map, false);
                    out.push_str(&mangled_wrap);
                } else {
                    out.push_str(&wrapper);
                }
            }
            if collect_map {
                let (file, pr_line, pr_col) =
                    sourcemap::resolve_location(&f.source, emitter.source, f.name.span);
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
                        sourcemap::resolve_location(&f.source, emitter.source, span);
                    let raw_start = body_offset_in_fn + rel_start;
                    let raw_end = body_offset_in_fn + rel_end;
                    let (mapped_start, mapped_end) = if do_mangle {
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
            if f.checked_return {
                let mut wrapper = String::new();
                emitter.proofs = Default::default();
                for (index, place) in f.snapshots.iter().enumerate() {
                    let ty = f.params.iter().find(|(n, _)| n.text == place.root.text)
                        .and_then(|(_, t)| match t {
                            Type::Nominal(id) => match &self.declarations[*id].shape {
                                Shape::Record(fields) => fields.iter().find(|(n, _)| n.text == place.fields[0].text).map(|(_, t)| *t),
                                _ => None,
                            },
                            _ => None,
                        });
                    let raw_old = emitter.raw(place);
                    let captured = match ty {
                        Some(t) if matches!(Applied::of(t, &self.applied), Some(Applied::Map(..))) => {
                            format!("map_snapshot({raw_old})")
                        }
                        Some(Type::Spatial(_) | Type::Param(_) | Type::Nominal(_) | Type::Applied(_)) => {
                            emitter.snapshots = true;
                            format!("snapshot({raw_old})")
                        }
                        _ => raw_old,
                    };
                    writeln!(
                        wrapper,
                        "    local contract_old_{index} = {captured}"
                    )
                    .unwrap();
                    let kind = if matches!(ty, Some(Type::Applied(_))) { "collection" } else { "scalar" };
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
                writeln!(
                    wrapper,
                    "    local v_result = functions.f_{}({args})",
                    f.name.text
                )
                .unwrap();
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
                    let cond = emitter.expr(post);
                    if options.release {
                        writeln!(wrapper, "    assert({cond}, \"R0006\")").unwrap();
                    } else {
                        writeln!(
                            wrapper,
                            "    assert({cond}, \"R0006: postcondition false at {}\")",
                            emitter.location(post.span.start)
                        )
                        .unwrap();
                    }
                }
                let post_fn = format!(
                    "function functions.post_{}({params}): {result}\n{wrapper}    return v_result\nend\n",
                    f.name.text
                );
                if do_mangle {
                    let (mangled_post, _) = mangle_luau_chunk(&post_fn, &local_fn_map, false);
                    out.push_str(&mangled_post);
                } else {
                    out.push_str(&post_fn);
                }
            }
        }
        emitter.proofs = Default::default();
        emitter.checked_caller = false;
        emitter.inout.clear();
        if !collect_map && !include_tests {
            for (name, start, end) in inlinable_local_ranges.into_iter().rev() {
                if !emitter.used_local_fns.contains(&name) {
                    out.replace_range(start..end, "");
                }
            }
        }
        let workers_offset = out.len();
        if let Some(init) = part.and_then(|part| self.initializers.get(&part.source)) {
            writeln!(
                out,
                "if not (state :: any).in_actor then functions.f_{init}(state.realm.app) end"
            )
            .unwrap();
        }
        let task_entry = self.has_scopes && !matches!(target, Target::Module);
        if task_entry {
            out.push_str("task_runtime.entry(function()\n");
        }
        match target {
            Target::Module if part.is_some_and(|p| !p.root) => out.push_str("end\n"),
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
                if emit_remotes { out.push_str("    [\"$remotes\"] = remote_endpoints,\n"); }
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
                if self.has_ui && part.is_none() { out.push_str("    [\"$uiHost\"] = ui_host,\n"); }
                if self.has_analytics && part.is_none() {
                    out.push_str("    [\"$analyticsEvents\"] = engine.analyticsEvents,\n");
                }
                if self.has_engine {
                    out.push_str("    [\"$engineHandle\"] = engine.wrap,\n");
                    out.push_str("    [\"$engineCounts\"] = engine.counts,\n");
                }
                if self.has_spatial {
                    for helper in ["fromVector3", "fromCFrame", "toVector3", "toCFrame", "toColor3"] {
                        writeln!(out, "    [\"${helper}\"] = engine.spatial.{helper},").unwrap();
                    }
                }
                if (self.has_scopes || self.has_engine) && part.is_none() {
                    out.push_str(
                        "    [\"$setTaskHost\"] = function(host: any) task_state = host end,\n",
                    );
                }
                for f in &self.functions {
                    if f.public {
                        let need_export_freeze =
                            self.has_spatial && !emitter.local_fns.contains(&f.name.text);
                        let wrap_kind = if need_export_freeze {
                            spatial_wrap_kind(f.result, &self.applied, &self.declarations)
                        } else {
                            None
                        };
                        match wrap_kind {
                            Some(kind) if f.effects.invocation.contains(&Effect::Fails) => {
                                writeln!(
                                    out,
                                    "    [\"{0}\"] = function(...: any): (boolean, any) local _ok, _r = (functions.f_{0} :: any)(...); if _ok then _r = {1} end; return _ok, _r end,",
                                    f.name.text,
                                    wrap_spatial_value("_r", kind)
                                )
                                .unwrap();
                            }
                            Some(kind) => {
                                let call = format!("(functions.f_{} :: any)(...)", f.name.text);
                                writeln!(
                                    out,
                                    "    [\"{0}\"] = function(...: any): any return {1} end,",
                                    f.name.text,
                                    wrap_spatial_value(&call, kind)
                                )
                                .unwrap();
                            }
                            None => {
                                writeln!(
                                    out,
                                    "    [\"{}\"] = functions.f_{},",
                                    f.name.text, f.name.text
                                )
                                .unwrap();
                            }
                        }
                    }
                }
                out.push_str("}\n");
            }
            Target::Tests | Target::SeededTests(_) | Target::FilteredTests(_, _) => {
                let (seed, filter, collect_outcomes) = match target {
                    Target::Tests => (property::DEFAULT_PROPERTY_SEED, None, false),
                    Target::SeededTests(seed) => (seed, None, false),
                    Target::FilteredTests(seed, filter) => (seed, filter, true),
                    _ => unreachable!(),
                };
                if collect_outcomes {
                    out.push_str(
                        "local function __pr_escape(s: string): string\n    return (string.gsub(string.gsub(string.gsub(string.gsub(s, '\\\\', '\\\\\\\\'), '\\n', '\\\\n'), '\\r', '\\\\r'), '\\t', '\\\\t'))\nend\n",
                    );
                }
                for t in &self.tests {
                    if let Some(needle) = filter {
                        if !t.name.text.contains(needle) {
                            continue;
                        }
                    }
                    if report {
                        emitter.function.clone_from(&t.name.text);
                        emitter.file = t.source.as_ref().map(|s| s.path.clone());
                    }
                    emitter.mutable.clear();
                    emitter.unfrozen_locals.clear();
                    emitter.frozen_locals.clear();
                    emitter.mutable_arrays.clear();
                    emitter.vec3_locals.clear();
                    emitter.non_sroa_vec3.clear();
                    emitter.vec3_pre = None;
                    emitter.return_vec3 = false;
                    if emitter.sroa_enabled {
                        emitter.non_sroa_vec3 = spatial_sroa::collect_non_sroa_vec3(
                            &t.body,
                            &emitter.scalar_vec3_fns,
                            &emitter.inline_fns,
                            false,
                        );
                    }
                    emitter.source = t.source.as_ref().and_then(|s| self.generated_sources.get(&s.path));
                    emitter.stmt_marks = collect_map.then(Vec::new);
                    let code = emitter.block(&t.body, "    ");
                    let test_marks = emitter.stmt_marks.take().unwrap_or_default();
                    let test_start = out.len();
                    let body_start = if collect_outcomes {
                        out.push_str("do\n    local __ok, __err = xpcall(function()\n");
                        let start = if let Some(params) = &t.params {
                            let location = emitter.source.map(|s| s.location(t.name.span.start));
                            property::Cases::new(self, params, seed).emit(t, params, seed, location, &code, &mut out);
                            None
                        } else if t.body.value.is_some() {
                            out.push_str("    local _ = (function()\n");
                            let s = out.len();
                            out.push_str(&code);
                            out.push_str("    end)()\n");
                            Some(s)
                        } else {
                            let s = out.len();
                            out.push_str(&code);
                            Some(s)
                        };
                        writeln!(
                            out,
                            "    end, function(e: any): string return debug.traceback(tostring(e), 2) end)\n    if __ok then\n        print('__PRISTINE_TEST_PASS__\\t' .. __pr_escape({:?}))\n    else\n        print('__PRISTINE_TEST_FAIL__\\t' .. __pr_escape({:?}) .. '\\t' .. __pr_escape(tostring(__err)))\n    end\nend",
                            t.name.text, t.name.text
                        )
                        .unwrap();
                        start
                    } else if let Some(params) = &t.params {
                        let location = emitter.source.map(|s| s.location(t.name.span.start));
                        property::Cases::new(self, params, seed).emit(t, params, seed, location, &code, &mut out);
                        None
                    } else if t.body.value.is_some() {
                        let pre = "do local _ = (function()\n";
                        out.push_str(pre);
                        let start = out.len();
                        out.push_str(&code);
                        out.push_str("end)() end\n");
                        Some(start)
                    } else {
                        out.push_str("do\n");
                        let start = out.len();
                        out.push_str(&code);
                        out.push_str("end\n");
                        Some(start)
                    };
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
                        let literal = v.luau_literal(&self.applied);
                        if !io || direct_cli { return literal; }
                        let ty = t.luau();
                        format!("(function() local value: {ty} = {literal}; return {{get = function() return value end, set = function(x: {ty}) value = x end}} end)()")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let callee = if !f.public && emitter.local_fns.contains(name) {
                    if let Some(mangled) = local_fn_map.get(name) {
                        mangled.clone()
                    } else {
                        format!("f_{name}")
                    }
                } else {
                    format!("functions.f_{name}")
                };
                if f.effects.invocation.contains(&Effect::Fails) {
                    writeln!(out, "local ok, payload = {callee}({args})").unwrap();
                    if options.release {
                        out.push_str("assert(ok, 'R0004')\n");
                    } else {
                        out.push_str("assert(ok, 'R0004: operation failed')\n");
                    }
                    writeln!(
                        out,
                        "local result = payload :: {}",
                        f.result.annotation(&self.applied)
                    )
                    .unwrap();
                } else if direct_cli && f.result == Type::Unit {
                    writeln!(out, "local _ = {callee}({args})\nlocal result: true = true").unwrap();
                } else {
                    writeln!(
                        out,
                        "local result: {} = {callee}({args})",
                        f.result.annotation(&self.applied)
                    )
                    .unwrap();
                }
                match f.result {
                    Type::Int | Type::U32 | Type::I32 => out.push_str(
                        "print(if result == 0 then \"0\" else string.format(\"%.0f\", result))\n",
                    ),
                    Type::Number | Type::Refined(_) => out.push_str("print(string.format(\"%.17g\", result))\n"),
                    Type::Applied(_) | Type::Nominal(_) => {
                        out.push_str(&self.display_result(f.result));
                    }
                    Type::Param(_) => unreachable!(),
                    Type::Bytes => writeln!(out, "print({})", strings::luau_hex_display("result")).unwrap(),
                    Type::String | Type::Asset(_) => out.push_str("print(result)\n"),
                    Type::Ui(_) | Type::Realm(_) => out.push_str("print('<realm value>')\n"),
                    Type::Spatial(_) => out.push_str("print('<SpatialValue>')\n"),
                    Type::Owner(_) | Type::Engine(_) => out.push_str("print('<Instance>')\n"),
                    Type::Unit => out.push_str("print('()')\n"),
                    Type::Bool => out.push_str("print(tostring(result))\n"),
                }
            }
        }
        if task_entry {
            out.push_str("end)\n");
        }
        if !emitter.parallel_worker_defs.is_empty() {
            let mut defs = emitter.parallel_worker_defs.concat();
            if do_mangle {
                let (mangled, _) = mangle_luau_chunk(&defs, &local_fn_map, false);
                defs = mangled;
            }
            let defs_len = defs.len();
            out.insert_str(workers_offset, &defs);
            for entry in &mut raw_map {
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
        if emitter.snapshots {
            insert_rt(&mut out, mutation_offset, include_str!("../snapshot.luau"));
        }
        if emitter.mutation_runtime {
            insert_rt(&mut out, mutation_offset, include_str!("../mutation.luau"));
        }
        if emitter.need_signal {
            insert_rt(&mut out, mutation_offset, include_str!("../signals.luau"));
        }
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
            let mut singletons = String::new();
            for &(id, ref variant) in &emitter.unit_enum_singletons {
                if emitter.needs_seal(Type::Nominal(id)) {
                    writeln!(
                        singletons,
                        "local UE_{id}_{variant}: T_{id} = seal({id}, {{tag = '{variant}' :: '{variant}'}})"
                    )
                    .unwrap();
                } else {
                    writeln!(
                        singletons,
                        "local UE_{id}_{variant}: T_{id} = table.freeze({{tag = '{variant}' :: '{variant}'}})"
                    )
                    .unwrap();
                }
            }
            out.insert_str(mutation_offset, &singletons);
        }
        if emitter.need_empty_array {
            out.insert_str(mutation_offset, "local empty_array: any = table.freeze({})\n");
        }
        if emitter.need_int_text {
            out.insert_str(
                mutation_offset,
                "local function n_int_text(v: number): string\n    if v == 0 then return \"0\" end\n    if v >= -9999999999999 and v <= 9999999999999 then return tostring(v) end\n    return string.format(\"%.0f\", v)\nend\n",
            );
        }
        let oob_msg = if options.release {
            "R0001"
        } else {
            "R0001: array index out of bounds"
        };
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
        if out.contains("callable_body(") {
            let mut callable = format!("{}\n", include_str!("../callable.luau"));
            if options.release {
                callable = strip_luau_comments(&callable)
                    .replace("\"E0301: invalid callable\"", "\"E0301\"");
            }
            out.insert_str(mutation_offset, &callable);
        }
        if !emitter.need_spatial_helpers.is_empty() {
            let sp_code = emit_spatial_helpers(&emitter.need_spatial_helpers, options.release);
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
            if options.release {
                ops = strip_luau_comments(&ops)
                    .replace("\"R0001: array index out of bounds\"", "\"R0001\"");
            }
            out.insert_str(mutation_offset, &ops);
        }
        let json_aot_code = json_aot::emit_aot_codecs(
            &emitter.json_enc_order,
            &emitter.json_dec_order,
            &self.applied,
            &self.declarations,
            &emitter.sealed_nominals,
            emitter.seal_all,
            has_present_none,
        );
        if !json_aot_code.is_empty() {
            out.insert_str(mutation_offset, &json_aot_code);
        }
        if emitter.need_json_codec {
            let seal_arg = if has_seal { "seal" } else { "nil" };
            let map_sizes_arg = if has_maps { "map_sizes" } else { "nil" };
            let present_none_arg = if has_present_none { "present_none" } else { "nil" };
            let json_luau = format!(
                "{}local json_codec = newJsonCodec({seal_arg}, {map_sizes_arg}, {present_none_arg})\n",
                include_str!("../json_codec.luau")
            );
            insert_rt(&mut out, mutation_offset, &json_luau);
        }
        if emitter.need_array_snapshot_1 {
            out.insert_str(
                mutation_offset,
                "local function array_snapshot_1<T>(items: {T}): {T}\n    return if table.isfrozen(items) then items else table.freeze(table.clone(items)) :: {T}\nend\n",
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
        if let Some(m_offset) = maps_offset {
            let mut needed_maps = HashSet::new();
            let sections: Vec<_> = include_str!("../maps.luau")
                .split("--@helper ")
                .skip(1)
                .collect();
            for section in &sections {
                let (header, _) = section.split_once('\n').unwrap();
                let name = header.split_whitespace().next().unwrap();
                if out.contains(&format!("{name}(")) {
                    needed_maps.insert(name.to_owned());
                }
            }
            let mut selected = Vec::new();
            for section in sections.into_iter().rev() {
                let (header, body) = section.split_once('\n').unwrap();
                let mut names = header.split_whitespace();
                if needed_maps.contains(names.next().unwrap()) {
                    needed_maps.extend(names.map(str::to_owned));
                    selected.push(body);
                }
            }
            let mut map_code = String::new();
            for body in selected.into_iter().rev() {
                map_code.push_str(body);
            }
            if !map_code.is_empty() {
                insert_rt(&mut out, m_offset, &map_code);
            }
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
        if emitter.property_runtime {
            insert_rt(&mut out, header_len, include_str!("../roblox_props.luau"));
        }
        if emitter.string_runtime {
            insert_rt(&mut out, header_len, include_str!("../string_ops.luau"));
        }
        if emitter.byte_runtime {
            insert_rt(&mut out, header_len, include_str!("../byte_ops.luau"));
        }
        if emitter.loop_runtime {
            insert_rt(&mut out, header_len, include_str!("../finite_iteration.luau"));
        }
        let need_failure = emitter.need_failure_token
            || emitter.need_succeed
            || emitter.need_propagate
            || emitter.need_attempt;
        let control = emitter.loop_runtime
            || need_failure
            || emitter.need_try_result
            || emitter.need_early_return;
        let task_host = self.has_scopes || self.has_engine;
        out.insert_str(header_len, &emitter.runtime());
        insert_rt(
            &mut out,
            header_len,
            &profile::runtime(part.is_some(), task_host, emitter.profile_runtime, control),
        );
        if self.has_asset_types {
            insert_rt(&mut out, header_len, &self.assets.luau());
        }
        let map = if collect_map {
            let shift = out.len() - pre_insert_len;
            sourcemap::SourceMap::from_raw(&out, shift, raw_map)
        } else {
            sourcemap::SourceMap::default()
        };
        Ok((out, emitter.copies, emitter.check_sites.unwrap_or_default(), map))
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
                mark(Type::Applied(id), &self.applied, &self.declarations, &mut sealed);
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
            fn walk_expr(e: &Expr, roots: &mut HashSet<String>) {
                use ExprKind::*;
                match &e.kind {
                    Inout(p) if !p.fields.is_empty() => {
                        roots.insert(p.root.text.clone());
                    }
                    Not(x)
                    | Neg(x)
                    | BitNot(x)
                    | Field(x, _)
                    | CheckedPayload(x)
                    | ExtractOption(x)
                    | NumericUnary(_, x)
                    | ConstructionBound(_, _, x)
                    | Try(x)
                    | Return(Some(x))
                    | Rebind(x)
                    | Atom(_, x)
                    | Sleep(x)
                    | JsonEncode(x)
                    | JsonDecode(_, _, x)
                    | RobloxPropertyRead(x, ..)
                    | RemoteSend(_, _, x)
                    | OptionBlock(x)
                    | Transform(_, x) => walk_expr(x, roots),
                    Bin(_, a, b)
                    | ArrayRepeat(a, b)
                    | MapGet(a, b, _)
                    | MapOptionGet(a, b, _)
                    | MapContains(a, b, _)
                    | ArrayGet(a, b)
                    | Default(a, b)
                    | RobloxPropertyWrite(a, _, _, b)
                    | ProfileScope(a, b) => {
                        walk_expr(a, roots);
                        walk_expr(b, roots);
                    }
                    Array(xs)
                    | Tuple(xs)
                    | Call(_, xs)
                    | Bracket(_, xs)
                    | Engine(_, xs)
                    | Parallel(_, xs)
                    | Variant(_, xs)
                    | Instantiate(_, _, _, xs)
                    | Primitive(_, xs)
                    | MathOp(_, xs)
                    | StringOp(_, xs)
                    | ChannelOp(_, _, xs)
                    | RemoteEvent(_, _, _, xs)
                    | Signal(_, _, _, xs) => {
                        for x in xs {
                            walk_expr(x, roots);
                        }
                    }
                    Method(base, _, args) | Invoke(base, args) => {
                        walk_expr(base, roots);
                        for a in args {
                            walk_expr(a, roots);
                        }
                    }
                    Construct(_, _, fields, base) => {
                        for (_, v) in fields {
                            walk_expr(v, roots);
                        }
                        if let Some(b) = base {
                            walk_expr(b, roots);
                        }
                    }
                    PackRecord(_, fields) => {
                        for (_, v) in fields {
                            walk_expr(v, roots);
                        }
                    }
                    If(c, a, b) | IfLet(_, c, a, b) => {
                        walk_expr(c, roots);
                        collect_field_mut_roots(a, roots);
                        collect_field_mut_roots(b, roots);
                    }
                    Block(b) | EventHandler(_, b) | Closure(_, b) => {
                        collect_field_mut_roots(b, roots);
                    }
                    Match(v, arms) => {
                        walk_expr(v, roots);
                        for a in arms {
                            collect_field_mut_roots(&a.body, roots);
                        }
                    }
                    OwnerMapContains(_, k, _) => walk_expr(k, roots),
                    OwnerMapOp(_, _, k, _, input, limit) => {
                        walk_expr(k, roots);
                        if let Some(v) = input {
                            walk_expr(v, roots);
                        }
                        if let Some(v) = limit {
                            walk_expr(v, roots);
                        }
                    }
                    Realm(RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body)) => {
                        collect_field_mut_roots(body, roots);
                    }
                    Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => walk_expr(x, roots),
                    _ => {}
                }
            }
            for s in &b.statements {
                match s {
                    Statement::Assign(p, e) => {
                        if !p.fields.is_empty() {
                            roots.insert(p.root.text.clone());
                        }
                        walk_expr(e, roots);
                    }
                    Statement::ArraySet(p, i, v) | Statement::IndexSet(p, i, v) => {
                        if !p.fields.is_empty() {
                            roots.insert(p.root.text.clone());
                        }
                        walk_expr(i, roots);
                        walk_expr(v, roots);
                    }
                    Statement::MapSet(p, k, v, _) => {
                        if !p.fields.is_empty() {
                            roots.insert(p.root.text.clone());
                        }
                        walk_expr(k, roots);
                        walk_expr(v, roots);
                    }
                    Statement::MapRemove(p, k, _) => {
                        if !p.fields.is_empty() {
                            roots.insert(p.root.text.clone());
                        }
                        walk_expr(k, roots);
                    }
                    Statement::Let(_, _, e)
                    | Statement::Var(_, _, e)
                    | Statement::LetTuple(_, e)
                    | Statement::Discard(e)
                    | Statement::Assert(e)
                    | Statement::PayloadLet(_, e) => walk_expr(e, roots),
                    Statement::If(_, c, a, b) => {
                        walk_expr(c, roots);
                        collect_field_mut_roots(a, roots);
                        collect_field_mut_roots(b, roots);
                    }
                    Statement::ForArray(_, src, body)
                    | Statement::ForSet(_, src, body, _)
                    | Statement::ForMap(_, _, src, body) => {
                        walk_expr(src, roots);
                        collect_field_mut_roots(body, roots);
                    }
                    Statement::ForRange(_, lo, hi, body)
                    | Statement::WhileBounded(lo, hi, body) => {
                        walk_expr(lo, roots);
                        walk_expr(hi, roots);
                        collect_field_mut_roots(body, roots);
                    }
                    Statement::ForReceiver(_, _, body)
                    | Statement::ForDrained(_, _, body)
                    | Statement::ForOwnerMap(_, _, _, body)
                    | Statement::Defer(_, body, _)
                    | Statement::Spawn(_, body, _)
                    | Statement::Branch(_, body, _) => {
                        collect_field_mut_roots(body, roots);
                    }
                    Statement::Group { arms, .. } => {
                        for (arm, _) in arms {
                            collect_field_mut_roots(arm, roots);
                        }
                    }
                    Statement::OpenScope(_, _, Some((_, args))) => {
                        for a in args {
                            walk_expr(a, roots);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(v) = &b.value {
                walk_expr(v, roots);
            }
        }
        #[allow(clippy::too_many_arguments)]
        fn walk_sealed_expr(
            e: &Expr,
            applied: &[Applied],
            declarations: &[Declaration],
            generic_fns: &HashSet<&str>,
            field_muts: &HashSet<String>,
            out: &mut (HashSet<usize>, HashSet<usize>),
        ) {
            use ExprKind::*;
            match &e.kind {
                Bin(Op::Eq | Op::Ne, a, b) => {
                    if let Some(ty) = a.ty {
                        mark(ty, applied, declarations, out);
                    }
                    if let Some(ty) = b.ty {
                        mark(ty, applied, declarations, out);
                    }
                    walk_sealed_expr(a, applied, declarations, generic_fns, field_muts, out);
                    walk_sealed_expr(b, applied, declarations, generic_fns, field_muts, out);
                }
                JsonEncode(x) => {
                    if let Some(ty) = x.ty {
                        mark(ty, applied, declarations, out);
                    }
                    walk_sealed_expr(x, applied, declarations, generic_fns, field_muts, out);
                }
                JsonDecode(t, _, x) => {
                    mark(*t, applied, declarations, out);
                    walk_sealed_expr(x, applied, declarations, generic_fns, field_muts, out);
                }
                Parallel(_, args) => {
                    if let Some(ty) = e.ty {
                        mark(ty, applied, declarations, out);
                    }
                    for a in args {
                        if let Some(ty) = a.ty {
                            mark(ty, applied, declarations, out);
                        }
                        walk_sealed_expr(a, applied, declarations, generic_fns, field_muts, out);
                    }
                }
                Call(n, args) | Bracket(n, args) => {
                    if generic_fns.contains(n.text.as_str()) {
                        if let Some(ty) = e.ty {
                            mark(ty, applied, declarations, out);
                        }
                        for a in args {
                            if let Some(ty) = a.ty {
                                mark(ty, applied, declarations, out);
                            }
                        }
                    }
                    for a in args {
                        walk_sealed_expr(a, applied, declarations, generic_fns, field_muts, out);
                    }
                }
                Not(x)
                | Neg(x)
                | BitNot(x)
                | Field(x, _)
                | CheckedPayload(x)
                | ExtractOption(x)
                | NumericUnary(_, x)
                | ConstructionBound(_, _, x)
                | Try(x)
                | Return(Some(x))
                | Rebind(x)
                | Atom(_, x)
                | Sleep(x)
                | RobloxPropertyRead(x, ..)
                | RemoteSend(_, _, x)
                | OptionBlock(x)
                | Transform(_, x) => {
                    walk_sealed_expr(x, applied, declarations, generic_fns, field_muts, out);
                }
                Bin(_, a, b)
                | ArrayRepeat(a, b)
                | MapGet(a, b, _)
                | MapOptionGet(a, b, _)
                | MapContains(a, b, _)
                | ArrayGet(a, b)
                | Default(a, b)
                | RobloxPropertyWrite(a, _, _, b)
                | ProfileScope(a, b) => {
                    walk_sealed_expr(a, applied, declarations, generic_fns, field_muts, out);
                    walk_sealed_expr(b, applied, declarations, generic_fns, field_muts, out);
                }
                Array(xs)
                | Tuple(xs)
                | Engine(_, xs)
                | Variant(_, xs)
                | Instantiate(_, _, _, xs)
                | Primitive(_, xs)
                | MathOp(_, xs)
                | StringOp(_, xs)
                | ChannelOp(_, _, xs)
                | RemoteEvent(_, _, _, xs)
                | Signal(_, _, _, xs) => {
                    for x in xs {
                        walk_sealed_expr(x, applied, declarations, generic_fns, field_muts, out);
                    }
                }
                Method(base, _, args) | Invoke(base, args) => {
                    walk_sealed_expr(base, applied, declarations, generic_fns, field_muts, out);
                    for a in args {
                        walk_sealed_expr(a, applied, declarations, generic_fns, field_muts, out);
                    }
                }
                Construct(_, _, fields, base) => {
                    for (_, v) in fields {
                        walk_sealed_expr(v, applied, declarations, generic_fns, field_muts, out);
                    }
                    if let Some(b) = base {
                        walk_sealed_expr(b, applied, declarations, generic_fns, field_muts, out);
                    }
                }
                PackRecord(_, fields) => {
                    for (_, v) in fields {
                        walk_sealed_expr(v, applied, declarations, generic_fns, field_muts, out);
                    }
                }
                If(c, a, b) | IfLet(_, c, a, b) => {
                    walk_sealed_expr(c, applied, declarations, generic_fns, field_muts, out);
                    walk_sealed_block(a, applied, declarations, generic_fns, field_muts, out);
                    walk_sealed_block(b, applied, declarations, generic_fns, field_muts, out);
                }
                Block(b) | EventHandler(_, b) | Closure(_, b) => {
                    walk_sealed_block(b, applied, declarations, generic_fns, field_muts, out);
                }
                Match(v, arms) => {
                    walk_sealed_expr(v, applied, declarations, generic_fns, field_muts, out);
                    for a in arms {
                        walk_sealed_block(
                            &a.body,
                            applied,
                            declarations,
                            generic_fns,
                            field_muts,
                            out,
                        );
                    }
                }
                OwnerMapContains(_, k, _) => {
                    walk_sealed_expr(k, applied, declarations, generic_fns, field_muts, out);
                }
                OwnerMapOp(_, _, k, _, input, limit) => {
                    walk_sealed_expr(k, applied, declarations, generic_fns, field_muts, out);
                    if let Some(v) = input {
                        walk_sealed_expr(v, applied, declarations, generic_fns, field_muts, out);
                    }
                    if let Some(v) = limit {
                        walk_sealed_expr(v, applied, declarations, generic_fns, field_muts, out);
                    }
                }
                Realm(RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body)) => {
                    walk_sealed_block(body, applied, declarations, generic_fns, field_muts, out);
                }
                Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => {
                    walk_sealed_expr(x, applied, declarations, generic_fns, field_muts, out);
                }
                _ => {}
            }
        }
        fn walk_sealed_block(
            b: &Block,
            applied: &[Applied],
            declarations: &[Declaration],
            generic_fns: &HashSet<&str>,
            field_muts: &HashSet<String>,
            out: &mut (HashSet<usize>, HashSet<usize>),
        ) {
            for s in &b.statements {
                match s {
                    Statement::Var(n, _, e) => {
                        if field_muts.contains(&n.text) {
                            if let Some(ty) = e.ty {
                                mark(ty, applied, declarations, out);
                            }
                        }
                        walk_sealed_expr(e, applied, declarations, generic_fns, field_muts, out);
                    }
                    Statement::Let(_, _, e)
                    | Statement::LetTuple(_, e)
                    | Statement::Assign(_, e)
                    | Statement::Discard(e)
                    | Statement::Assert(e)
                    | Statement::PayloadLet(_, e) => {
                        walk_sealed_expr(e, applied, declarations, generic_fns, field_muts, out);
                    }
                    Statement::ArraySet(_, i, v)
                    | Statement::IndexSet(_, i, v)
                    | Statement::MapSet(_, i, v, _) => {
                        walk_sealed_expr(i, applied, declarations, generic_fns, field_muts, out);
                        walk_sealed_expr(v, applied, declarations, generic_fns, field_muts, out);
                    }
                    Statement::MapRemove(_, k, _) => {
                        walk_sealed_expr(k, applied, declarations, generic_fns, field_muts, out);
                    }
                    Statement::If(_, c, a, b) => {
                        walk_sealed_expr(c, applied, declarations, generic_fns, field_muts, out);
                        walk_sealed_block(a, applied, declarations, generic_fns, field_muts, out);
                        walk_sealed_block(b, applied, declarations, generic_fns, field_muts, out);
                    }
                    Statement::ForArray(_, src, body)
                    | Statement::ForSet(_, src, body, _)
                    | Statement::ForMap(_, _, src, body) => {
                        walk_sealed_expr(src, applied, declarations, generic_fns, field_muts, out);
                        walk_sealed_block(body, applied, declarations, generic_fns, field_muts, out);
                    }
                    Statement::ForRange(_, lo, hi, body)
                    | Statement::WhileBounded(lo, hi, body) => {
                        walk_sealed_expr(lo, applied, declarations, generic_fns, field_muts, out);
                        walk_sealed_expr(hi, applied, declarations, generic_fns, field_muts, out);
                        walk_sealed_block(body, applied, declarations, generic_fns, field_muts, out);
                    }
                    Statement::ForReceiver(_, _, body)
                    | Statement::ForDrained(_, _, body)
                    | Statement::ForOwnerMap(_, _, _, body)
                    | Statement::Defer(_, body, _)
                    | Statement::Spawn(_, body, _)
                    | Statement::Branch(_, body, _) => {
                        walk_sealed_block(body, applied, declarations, generic_fns, field_muts, out);
                    }
                    Statement::Group { arms, .. } => {
                        for (arm, _) in arms {
                            walk_sealed_block(
                                arm,
                                applied,
                                declarations,
                                generic_fns,
                                field_muts,
                                out,
                            );
                        }
                    }
                    Statement::OpenScope(_, _, Some((_, args))) => {
                        for a in args {
                            walk_sealed_expr(a, applied, declarations, generic_fns, field_muts, out);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(v) = &b.value {
                walk_sealed_expr(v, applied, declarations, generic_fns, field_muts, out);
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
            walk_sealed_block(
                &f.body,
                &self.applied,
                &self.declarations,
                &generic_fns,
                &field_muts,
                &mut sealed,
            );
            for pre in &f.requires {
                walk_sealed_expr(
                    pre,
                    &self.applied,
                    &self.declarations,
                    &generic_fns,
                    &field_muts,
                    &mut sealed,
                );
            }
            for post in &f.ensures {
                walk_sealed_expr(
                    post,
                    &self.applied,
                    &self.declarations,
                    &generic_fns,
                    &field_muts,
                    &mut sealed,
                );
            }
        }
        for t in &self.tests {
            let mut field_muts = HashSet::new();
            collect_field_mut_roots(&t.body, &mut field_muts);
            walk_sealed_block(
                &t.body,
                &self.applied,
                &self.declarations,
                &generic_fns,
                &field_muts,
                &mut sealed,
            );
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

fn collect_forwarded_inout_callees(
    b: &Block,
    io_names: &HashSet<&str>,
    out: &mut HashSet<String>,
) {
    fn walk_expr(e: &Expr, io_names: &HashSet<&str>, out: &mut HashSet<String>) {
        use ExprKind::*;
        match &e.kind {
            Call(n, args) | Bracket(n, args) | Instantiate(n, _, _, args) => {
                if args.iter().any(|a| {
                    matches!(&a.kind, Inout(p) if io_names.contains(p.root.text.as_str()))
                }) {
                    out.insert(n.text.clone());
                }
                for a in args {
                    walk_expr(a, io_names, out);
                }
            }
            Not(x)
            | Neg(x)
            | BitNot(x)
            | Field(x, _)
            | CheckedPayload(x)
            | ExtractOption(x)
            | NumericUnary(_, x)
            | ConstructionBound(_, _, x)
            | Try(x)
            | Return(Some(x))
            | Rebind(x)
            | Atom(_, x)
            | Sleep(x)
            | JsonEncode(x)
            | JsonDecode(_, _, x)
            | RobloxPropertyRead(x, ..)
            | RemoteSend(_, _, x)
            | OptionBlock(x)
            | Transform(_, x) => walk_expr(x, io_names, out),
            Bin(_, a, b)
            | ArrayRepeat(a, b)
            | MapGet(a, b, _)
            | MapOptionGet(a, b, _)
            | MapContains(a, b, _)
            | ArrayGet(a, b)
            | Default(a, b)
            | RobloxPropertyWrite(a, _, _, b)
            | ProfileScope(a, b) => {
                walk_expr(a, io_names, out);
                walk_expr(b, io_names, out);
            }
            Array(xs)
            | Tuple(xs)
            | Engine(_, xs)
            | Parallel(_, xs)
            | Variant(_, xs)
            | Primitive(_, xs)
            | MathOp(_, xs)
            | StringOp(_, xs)
            | ChannelOp(_, _, xs)
            | RemoteEvent(_, _, _, xs)
            | Signal(_, _, _, xs) => {
                for a in xs {
                    walk_expr(a, io_names, out);
                }
            }
            Method(base, _, args) | Invoke(base, args) => {
                walk_expr(base, io_names, out);
                for a in args {
                    walk_expr(a, io_names, out);
                }
            }
            Construct(_, _, fields, base) => {
                for (_, v) in fields {
                    walk_expr(v, io_names, out);
                }
                if let Some(b) = base {
                    walk_expr(b, io_names, out);
                }
            }
            PackRecord(_, fields) => {
                for (_, v) in fields {
                    walk_expr(v, io_names, out);
                }
            }
            OwnerMapContains(_, k, _) => walk_expr(k, io_names, out),
            OwnerMapOp(_, _, k, _, input, limit) => {
                walk_expr(k, io_names, out);
                if let Some(v) = input {
                    walk_expr(v, io_names, out);
                }
                if let Some(v) = limit {
                    walk_expr(v, io_names, out);
                }
            }
            If(c, a, b) | IfLet(_, c, a, b) => {
                walk_expr(c, io_names, out);
                collect_forwarded_inout_callees(a, io_names, out);
                collect_forwarded_inout_callees(b, io_names, out);
            }
            Block(b) | EventHandler(_, b) | Closure(_, b) => {
                collect_forwarded_inout_callees(b, io_names, out);
            }
            Match(v, arms) => {
                walk_expr(v, io_names, out);
                for a in arms {
                    collect_forwarded_inout_callees(&a.body, io_names, out);
                }
            }
            Realm(RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body)) => {
                collect_forwarded_inout_callees(body, io_names, out);
            }
            Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => walk_expr(x, io_names, out),
            _ => {}
        }
    }
    for s in &b.statements {
        match s {
            Statement::Let(_, _, e)
            | Statement::Var(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Assign(_, e)
            | Statement::Discard(e)
            | Statement::Assert(e)
            | Statement::PayloadLet(_, e) => walk_expr(e, io_names, out),
            Statement::MapSet(_, k, v, _)
            | Statement::ArraySet(_, k, v)
            | Statement::IndexSet(_, k, v) => {
                walk_expr(k, io_names, out);
                walk_expr(v, io_names, out);
            }
            Statement::MapRemove(_, k, _) => walk_expr(k, io_names, out),
            Statement::If(_, c, a, b) => {
                walk_expr(c, io_names, out);
                collect_forwarded_inout_callees(a, io_names, out);
                collect_forwarded_inout_callees(b, io_names, out);
            }
            Statement::ForArray(_, src, body)
            | Statement::ForSet(_, src, body, _)
            | Statement::ForMap(_, _, src, body) => {
                walk_expr(src, io_names, out);
                collect_forwarded_inout_callees(body, io_names, out);
            }
            Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                walk_expr(a, io_names, out);
                walk_expr(b, io_names, out);
                collect_forwarded_inout_callees(body, io_names, out);
            }
            Statement::ForReceiver(_, _, body)
            | Statement::ForDrained(_, _, body)
            | Statement::ForOwnerMap(_, _, _, body)
            | Statement::Defer(_, body, _)
            | Statement::Spawn(_, body, _)
            | Statement::Branch(_, body, _) => {
                collect_forwarded_inout_callees(body, io_names, out);
            }
            Statement::Group { arms, .. } => {
                for (arm, _) in arms {
                    collect_forwarded_inout_callees(arm, io_names, out);
                }
            }
            Statement::OpenScope(_, _, Some((_, args))) => {
                for a in args {
                    walk_expr(a, io_names, out);
                }
            }
            _ => {}
        }
    }
    if let Some(v) = &b.value {
        walk_expr(v, io_names, out);
    }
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
    Callable { direct: bool, fails: bool },
}

pub(super) fn spatial_wrap_kind(
    ty: Type,
    applied: &[Applied],
    declarations: &[Declaration],
) -> Option<SpatialWrap> {
    if matches!(ty, Type::Spatial(spatial::Kind::Vector | spatial::Kind::Pose)) {
        return Some(SpatialWrap::Direct);
    }
    if let Type::Applied(id) = ty {
        match &applied[id] {
            Applied::Completion(t) => {
                return spatial_freeze_kind(*t, applied, declarations)
                    .map(|_| SpatialWrap::Completion);
            }
            Applied::Callable(c) => {
                return spatial_freeze_kind(c.result, applied, declarations).map(|direct| {
                    SpatialWrap::Callable {
                        direct,
                        fails: c.effects.invocation.contains(&Effect::Fails),
                    }
                });
            }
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
        SpatialWrap::Callable { direct, fails } => {
            let fr = if direct { "freeze" } else { "freezeDeep" };
            let body = if fails {
                format!("function(...: any): (boolean, any) local _ok, _v = _fn(...); if _ok then _v = engine.spatial.{fr}(_v) end; return _ok, _v end")
            } else {
                format!("function(...: any): any return engine.spatial.{fr}(_fn(...)) end")
            };
            format!(
                "(function(_c: any): any if type(_c) ~= 'table' or type(_c.invoke) ~= 'function' then return _c end; local _fn = _c.invoke; local _w = table.freeze({{invoke = {body}}}); nominal_types[_w] = nominal_types[_c]; return _w end)({expr})"
            )
        }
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

fn emit_spatial_helpers(used: &HashSet<&'static str>, release: bool) -> String {
    let mut out = String::new();
    let err = if release { "\"R0001\"" } else { "\"R0001: nonfinite spatial component\"" };
    let needs_mt = [
        "sp_vec",
        "sp_vec_raw",
        "sp_add",
        "sp_delta",
        "sp_scale",
        "sp_cross",
        "sp_right",
        "sp_up",
        "sp_look",
        "sp_pos",
        "sp_lerp_vec",
        "sp_dir_local",
        "sp_dir_world",
        "sp_pt_local",
        "sp_pt_world",
    ]
    .iter()
    .any(|k| used.contains(k));
    if needs_mt {
        out.push_str("local sp_mt_v3: any = engine.spatial.mtVec3\n");
    }
    if used.contains("sp_vec_raw") {
        out.push_str("local function sp_vec_raw(x: number, y: number, z: number): {number}\n    return setmetatable({x, y, z}, sp_mt_v3) :: any\nend\n");
    }
    if used.contains("sp_vec") {
        writeln!(
            out,
            "local function sp_vec(x: number, y: number, z: number): {{number}}\n    if x - x ~= 0 or y - y ~= 0 or z - z ~= 0 then error({err}, 0) end\n    return setmetatable({{x, y, z}}, sp_mt_v3) :: any\nend"
        )
        .unwrap();
    }
    if used.contains("sp_add") {
        writeln!(
            out,
            "local function sp_add(a: {{number}}, b: {{number}}): {{number}}\n    local x, y, z = a[1] + b[1], a[2] + b[2], a[3] + b[3]\n    if x - x ~= 0 or y - y ~= 0 or z - z ~= 0 then error({err}, 0) end\n    return setmetatable({{x, y, z}}, sp_mt_v3) :: any\nend"
        )
        .unwrap();
    }
    if used.contains("sp_delta") {
        writeln!(
            out,
            "local function sp_delta(a: {{number}}, b: {{number}}): {{number}}\n    local x, y, z = a[1] - b[1], a[2] - b[2], a[3] - b[3]\n    if x - x ~= 0 or y - y ~= 0 or z - z ~= 0 then error({err}, 0) end\n    return setmetatable({{x, y, z}}, sp_mt_v3) :: any\nend"
        )
        .unwrap();
    }
    if used.contains("sp_scale") {
        writeln!(
            out,
            "local function sp_scale(v: {{number}}, s: number): {{number}}\n    local x, y, z = v[1] * s, v[2] * s, v[3] * s\n    if x - x ~= 0 or y - y ~= 0 or z - z ~= 0 then error({err}, 0) end\n    return setmetatable({{x, y, z}}, sp_mt_v3) :: any\nend"
        )
        .unwrap();
    }
    if used.contains("sp_cross") {
        writeln!(
            out,
            "local function sp_cross(a: {{number}}, b: {{number}}): {{number}}\n    local x, y, z = a[2] * b[3] - a[3] * b[2], a[3] * b[1] - a[1] * b[3], a[1] * b[2] - a[2] * b[1]\n    if x - x ~= 0 or y - y ~= 0 or z - z ~= 0 then error({err}, 0) end\n    return setmetatable({{x, y, z}}, sp_mt_v3) :: any\nend"
        )
        .unwrap();
    }
    if used.contains("sp_dot") {
        writeln!(
            out,
            "local function sp_dot(a: {{number}}, b: {{number}}): number\n    local r = a[1] * b[1] + a[2] * b[2] + a[3] * b[3]\n    if r - r ~= 0 then error({err}, 0) end\n    return r\nend"
        )
        .unwrap();
    }
    if used.contains("sp_dot3") {
        writeln!(
            out,
            "local function sp_dot3(ax: number, ay: number, az: number, bx: number, by: number, bz: number): number\n    local r = ax * bx + ay * by + az * bz\n    if r - r ~= 0 then error({err}, 0) end\n    return r\nend"
        )
        .unwrap();
    }
    if used.contains("sp_mag") {
        writeln!(
            out,
            "local function sp_mag(v: {{number}}): number\n    local r = math.sqrt(v[1] * v[1] + v[2] * v[2] + v[3] * v[3])\n    if r - r ~= 0 then error({err}, 0) end\n    return r\nend"
        )
        .unwrap();
    }
    if used.contains("sp_mag3") {
        writeln!(
            out,
            "local function sp_mag3(x: number, y: number, z: number): number\n    local r = math.sqrt(x * x + y * y + z * z)\n    if r - r ~= 0 then error({err}, 0) end\n    return r\nend"
        )
        .unwrap();
    }
    if used.contains("sp_dist") {
        writeln!(
            out,
            "local function sp_dist(a: {{number}}, b: {{number}}): number\n    local dx, dy, dz = a[1] - b[1], a[2] - b[2], a[3] - b[3]\n    local r = math.sqrt(dx * dx + dy * dy + dz * dz)\n    if r - r ~= 0 then error({err}, 0) end\n    return r\nend"
        )
        .unwrap();
    }
    if used.contains("sp_dist3") {
        writeln!(
            out,
            "local function sp_dist3(ax: number, ay: number, az: number, bx: number, by: number, bz: number): number\n    local dx, dy, dz = ax - bx, ay - by, az - bz\n    local r = math.sqrt(dx * dx + dy * dy + dz * dz)\n    if r - r ~= 0 then error({err}, 0) end\n    return r\nend"
        )
        .unwrap();
    }
    if used.contains("sp_right") {
        out.push_str("local function sp_right(p: {number}): {number}\n    return setmetatable({p[4], p[7], p[10]}, sp_mt_v3) :: any\nend\n");
    }
    if used.contains("sp_up") {
        out.push_str("local function sp_up(p: {number}): {number}\n    return setmetatable({p[5], p[8], p[11]}, sp_mt_v3) :: any\nend\n");
    }
    if used.contains("sp_look") {
        out.push_str("local function sp_look(p: {number}): {number}\n    return setmetatable({-p[6], -p[9], -p[12]}, sp_mt_v3) :: any\nend\n");
    }
    if used.contains("sp_pos") {
        out.push_str("local function sp_pos(p: {number}): {number}\n    return setmetatable({p[1], p[2], p[3]}, sp_mt_v3) :: any\nend\n");
    }
    if used.contains("sp_lerp_vec") {
        writeln!(
            out,
            "local function sp_lerp_vec(a: {{number}}, b: {{number}}, t: number): {{number}}\n    local x, y, z = a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, a[3] + (b[3] - a[3]) * t\n    if x - x ~= 0 or y - y ~= 0 or z - z ~= 0 then error({err}, 0) end\n    return setmetatable({{x, y, z}}, sp_mt_v3) :: any\nend"
        )
        .unwrap();
    }
    if used.contains("sp_dir_local") {
        writeln!(
            out,
            "local function sp_dir_local(p: {{number}}, v: {{number}}): {{number}}\n    local x, y, z = v[1], v[2], v[3]\n    local a, b, c = p[4] * x + p[7] * y + p[10] * z, p[5] * x + p[8] * y + p[11] * z, p[6] * x + p[9] * y + p[12] * z\n    if a - a ~= 0 or b - b ~= 0 or c - c ~= 0 then error({err}, 0) end\n    return setmetatable({{a, b, c}}, sp_mt_v3) :: any\nend"
        )
        .unwrap();
    }
    if used.contains("sp_dir_world") {
        writeln!(
            out,
            "local function sp_dir_world(p: {{number}}, v: {{number}}): {{number}}\n    local x, y, z = v[1], v[2], v[3]\n    local a, b, c = p[4] * x + p[5] * y + p[6] * z, p[7] * x + p[8] * y + p[9] * z, p[10] * x + p[11] * y + p[12] * z\n    if a - a ~= 0 or b - b ~= 0 or c - c ~= 0 then error({err}, 0) end\n    return setmetatable({{a, b, c}}, sp_mt_v3) :: any\nend"
        )
        .unwrap();
    }
    if used.contains("sp_pt_local") {
        writeln!(
            out,
            "local function sp_pt_local(p: {{number}}, v: {{number}}): {{number}}\n    local x, y, z = v[1] - p[1], v[2] - p[2], v[3] - p[3]\n    local a, b, c = p[4] * x + p[7] * y + p[10] * z, p[5] * x + p[8] * y + p[11] * z, p[6] * x + p[9] * y + p[12] * z\n    if a - a ~= 0 or b - b ~= 0 or c - c ~= 0 then error({err}, 0) end\n    return setmetatable({{a, b, c}}, sp_mt_v3) :: any\nend"
        )
        .unwrap();
    }
    if used.contains("sp_pt_world") {
        writeln!(
            out,
            "local function sp_pt_world(p: {{number}}, v: {{number}}): {{number}}\n    local x, y, z = v[1], v[2], v[3]\n    local a, b, c = p[4] * x + p[5] * y + p[6] * z + p[1], p[7] * x + p[8] * y + p[9] * z + p[2], p[10] * x + p[11] * y + p[12] * z + p[3]\n    if a - a ~= 0 or b - b ~= 0 or c - c ~= 0 then error({err}, 0) end\n    return setmetatable({{a, b, c}}, sp_mt_v3) :: any\nend"
        )
        .unwrap();
    }
    out
}
