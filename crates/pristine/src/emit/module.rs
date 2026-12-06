use super::*;

impl Module {

    /// Display needs static field types since an unboxed option loses its tag at runtime.
    fn display_result(&self, result: Type) -> String {
        fn display(ty: Type, value: &str) -> String {
            match ty {
                Type::Nominal(_) | Type::Applied(_) => format!("show.{}({value})", ty.luau()),
                Type::Number | Type::Measured(_) | Type::Refined(_) => format!("string.format('%.17g', {value})"),
                Type::Int | Type::I32 | Type::U32 => {
                    format!("(if {value} == 0 then '0' else string.format('%.0f', {value}))")
                }
                Type::Bytes => strings::luau_hex_display(value),
                Type::String | Type::Asset(_) => value.to_owned(),
                Type::Ui(_) | Type::Realm(_) => "'<realm value>'".into(),
                Type::Spatial(_) => "'<SpatialValue>'".into(),
                Type::Owner(_) | Type::Engine(_) => "'<Instance>'".into(),
                Type::Unit => "'()'".into(),
                Type::Bool | Type::Param => format!("tostring({value})"),
            }
        }
        let mut out = String::from("local show: {[string]: (any) -> string} = {}\n");
        for (i, shape) in self.applied.iter().enumerate() {
            let body = match *shape {
                Applied::Completion(_) | Applied::Admission(_) | Applied::Outcome(_) | Applied::Endpoint(..) => "return '<endpoint>'".into(),
                Applied::Callable(_) => "return '<function>'".into(),
                Applied::Array(t) => format!("local parts = {{}}; for _, item in v do table.insert(parts, {}) end; return '[' .. table.concat(parts, ', ') .. ']'", display(t,"item")),
                Applied::Set(_) if composite_set(shape).is_some() => "return 'Set(len = ' .. tostring(map_sizes[v]) .. ')'".into(),
                Applied::Set(_) => "local n = 0; for _ in v do n += 1 end; return 'Set(len = ' .. tostring(n) .. ')'".into(),
                Applied::Deque(_) => "return '<deque>'".into(),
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
        self.emit_with_copy_report(target, optimize)
            .map(|(code, _)| code)
    }

    pub fn emit_with_copy_report(
        &self,
        target: Target<'_>,
        optimize: Option<u8>,
    ) -> Result<(String, Vec<String>)> {
        self.emit_linked(target, optimize, None)
    }

    /// Emit Luau along with a Luau-line -> Pristine file:line:col source map.
    pub fn emit_with_sourcemap(
        &self,
        target: Target<'_>,
        optimize: Option<u8>,
    ) -> Result<(String, sourcemap::SourceMap)> {
        self.emit_reported(target, optimize, None, false, true)
            .map(|(code, _, _, map)| (code, map))
    }

    pub(crate) fn emit_linked(
        &self,
        target: Target<'_>,
        optimize: Option<u8>,
        part: Option<&placement::Part<'_>>,
    ) -> Result<(String, Vec<String>)> {
        self.emit_reported(target, optimize, part, false, false)
            .map(|(code, copies, _, _)| (code, copies))
    }

    /// Arithmetic check decisions from the same pass that emits each operation.
    pub fn emit_with_check_report(&self, target: Target<'_>, optimize: Option<u8>)
        -> Result<(String, Vec<release_checks::CheckSite>)> {
        self.emit_reported(target, optimize, None, true, false)
            .map(|(code, _, checks, _)| (code, checks))
    }

    pub(crate) fn emit_reported(&self, target: Target<'_>, optimize: Option<u8>,
        part: Option<&placement::Part<'_>>, report: bool, collect_map: bool)
        -> Result<(String, Vec<String>, Vec<release_checks::CheckSite>, sourcemap::SourceMap)> {
        let mut out = String::new();
        if let Some(level) = optimize {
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
        let client_catalog = self.native_modules.values().any(|n| n.client_catalog);
        if self.native_modules.values().any(|n| !n.client_catalog) && part.is_none() {
            return Err(error("E0240", Span {start:0,end:0}, "native module requires a linked build"));
        }
        let native_module = part.and_then(|p| self.native_modules.get(&p.source))
            .filter(|n| !n.client_catalog);
        let host_inputs: std::collections::BTreeSet<_> = self.native_modules.values()
            .filter_map(|n| n.host_library.as_ref().map(|lib| lib.name.as_str())).collect();
        let bind_root = !host_inputs.is_empty() && part.is_some_and(|p| p.root);
        let defer_native = !host_inputs.is_empty() && native_module.is_some();
        if let Some(native) = native_module {
            // The compiled adapter must have no lexical access to the injected
            // objects, realm state or engine host, even during initialization.
            if defer_native {
                out.push_str("local function loadReviewedNative()\n");
                out.push_str(&native.code);
                out.push_str("return native_api, native_values\nend\n");
            } else {
                out.push_str(&native.code);
            }
        }
        if bind_root {
            out.push_str(include_str!("../native/bind_host.luau"));
            out.push_str("return hostModule({");
            for name in host_inputs {
                write!(out, "[{}]=true,", strings::luau_literal(name)).unwrap();
            }
            out.push_str("}, function(host_libraries: {[string]: any}): any\n");
        }
        if let Some(part) = part {
            part.write_prelude(&mut out, self.has_analytics, bind_root);
            if bind_root { out.push_str("state.hostLibraries = host_libraries\n"); }
            if defer_native {
                out.push_str("local native_api, native_values = loadReviewedNative()\n");
            }
            if let Some(lib) = native_module.and_then(|n| n.host_library.as_ref()) {
                writeln!(out, "local injected_library: any = state.hostLibraries[{}]", strings::luau_literal(&lib.name)).unwrap();
            }
            if self.has_ui && part.root {
                out.push_str(include_str!("../ui_roblox.luau"));
                out.push_str(include_str!("../ui.luau"));
                out.push_str("state.ui = ui_runtime\n");
            }
        }
        if client_catalog {
            if part.is_none_or(|p| p.root) {
                out.push_str(if part.is_some() {
                    "local function clientHostEnv(): any return { game = game, Enum = Enum } end\n"
                } else {
                    "local function clientHostEnv(): any return getfenv() end\n"
                });
                out.push_str(include_str!("../native/client.luau"));
                if part.is_some() { out.push_str("state.client_api = client_api\n"); }
            } else {
                out.push_str("local client_api = state.client_api\n");
            }
        }
        if let Some(part) = part {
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
            } else if client_catalog && matches!(target, Target::Module) {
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
            engine::emit_runtime(&mut out, part.is_some(), self.has_analytics, self.has_spatial, &target);
        }
        if self.functions.iter().any(|f| f.scene().is_some()) {
            out.push_str(if part.is_some() { "local sceneRoot: any = game\n" } else { "local sceneRoot: any = nil\n" });
            out.push_str(include_str!("../scene.luau"));
        }
        let header_len = out.len();
        let has_seal = self.has_spatial
            || !self.declarations.is_empty()
            || !self.applied.is_empty()
            || self.functions.iter().any(|f| f.generic);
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
                            actual
                                .compatible(target)
                                .is_ok()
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
                    Applied::Array(t) => format!("{{{}}}", t.luau()),
                    Applied::Deque(_) | Applied::Atom(_) | Applied::Set(_) | Applied::Map(..) => "{[any]: any}".into(),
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
            if self.functions.iter().any(|f| f.propagates) {
                out.push_str(include_str!("../try_result.luau"));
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
        let composite_sets = self.applied.iter().enumerate()
            .filter_map(|(id, shape)| composite_set(shape).map(|key| (id, key)))
            .collect::<Vec<_>>();
        let has_maps = !composite_sets.is_empty() || self.applied.iter().any(|t| matches!(t, Applied::Map(..)));
        if has_maps {
            out.push_str(if part.is_some() {
                "local present_none = state.present_none\nlocal map_sizes = state.map_sizes\n"
            } else {
                include_str!("../maps_state.luau")
            });
            out.push_str(include_str!("../maps.luau"));
        }
        let emit_remotes = !self.remotes.is_empty() && part.is_none_or(|p| p.root);
        if emit_remotes {
            remote::emit(self, &mut out, part.is_some(), !matches!(target, Target::Module));
            // Dependency initializers may call a client sender.
            if let Some(part) = part { part.write_requires(&mut out); }
        } else if !self.remotes.is_empty() {
            out.push_str("local wire_senders: {[string]: (any) -> true} = state.wireSenders\nlocal wire_transport: {[string]: any} = state.wireTransport\n");
        }
        if self.applied.iter().any(|t| matches!(t, Applied::Deque(_) | Applied::Atom(_) | Applied::Set(_))) {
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
            if self.applied.iter().any(|ty| matches!(ty, Applied::Deque(_))) {
                out.push_str(include_str!("../deque.luau"));
            }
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
        let mutation_offset = out.len();
        out.push_str(if part.is_some() {
            "local functions = state.functions\n"
        } else {
            "local functions = {}\n"
        });
        let mut emitter = Emitter {
            applied: &self.applied,
            declarations: &self.declarations,
            float_proofs: release_checks::FloatProofs::for_module(self),
            need_failure_token: has_maps,
            check_sites: report.then(Vec::new),
            ..Default::default()
        };
        let mut decoder_shapes = Vec::new();
        let mut raw_map: Vec<sourcemap::RawEntry> = Vec::new();
        emitter.checked_returns = self.functions.iter().filter(|f| f.checked_return).map(|f| f.name.text.clone()).collect();
        for &idx in &self.order {
            let f = &self.functions[idx];
            if part.is_some_and(|p| f.source.as_ref().is_none_or(|s| s.path != p.source)) {
                continue;
            }
            emitter.proofs = Default::default();
            if report {
                emitter.function.clone_from(&f.name.text);
                emitter.file = f.source.as_ref().map(|s| s.path.clone());
            }
            emitter.source = f.source.as_ref().and_then(|s| self.generated_sources.get(&s.path));
            emitter.checked_caller = f.checked_entry;
            emitter.inout = f
                .params
                .iter()
                .zip(&f.inout)
                .filter(|(_, io)| **io)
                .map(|((n, _), _)| n.text.clone())
                .collect();
            emitter.mutable.clone_from(&emitter.inout);
            let params = f
                .params
                .iter()
                .map(|(n, t)| {
                    let t = t.annotation(&self.applied);
                    if emitter.inout.contains(&n.text) {
                        format!("v_{}: {{get: () -> {t}, set: ({t}) -> ()}}", n.text)
                    } else {
                        format!("v_{}: {t}", n.text)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let mut guards = if f.guard_arguments {
                emitter.entry_guards(f)
            } else {
                String::new()
            };
            if f.effects.invocation.contains(&Effect::Awaits) && part.is_some() {
                guards.push_str("    assert(state.realm.inShutdownHandler(), 'E0222: awaits requires a BindToClose handler')\n");
            }
            if f.checked_entry {
                for pre in &f.requires {
                    writeln!(
                        guards,
                        "    assert({}, \"R0003: precondition false at {}\")",
                        emitter.expr(pre),
                        emitter.location(pre.span.start)
                    )
                    .unwrap();
                }
            }
            emitter.proofs = release_checks::Proofs::for_body(f);
            emitter.stmt_marks = collect_map.then(Vec::new);
            let mut body = if f.native {
                let record_decoder = if !f.native_client && matches!(f.result, Type::Nominal(_)) {
                    Some(decoder::emit_type(f.result, None, self, &mut emitter, &mut decoder_shapes, &mut out))
                } else {
                    None
                };
                native::body(f, &self.applied, emitter.guard(f.result, "value"), record_decoder,
                    native_module.is_some_and(|n| n.host_library.is_some()))
            } else { emitter.block(&f.body, "    ") };
            let fn_marks = emitter.stmt_marks.take().unwrap_or_default();
            let mut body_prefix_len = 0usize;
            if !f.native && f.result == Type::Unit && f.body.value.is_none() {
                body.push_str("    return true\n");
            }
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
            if let Some((n,Type::Owner(_))) = f.params.first().filter(|_|!f.native) {
                let pre = format!("    return v_{}.withOwner(function()\n", n.text);
                body_prefix_len += pre.len();
                body = format!("{pre}{body}    end)\n");
            }
            if f.propagates {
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
            if let Some((doc, bounds)) = &f.config {
                writeln!(out, "-- {} (range {bounds:?})", strings::luau_contents(doc)).unwrap();
            }
            let fn_start = out.len();
            let fn_header = format!(
                "function functions.f_{}{}({params}): {}\n",
                f.name.text,
                if f.generic { "<P>" } else { "" },
                result
            );
            out.push_str(&fn_header);
            out.push_str(&guards);
            let body_start = out.len() + body_prefix_len;
            out.push_str(&body);
            out.push_str("end\n");
            let fn_end = out.len();
            if collect_map {
                let (file, pr_line, pr_col) = sourcemap::resolve_location(&f.source, f.name.span);
                raw_map.push(sourcemap::RawEntry {
                    start_byte: fn_start,
                    end_byte: fn_end,
                    file,
                    pr_line,
                    pr_col,
                    symbol: f.name.text.clone(),
                });
                for (rel_start, rel_end, span) in fn_marks {
                    let (file, pr_line, pr_col) = sourcemap::resolve_location(&f.source, span);
                    raw_map.push(sourcemap::RawEntry {
                        start_byte: body_start + rel_start,
                        end_byte: body_start + rel_end,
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
                    writeln!(
                        wrapper,
                        "    local contract_old_{index} = {}",
                        emitter.raw(place)
                    )
                    .unwrap();
                    let ty = f.params.iter().find(|(n, _)| n.text == place.root.text)
                        .and_then(|(_, t)| match t {
                            Type::Nominal(id) => match &self.declarations[*id].shape {
                                Shape::Record(fields) => fields.iter().find(|(n, _)| n.text == place.fields[0].text).map(|(_, t)| *t),
                                _ => None,
                            },
                            _ => None,
                        });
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
                    writeln!(
                        wrapper,
                        "    assert({}, \"R0006: postcondition false at {}\")",
                        emitter.expr(post),
                        emitter.location(post.span.start)
                    )
                    .unwrap();
                }
                writeln!(out,"function functions.post_{}({params}): {result}\n{wrapper}    return v_result\nend",f.name.text).unwrap();
            }
        }
        emitter.proofs = Default::default();
        emitter.checked_caller = false;
        emitter.inout.clear();
        if let Some(init) = part.and_then(|part| self.initializers.get(&part.source)) {
            writeln!(out, "functions.f_{init}(state.realm.app)").unwrap();
        }
        let task_entry = self.has_scopes && !matches!(target, Target::Module);
        if task_entry {
            out.push_str("task_runtime.entry(function()\n");
        }
        match target {
            Target::Module if part.is_some_and(|p| !p.root) => out.push_str("end\n"),
            Target::Module => {
                if let Some(binding) = &self.store_binding { out.push_str(binding); }
                if part.is_some() {
                    if let Some(binding) = &self.marketplace_binding { out.push_str(binding); }
                    serve::emit(self, &mut out);
                }
                if part.is_some()
                    && self
                        .functions
                        .iter()
                        .any(|f| f.public && f.name.text == "start")
                {
                    out.push_str("functions.f_start()\n");
                }
                let decoders = decoder::emit_exports(self, &mut emitter, &mut decoder_shapes, &mut out);
                let materialized_exports = factory::emit(self, &mut out);
                out.push_str("return {\n");
                for constant in self.constants.iter().filter(|c| c.public) {
                    constant.emit_export(&mut out);
                }
                out.push_str(&decoders);
                out.push_str(&materialized_exports);
                if self.store_binding.is_some() {
                    out.push_str("    [\"$store\"] = bind_store,\n    [\"$robloxStore\"] = bind_roblox_store,\n");
                }
                if emit_remotes { out.push_str("    [\"$remotes\"] = remote_endpoints,\n"); }
                if part.is_some() {
                    out.push_str("    [\"$realm\"] = state.realm,\n");
                    if native_module.is_some_and(|n| n.host_library.is_none()) {
                        out.push_str("    [\"$nativeHost\"] = native_api.host,\n");
                    }
                }
                if emitter.profile_runtime && part.is_none() {
                    out.push_str("    [\"$profileEvents\"] = profile_events,\n    [\"$profileCalls\"] = profile_calls,\n");
                }
                if self.has_ui && part.is_none() { out.push_str("    [\"$uiHost\"] = ui_host,\n"); }
                if self.has_analytics && part.is_none() {
                    out.push_str("    [\"$analyticsEvents\"] = engine.analyticsEvents,\n");
                }
                if client_catalog {
                    native::client::emit_host_import(self, &mut out);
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
                        writeln!(
                            out,
                            "    [\"{}\"] = functions.f_{},",
                            f.name.text, f.name.text
                        )
                        .unwrap();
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
                        let (file, pr_line, pr_col) = sourcemap::resolve_location(&t.source, t.name.span);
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
                                let (file, pr_line, pr_col) = sourcemap::resolve_location(&t.source, span);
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
                let args = args
                    .iter()
                    .zip(&f.inout).zip(&f.params).map(|((v, io), (_, t))| {
                        let literal = v.luau_literal(&self.applied);
                        if !io { return literal; }
                        let ty = t.luau();
                        format!("(function() local value: {ty} = {literal}; return {{get = function() return value end, set = function(x: {ty}) value = x end}} end)()")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                if f.effects.invocation.contains(&Effect::Fails) {
                    writeln!(out, "local ok, payload = functions.f_{name}({args})").unwrap();
                    out.push_str("assert(ok, 'R0004: operation failed')\n");
                    writeln!(
                        out,
                        "local result = payload :: {}",
                        f.result.annotation(&self.applied)
                    )
                    .unwrap();
                } else {
                    writeln!(
                        out,
                        "local result: {} = functions.f_{name}({args})",
                        f.result.annotation(&self.applied)
                    )
                    .unwrap();
                }
                match f.result {
                    Type::Int | Type::U32 | Type::I32 => out.push_str(
                        "print(if result == 0 then \"0\" else string.format(\"%.0f\", result))\n",
                    ),
                    Type::Number | Type::Measured(_) | Type::Refined(_) => out.push_str("print(string.format(\"%.17g\", result))\n"),
                    Type::Applied(_) | Type::Nominal(_) => {
                        out.push_str(&self.display_result(f.result));
                    }
                    Type::Param => unreachable!(),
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
        if bind_root { out.push_str("end, abortStartup, task_runtime)\nend)\n"); }
        let pre_insert_len = out.len();
        if emitter.snapshots {
            out.insert_str(mutation_offset, include_str!("../snapshot.luau"));
        }
        if emitter.mutation_runtime {
            out.insert_str(mutation_offset, include_str!("../mutation.luau"));
        }
        if emitter.need_signal {
            out.insert_str(mutation_offset, include_str!("../signals.luau"));
        }
        let (valid_array_luau, array_snapshot_luau) = include_str!("../array.luau")
            .split_once("-- Snapshot")
            .unwrap();
        let (array_ops_luau, array_at_luau) = include_str!("../array_ops.luau")
            .split_once("-- ArrayAt\n")
            .unwrap();
        if emitter.need_array_at {
            out.insert_str(mutation_offset, array_at_luau);
        }
        if out.contains("callable_body(") {
            out.insert_str(mutation_offset, &format!("{}\n", include_str!("../callable.luau")));
        }
        if emitter.need_array_ops {
            out.insert_str(mutation_offset, array_ops_luau);
        }
        if emitter.need_json_codec {
            let seal_arg = if has_seal { "seal" } else { "nil" };
            let map_sizes_arg = if has_maps { "map_sizes" } else { "nil" };
            let present_none_arg = if has_maps { "present_none" } else { "nil" };
            let json_luau = format!(
                "{}local json_codec = newJsonCodec({seal_arg}, {map_sizes_arg}, {present_none_arg})\n",
                include_str!("../json_codec.luau")
            );
            out.insert_str(mutation_offset, &json_luau);
        }
        if emitter.need_array_snapshot {
            out.insert_str(mutation_offset, &format!("-- Snapshot{array_snapshot_luau}"));
        }
        if emitter.need_valid_array {
            out.insert_str(mutation_offset, valid_array_luau);
        }
        if emitter.need_same_value {
            let (_, same_value_luau) = include_str!("../nominal.luau")
                .split_once("\nlocal function same_value")
                .unwrap();
            out.insert_str(mutation_offset, &format!("local function same_value{same_value_luau}"));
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
            out.insert_str(header_len, include_str!("../roblox_props.luau"));
        }
        if emitter.string_runtime { out.insert_str(header_len, include_str!("../string_ops.luau")); }
        if emitter.byte_runtime { out.insert_str(header_len, include_str!("../byte_ops.luau")); }
        if emitter.loop_runtime { out.insert_str(header_len, include_str!("../finite_iteration.luau")); }
        let need_failure = emitter.need_failure_token
            || emitter.need_succeed
            || emitter.need_propagate
            || emitter.need_attempt;
        let control = emitter.loop_runtime || need_failure || self.functions.iter().any(|f| f.propagates);
        let task_host = self.has_scopes || self.has_engine;
        out.insert_str(header_len, &emitter.runtime());
        out.insert_str(header_len, &profile::runtime(part.is_some(), task_host, emitter.profile_runtime, control));
        if self.has_asset_types { out.insert_str(header_len, &self.assets.luau()); }
        let map = if collect_map {
            let shift = out.len() - pre_insert_len;
            sourcemap::SourceMap::from_raw(&out, shift, raw_map)
        } else {
            sourcemap::SourceMap::default()
        };
        Ok((out, emitter.copies, emitter.check_sites.unwrap_or_default(), map))
    }
}
