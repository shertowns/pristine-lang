use super::*;
mod realm;
mod decoder;
mod factory;
mod iteration;
mod profile;
use std::collections::HashSet;
use std::fmt::Write;

pub enum Target<'a> {
    Module,
    Tests,
    SeededTests(u64),
    Call(&'a str, &'a [Value]),
}
pub use Target as EmitTarget;

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockMode {
    Ordinary,
    Task,
    NativeLoop,
}

#[derive(Default)]
struct Emitter<'a> {
    applied: &'a [Applied],
    helpers: HashSet<String>,
    failure_runtime: bool,
    profile_runtime: bool,
    finite_loop: Option<bool>,
    loop_runtime: bool,
    string_runtime: bool,
    byte_runtime: bool,
    source: Option<&'a project::GeneratedSource>,
    checked_caller: bool,
    checked_returns: HashSet<String>,
    inout: HashSet<String>,
    mutable: HashSet<String>,
    mutation_runtime: bool,
    snapshots: bool,
    copies: Vec<String>,
    proofs: release_checks::Proofs,
    float_proofs: release_checks::FloatProofs,
    check_sites: Option<Vec<release_checks::CheckSite>>,
    function: String,
    file: Option<std::path::PathBuf>,
}

fn composite_set(shape: &Applied) -> Option<Type> {
    match shape {
        Applied::Set(t @ (Type::Applied(_) | Type::Nominal(_))) => Some(*t),
        _ => None,
    }
}

fn applied_id(e: &Expr) -> usize {
    let Some(Type::Applied(id)) = e.ty else { unreachable!() };
    id + 1
}
impl Emitter<'_> {
    fn root(&self, n: &Name) -> String {
        if let Some(index) = n.text.strip_prefix("$old") { return format!("contract_old_{index}"); }
        if self.inout.contains(&n.text) {
            format!("v_{}.get()", n.text)
        } else {
            format!("v_{}", n.text)
        }
    }
    fn raw(&self, place: &Place) -> String {
        let mut v = self.root(&place.root);
        for f in &place.fields {
            write!(v, ".f_{}", f.text).unwrap();
        }
        v
    }
    fn store(&mut self, place: &Place, value: &str) -> String {
        let n = &place.root;
        let mut rhs = value.to_owned();
        if !place.fields.is_empty() {
            self.mutation_runtime = true;
            let path_name = place.fields.iter().fold(n.text.clone(), |mut name, f| {
                name.push('.');
                name.push_str(&f.text);
                name
            });
            self.copies.push(format!(
                "{} {path_name}: write in place if unique, clone frozen records along field path",
                self.location(n.span.start)
            ));
            let path = place
                .fields
                .iter()
                .map(|f| format!("'f_{}'", f.text))
                .collect::<Vec<_>>()
                .join(", ");
            rhs = format!("write_path({}, {{{path}}}, {rhs})", self.root(n));
        }
        if self.inout.contains(&n.text) {
            format!("v_{}.set({rhs})", n.text)
        } else {
            format!("v_{} = {rhs}", n.text)
        }
    }
    fn some(&self, ty: Type, payload: String) -> String {
        let Type::Applied(id) = ty else {
            unreachable!()
        };
        if self.applied[id].boxed(self.applied) {
            format!("seal(-{}, {{p_0 = {payload}}})", id + 1)
        } else {
            payload
        }
    }

    fn location(&self, byte: usize) -> String {
        self.source.map(|s| s.location(byte)).unwrap_or_else(|| format!("byte {byte}"))
    }

    fn runtime(&mut self) -> String {
        let failure = if self.failure_runtime {
            include_str!("failure.luau")
        } else {
            ""
        };
        if self.helpers.is_empty() {
            return failure.into();
        }
        // Helpers are in dependency order so a single reverse pass closes the
        // set of required definitions, including constants and local functions.
        let (source, _) = numeric::LUAU.split_once("--@end").unwrap();
        let mut selected = Vec::new();
        for section in source
            .split("--@helper ")
            .skip(1)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let (header, body) = section.split_once('\n').unwrap();
            let mut names = header.split_whitespace();
            if self.helpers.contains(names.next().unwrap()) {
                self.helpers.extend(names.map(str::to_owned));
                selected.push(body);
            }
        }
        let mut out = String::from("local numeric = {}\n");
        for body in selected.into_iter().rev() {
            out.push_str(body);
        }
        out.push_str(failure);
        out
    }

    fn word_result(&mut self, ty: Type, bits: String) -> String {
        if ty == Type::I32 {
            self.helpers.insert("signed".into());
            format!("signed({bits})")
        } else {
            bits
        }
    }

    fn arithmetic(&mut self, ty: Type, op: &'static str, a: &str, b: &str, e: &Expr) -> String {
        let at = e.span.start;
        if ty == Type::Int {
            let proof = self.proofs.get(e);
            if let Some(sites) = &mut self.check_sites {
                sites.push(release_checks::CheckSite {
                    file: self.file.clone(),
                    function: self.function.clone(),
                    span: e.span,
                    operation: match e.kind {
                        ExprKind::Neg(_) => "neg",
                        _ => op,
                    },
                    status: if proof.is_some() { "elided" } else { "retained" },
                    proof: proof.cloned(),
                    float_proof: None,
                });
            }
            if proof.is_some() {
                let symbol = match op {
                    "add" => "+",
                    "sub" => "-",
                    _ => unreachable!(),
                };
                return format!("({a} {symbol} {b})");
            }
        }
        if ty.dimension().is_some() {
            let proof = self.float_proofs.get(e);
            let (operation, symbol) = match op {
                "add" => ("number_add", "+"),
                "sub" => ("number_sub", "-"),
                "mul" => ("number_mul", "*"),
                "div" => ("number_div", "/"),
                _ => unreachable!(),
            };
            if let Some(sites) = &mut self.check_sites {
                sites.push(release_checks::CheckSite {
                    file: self.file.clone(),
                    function: self.function.clone(),
                    span: e.span,
                    operation,
                    status: if proof.is_some() { "elided" } else { "retained" },
                    proof: None,
                    float_proof: proof,
                });
            }
            if proof.is_some() {
                return format!("({a} {symbol} {b})");
            }
        }
        let prefix = match ty {
            Type::Int => "int",
            Type::Number | Type::Measured(_) | Type::Refined(_) => "number",
            Type::U32 => "u32",
            Type::I32 => "i32",
            Type::Spatial(_) | Type::Ui(_) | Type::Realm(_) | Type::Owner(_) | Type::Engine(_)
            | Type::Unit
            | Type::Asset(_) | Type::String | Type::Bytes
            | Type::Param
            | Type::Bool
            | Type::Nominal(_)
            | Type::Applied(_) => {
                unreachable!()
            }
        };
        let name = format!("{prefix}_{op}");
        self.helpers.insert(name.clone());
        let call = format!("numeric.{name}({a}, {b})");
        match ty {
            Type::Int | Type::Number | Type::Measured(_) | Type::Refined(_) => {
                let message = if ty == Type::Int {
                    "integer overflow"
                } else {
                    "non-finite numeric result"
                };
                format!(
                    "(assert({call}, \"R0001: {message} at {}\"))",
                    self.location(at)
                )
            }
            _ => call,
        }
    }

    fn checked_callable(&mut self, value: &Expr) -> String {
        let Some(Type::Applied(id)) = value.ty else {
            unreachable!()
        };
        format!("callable_body({}, -{})", self.expr(value), id + 1)
    }
    fn guard(&mut self, ty: Type, v: &str) -> String {
        match ty {
            Type::Owner(kind) => format!("task_state.valid({v}, {})",kind.abi_tag()),
            Type::Realm(RealmType::Spawner(mask)) => format!("task_state.valid({v}, 'spawner:{mask}')"),
            Type::Realm(RealmType::AppScope) => format!("(realm_host ~= nil and {v} == realm_host.app)"),
            Type::Ui(kind) => format!("ui_runtime.valid({v}, '{kind:?}')"),
            Type::Realm(_) => "false".into(),
            Type::Spatial(k) => format!("engine.spatial.valid({v}, '{}')", k.name()),
            Type::Engine(class) => format!("engine.valid({v}, '{}')", class.name()),
            Type::Unit => format!("{v} == true"),
            Type::Param => "true".into(),
            Type::Applied(id) => match self.applied[id] {
                Applied::Completion(item) => {
                    let native = if item == Type::Unit { format!(" or (nominal_types[{v}] == nil and ((realm_host ~= nil and realm_host.isCompletion({v})) or (task_state.valid ~= nil and task_state.valid({v}, 'completion'))))") } else { String::new() };
                    format!("(nominal_types[{v}] == -{}{native})", id + 1)
                }
                Applied::Admission(_) | Applied::Outcome(_) => "false".into(),
                Applied::Endpoint(..) => format!("nominal_types[{v}] == -{}",id+1),
                Applied::Callable(_) => format!("callable_body({v}, -{}) ~= nil", id + 1),
                Applied::Array(t) => format!(
                    "valid_array({v}, function(item: any): boolean return {} end)",
                    self.guard(t, "item")
                ),
                Applied::Option(inner) if !self.applied[id].boxed(self.applied) => {
                    format!("({v} == nil or ({}))", self.guard(inner, v))
                }
                Applied::Option(_) => format!(
                    "({v} == nil or (type({v}) == 'table' and nominal_types[{v}] == -{}))",
                    id + 1
                ),
                Applied::Deque(_) | Applied::Atom(_) | Applied::Set(_) | Applied::Map(..) | Applied::Tuple(_) | Applied::Result(_, _) => {
                    format!("type({v}) == 'table' and nominal_types[{v}] == -{}", id + 1)
                }
            },
            Type::Nominal(id) => format!("type({v}) == 'table' and nominal_types[{v}] == {id}"),
            Type::Asset(k) => format!("valid{}({v})", k.name()),
            Type::Bytes => format!("type({v}) == 'string'"),
            Type::String => format!("type({v}) == 'string' and utf8.len({v}) ~= nil"),
            Type::Bool => format!("type({v}) == 'boolean'"),
            Type::Refined(bounds) => format!(
                "type({v}) == 'number' and {v} >= {:e} and {v} <= {:e}", bounds.lower(), bounds.upper()
            ),
            Type::Number | Type::Measured(_) => {
                self.helpers.insert("finite".into());
                format!("type({v}) == 'number' and numeric.finite({v}) ~= nil")
            }
            ty => {
                let (lo, hi) = match ty {
                    Type::Int => (-MAX_INT, MAX_INT),
                    Type::I32 => (i32::MIN.into(), i32::MAX.into()),
                    Type::U32 => (0, u32::MAX.into()),
                    _ => unreachable!(),
                };
                format!("type({v}) == 'number' and {v} >= {lo} and {v} <= {hi} and {v} == math.floor({v})")
            }
        }
    }
    fn array_levels(&self, mut ty: Type) -> usize {
        let mut levels = 0;
        while let Some(Applied::Array(item)) = Applied::of(ty, self.applied) {
            levels += 1;
            ty = item;
        }
        levels
    }

    fn entry_guards(&mut self, f: &Function) -> String {
        let mut out = String::new();
        for (p, ty) in &f.params {
            let v = if self.inout.contains(&p.text) {
                writeln!(out, "    assert(type(v_{n}) == 'table' and type(v_{n}.get) == 'function' and type(v_{n}.set) == 'function', 'E0301: invalid inout argument {n}')", n=p.text).unwrap();
                writeln!(out, "    local guard_{} = {}", p.text, self.root(p)).unwrap();
                format!("guard_{}", p.text)
            } else {
                format!("v_{}", p.text)
            };
            let condition = if matches!(ty, Type::Number | Type::Measured(_)) {
                // The operand is a local, including the saved value of an inout
                // argument. These comparisons reject both infinities and NaN.
                format!("type({v}) == 'number' and {v} > -math.huge and {v} < math.huge")
            } else if let Some(bound) = f.bound.filter(|_| *ty == Type::Param) {
                self.guard(bound, &v)
            } else if *ty == Type::Param && f.dense {
                format!("{v} ~= nil")
            } else {
                self.guard(*ty, &v)
            };
            if ty.dimension().is_some() {
                writeln!(out, "    if not ({condition}) then error('E0301: invalid argument {}') end", p.text).unwrap();
            } else {
                writeln!(out, "    assert({condition}, 'E0301: invalid argument {}')", p.text).unwrap();
            }
            if matches!(ty, Type::Int | Type::I32 | Type::U32)
                || matches!(
                    Applied::of(*ty, self.applied),
                    Some(Applied::Option(Type::Int | Type::I32 | Type::U32))
                )
            {
                writeln!(out, "    if {v} == 0 then {v} = 0 end").unwrap();
            }
            // Own external array values before calling game code, even when
            // this entry only packs the array in a nominal record for later.
            let (item, optional) = match Applied::of(*ty, self.applied) {
                Some(Applied::Option(inner)) => (inner, true),
                _ => (*ty, false),
            };
            let levels = self.array_levels(item);
            if levels != 0 {
                self.copies.push(format!("{} {}: snapshot mutable native arrays on entry",self.location(p.span.start),p.text));
                if optional {
                    writeln!(out,"    if {v} ~= nil then {v} = array_snapshot({v}, {levels}) end").unwrap();
                } else {
                    writeln!(out,"    {v} = array_snapshot({v}, {levels})").unwrap();
                }
            }
            if self.inout.contains(&p.text) {
                let n = &p.text;
                let annotation = ty.annotation(self.applied);
                // The exclusive loan keeps the validated entry value current until a source write.
                writeln!(out, "    local set_{n} = v_{n}.set").unwrap();
                writeln!(out, "    v_{n} = {{get = function(): {annotation} return {v} end, set = function(value: {annotation}) {v} = value; set_{n}(value) end}}").unwrap();
                self.copies.push(format!(
                    "{} {n}: validated public inout cell, immediate write-back",
                    self.location(p.span.start)
                ));
            }
        }
        out
    }

    fn block(&mut self, b: &Block, indent: &str) -> String {
        self.scoped_block(b, indent, BlockMode::Ordinary)
    }

    fn work(&mut self, task: &Block, moved: &[Name], indent: &str) -> String {
        let mut body = self.scoped_block(task, &format!("{indent}    "), BlockMode::Task);
        if task.value.is_none() {
            writeln!(body, "{indent}    return true").unwrap();
        }
        if moved.is_empty() {
            return format!("{{run = function(task_ctx: any)\n{body}{indent}end, drop = function() end}}");
        }
        let names: Vec<_> = moved.iter().map(|n| format!("v_{}", n.text)).collect();
        let mut bindings = String::new();
        for (i, name) in names.iter().enumerate() {
            writeln!(bindings, "{indent}    local {name}: any = moved[{}]", i + 1).unwrap();
        }
        format!("task_state.captureWork({{{}}}, function(task_ctx: any, moved: {{any}})\n{bindings}{body}{indent}end)", names.join(", "))
    }

    fn scoped_block(&mut self, b: &Block, indent: &str, mode: BlockMode) -> String {
        let mut out = String::new();
        let mut owners = Vec::new();
        for s in &b.statements {
            match s {
                Statement::Channel(tx, rx, item, one) => {
                    let prefix = if b.value.is_some() { "return " } else { "" };
                    writeln!(out,"{indent}{prefix}task_state.withChannel({one}, function(v_{}: any, v_{}: any)",tx.text,rx.text).unwrap();
                    owners.push(None);
                    for (n, kind) in [(tx, channels::Kind::Sender), (rx, channels::Kind::Receiver)]
                    {
                        let id = self
                            .applied
                            .iter()
                            .position(|a| *a == Applied::Endpoint(kind, *item, *one))
                            .unwrap();
                        writeln!(
                            out,
                            "{indent}v_{}.stamp(function(handle: any) seal(-{}, handle) end)",
                            n.text,
                            id + 1
                        )
                        .unwrap();
                    }
                }
                Statement::UnpackRecord(_, fields, source) => {
                    for (field, binding) in fields {
                        writeln!(
                            out,
                            "{indent}local v_{} = task_state.recordFields(v_{}).f_{}",
                            binding.text, source.text, field.text
                        )
                        .unwrap();
                    }
                }
                Statement::ForOwnerMap(key, item, map, body) => {
                    writeln!(
                        out,
                        "{indent}task_state.withPayload(v_{}.drain(), function(queue: any)",
                        map.text
                    )
                    .unwrap();
                    writeln!(out, "{indent}for index = 1, queue.n do").unwrap();
                    if let Some(key) = key {
                        writeln!(out, "{indent}local v_{} = queue.keys[index]", key.text).unwrap();
                    }
                    writeln!(out, "{indent}local v_{} = queue[index]", item.text).unwrap();
                    // A unit-valued tail belongs to the iteration, not the loop closure.
                    writeln!(out, "{indent}local function iteration()").unwrap();
                    out.push_str(&self.block(body, &format!("{indent}    ")));
                    writeln!(
                        out,
                        "{indent}end\n{indent}iteration()\n{indent}end\n{indent}end)"
                    )
                    .unwrap();
                }
                Statement::DrainOwnerMap(n, src) => {
                    let prefix = if b.value.is_some() { "return " } else { "" };
                    writeln!(
                        out,
                        "{indent}{prefix}task_state.withPayload(v_{}.drain(), function(v_{}: any)",
                        src.text, n.text
                    )
                    .unwrap();
                    owners.push(None);
                }
                Statement::MoveEndpoint(n, src) => {
                    let prefix = if b.value.is_some() { "return " } else { "" };
                    writeln!(
                        out,
                        "{indent}{prefix}task_state.withEndpoint(v_{}, function(v_{}: any)",
                        src.text, n.text
                    )
                    .unwrap();
                    owners.push(None);
                }
                Statement::SenderCopy(n, src) => {
                    writeln!(out, "{indent}local v_{} = v_{}", n.text, src.text).unwrap()
                }
                Statement::PayloadLet(n, e) => {
                    let prefix = if b.value.is_some() { "return " } else { "" };
                    writeln!(
                        out,
                        "{indent}{prefix}task_state.withPayload({}, function(v_{}: any)",
                        self.expr(e),
                        n.text
                    )
                    .unwrap();
                    owners.push(None);
                }
                Statement::FinishQueue(n, src, resource) => {
                    if *resource {
                        let prefix = if b.value.is_some() { "return " } else { "" };
                        writeln!(out,"{indent}{prefix}task_state.withPayload(v_{}.finish(), function(v_{}: any)",src.text,n.text).unwrap();
                        owners.push(None);
                    } else {
                        writeln!(out, "{indent}local v_{} = v_{}.finish()", n.text, src.text)
                            .unwrap();
                    }
                }
                Statement::ForMap(key, item, source, body) => {
                    let source = self.expr(source);
                    writeln!(out, "{indent}for v_{}, stored in {source} do", key.text).unwrap();
                    writeln!(out, "{indent}    local v_{} = if stored == present_none then nil else stored", item.text).unwrap();
                    out.push_str(&self.iteration(body, indent));
                }
                Statement::ForArray(n, source, body) => {
                    let levels = self.array_levels(source.ty.unwrap());
                    self.copies.push(format!("{}: snapshot mutable native arrays before iteration",self.location(source.span.start)));
                    let source = self.expr(source);
                    writeln!(out, "{indent}for _, v_{} in array_snapshot({source}, {levels}) do", n.text).unwrap();
                    out.push_str(&self.iteration(body, indent));
                }
                Statement::ForRange(n, first, end, body) => {
                    let first = self.expr(first);
                    let end = self.expr(end);
                    writeln!(out, "{indent}for v_{} = {first}, ({end}) - 1 do", n.text).unwrap();
                    out.push_str(&self.iteration(body, indent));
                }
                Statement::ForReceiver(n, src, body) => {
                    writeln!(out, "{indent}task_state.forReceiver(v_{}, function(v_{}: any)", src.text, n.text).unwrap();
                    let parent = self.finite_loop.take();
                    out.push_str(&self.block(body, &format!("{indent}    ")));
                    self.finite_loop = parent;
                    if body.value.is_none() {
                        writeln!(out, "{indent}    return true").unwrap();
                    }
                    writeln!(out, "{indent}end)").unwrap();
                }
                Statement::ForDrained(n, src, body) => {
                    writeln!(out, "{indent}for index = 1, v_{}.n do", src.text).unwrap();
                    writeln!(
                        out,
                        "{indent}    local v_{} = v_{}[index]",
                        n.text, src.text
                    )
                    .unwrap();
                    out.push_str(&self.block(body, &format!("{indent}    ")));
                    writeln!(out, "{indent}    v_{}[index] = nil", src.text).unwrap();
                    writeln!(out, "{indent}end").unwrap();
                }
                Statement::MoveOwner(new, old) => {writeln!(out, "{indent}local v_{} = v_{}",new.text,old.text).unwrap();}
                Statement::Own(parent, child) => {writeln!(out,"{indent}{}.own(v_{}.take())",self.root(parent),child.text).unwrap();}
                Statement::PassOwner(op,n) => {
                    if op.text == "dispose" {writeln!(out,"{indent}v_{}.close()", n.text).unwrap();}
                    else {writeln!(out,"{indent}functions.f_{}(v_{})", op.text,n.text).unwrap();}
                }
                Statement::OpenScope(n, kind, cleanup) => {
                    let mut captures = Vec::new();
                    if let Some((_, args)) = cleanup {
                        for (index, arg) in args.iter().enumerate() {
                            let capture = format!("cleanup_field_{index}");
                            writeln!(out, "{indent}local {capture} = {}", self.expr(arg)).unwrap();
                            captures.push(capture);
                        }
                    }
                    let prefix = if b.value.is_some() { "return " } else { "" };
                    writeln!(
                        out,
                        "{indent}{prefix}task_state.owned(function(v_{}: any){}",
                        n.text, if b.value.is_none() { ": ()" } else { "" }
                    )
                    .unwrap();
                    if let Some((op, _)) = cleanup {
                        writeln!(out, "{indent}v_{}.token('{}', function() functions.f_{}({}) end)", n.text, op.text, op.text, captures.join(", ")).unwrap();
                    }
                    owners.push(Some(kind.abi_tag()));
                }
                Statement::Group { race, arms, bindings, .. } => {
                    let works = arms.iter().map(|(body,moved)| self.work(body,moved,indent)).collect::<Vec<_>>().join(", ");
                    let prefix = if b.value.is_some() { "return " } else { "" };
                    writeln!(out,"{indent}{prefix}task_state.withPayload(task_state.group({race}, {{{works}}}), function(results: any)").unwrap();
                    for (i, n) in bindings.iter().enumerate() {
                        writeln!(out,"{indent}local v_{}: any = results[{}]",n.text,i+1).unwrap();
                    }
                    owners.push(None);
                }
                Statement::Branch(n, task, moved) | Statement::Spawn(n, task, moved) => {
                    let work = self.work(task,moved,indent);
                    writeln!(out, "{indent}v_{}.spawn({work}, \"R0002: TaskScope sealed at {}\")", n.text, self.location(n.span.start)).unwrap();
                }
                Statement::Drain(n, cancel) => {
                    writeln!(
                        out,
                        "{indent}v_{}.{}()",
                        n.text,
                        if *cancel { "close" } else { "join" }
                    )
                    .unwrap();
                }
                Statement::LexicalDeinit(_, cleanup) => {
                    let prefix = if b.value.is_some() { "return " } else { "" };
                    let body = self.block(cleanup, &format!("{indent}    "));
                    writeln!(out, "{indent}{prefix}task_state.owned(function(guard: any)").unwrap();
                    writeln!(out, "{indent}guard.own(function()\n{body}{indent}end)").unwrap();
                    owners.push(Some("-1".into()));
                }
                Statement::Defer(_, cleanup) => {
                    let body = self.block(cleanup, &format!("{indent}    "));
                    writeln!(out, "{indent}task_ctx.defer(function()\n{body}{indent}end)").unwrap();
                }
                Statement::Let(n, _, e) if e.ty == Some(Type::Owner(OwnerKind::Connection)) => {
                    let prefix = if b.value.is_some() { "return " } else { "" };
                    writeln!(out,"{indent}{prefix}task_state.withPayload({}, function(v_{}: any)",self.expr(e),n.text).unwrap();
                    owners.push(None);
                }
                Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                    let value = if matches!(s, Statement::Var(..)) {
                        self.mutable.insert(n.text.clone());
                        self.owned_expr(e)
                    } else {
                        self.expr(e)
                    };
                    writeln!(
                        out,
                        "{indent}local v_{}: {} = {value}",
                        n.text,
                        e.ty.unwrap().annotation(self.applied)
                    )
                    .unwrap();
                }
                Statement::MapSet(place, key, value, paths) => {
                    let root = self.raw(place);
                    if place.fields.is_empty() && !self.inout.contains(&place.root.text)
                        && matches!(key.ty, Some(Type::String | Type::Bytes))
                    {
                        let key = self.expr(key);
                        let value = self.expr(value);
                        let store = self.store(place, &format!("map_set_local({root}, key, assigned)"));
                        writeln!(out, "{indent}do local key = {key}; local assigned = {value}; {store} end").unwrap();
                        self.copies.push(format!("{} {}: map set clones a published root on first write", self.location(place.root.span.start), place.root.text));
                        continue;
                    }
                    let path = paths.luau(&self.expr(key), key.ty.unwrap());
                    let value = self.expr(value);
                    self.copies.push(format!(
                        "{} {}: map set clones the updated key path",
                        self.location(place.root.span.start), place.root.text
                    ));
                    let store = self.store(place, &format!("map_set({root}, path, assigned)"));
                    writeln!(
                        out,
                        "{indent}do local path = {path}; local assigned = {value}; {store} end"
                    )
                    .unwrap();
                }
                Statement::If(binding, c, a, b) => {
                    self.write_if(&mut out, indent, binding.as_ref(), c, a, b, mode);
                }
                Statement::Assign(n, e) => {
                    let rhs = self.owned_expr(e);
                    // Evaluate the value before loading the root: the RHS may replace it.
                    writeln!(
                        out,
                        "{indent}do local assigned = {rhs}; {} end",
                        self.store(n, "assigned")
                    )
                    .unwrap()
                }
                Statement::Discard(e) => {
                    self.discard(&mut out, indent, e, mode);
                }
                Statement::Assert(e) => writeln!(
                    out,
                    "{indent}assert({}, \"R0002: assertion failed at {}\")",
                    self.expr(e),
                    self.location(e.span.start)
                )
                .unwrap(),
            }
        }
        if let Some(e) = &b.value {
            if mode == BlockMode::NativeLoop {
                self.discard(&mut out, indent, e, mode);
            } else {
                writeln!(out, "{indent}return {}", self.expr(e)).unwrap();
            }
        }
        let context = if mode == BlockMode::Task { "task_ctx" } else { "nil" };
        for kind in owners.into_iter().rev() {
            if kind.is_none() && b.value.is_none() {
                writeln!(out, "{indent}return true").unwrap();
            }
            match kind { Some(tag) => writeln!(out,"{indent}end, {context}, {tag})"), None => writeln!(out,"{indent}end)") }.unwrap();
        }
        out
    }

    fn discard(&mut self, out: &mut String, indent: &str, e: &Expr, mode: BlockMode) {
        if mode == BlockMode::NativeLoop {
            match &e.kind {
                ExprKind::LoopExit(stop) => {
                    let keyword = if *stop { "break" } else { "continue" };
                    writeln!(out, "{indent}do {keyword} end").unwrap();
                    return;
                }
                ExprKind::If(c, yes, no) => {
                    self.write_if(out, indent, None, c, yes, no, mode);
                    return;
                }
                ExprKind::IfLet(n, c, yes, no) => {
                    self.write_if(out, indent, Some(n), c, yes, no, mode);
                    return;
                }
                _ => {}
            }
        }
        writeln!(out, "{indent}do local _ = {} end", self.expr(e)).unwrap();
    }

    fn write_if(
        &mut self,
        out: &mut String,
        indent: &str,
        binding: Option<&Name>,
        c: &Expr,
        a: &Block,
        b: &Block,
        mode: BlockMode,
    ) {
        let branch_mode = if mode == BlockMode::NativeLoop {
            mode
        } else {
            BlockMode::Ordinary
        };
        writeln!(out, "{indent}do").unwrap();
        let condition = if binding.is_some() {
            self.failure_runtime = true;
            writeln!(
                out,
                "{indent}    local ok, value = attempt(function() return {} end)",
                self.expr(c)
            )
            .unwrap();
            "ok".to_owned()
        } else {
            self.expr(c)
        };
        writeln!(out, "{indent}    if {condition} then").unwrap();
        if let Some(n) = binding {
            writeln!(
                out,
                "{indent}        local v_{} = value :: {}",
                n.text,
                c.ty.unwrap().annotation(self.applied)
            )
            .unwrap();
        }
        out.push_str(&self.scoped_block(a, &format!("{indent}        "), branch_mode));
        writeln!(out, "{indent}    else").unwrap();
        out.push_str(&self.scoped_block(b, &format!("{indent}        "), branch_mode));
        writeln!(out, "{indent}    end\n{indent}end").unwrap();
    }

    fn iteration(&mut self, body: &Block, indent: &str) -> String {
        let parent = self.finite_loop.replace(false);
        let mode = if iteration::plain_body(body) {
            BlockMode::NativeLoop
        } else {
            BlockMode::Ordinary
        };
        let code = self.scoped_block(body, &format!("{indent}    "), mode);
        let exits = std::mem::replace(&mut self.finite_loop, parent) == Some(true);
        if exits {
            self.loop_runtime = true;
            format!("{indent}    if finite_iteration(function()\n{code}{indent}    end) then break end\n{indent}end\n")
        } else {
            format!("{code}{indent}end\n")
        }
    }

    fn branch(&mut self, b: &Block) -> String {
        let tail = b.value.as_ref().unwrap();
        if b.statements.is_empty() {
            return self.expr(tail);
        }
        format!(
            "(function(): {}\n{}end)()",
            tail.ty.unwrap().annotation(self.applied),
            self.block(b, "    ")
        )
    }
    fn owned_expr(&mut self, e: &Expr) -> String {
        if let ExprKind::Construct(Type::Nominal(id), None, fields, None) = &e.kind {
            self.mutation_runtime = true;
            let fields = fields
                .iter()
                .map(|(f, v)| format!("f_{} = {}", f.as_ref().unwrap().text, self.owned_expr(v)))
                .collect::<Vec<_>>()
                .join(", ");
            return format!("owned({id}, {{{fields}}})");
        }
        self.expr(e)
    }

    fn expr(&mut self, e: &Expr) -> String {
        if let Some(place) = Place::from_expr(e) {
            let raw = self.raw(&place);
            if self.mutable.contains(&place.root.text)
                && matches!(
                    e.ty,
                    Some(Type::Spatial(_) | Type::Param | Type::Nominal(_) | Type::Applied(_))
                )
            {
                if matches!(Applied::of(e.ty.unwrap(), self.applied), Some(Applied::Map(..))) {
                    return format!("(map_snapshot({raw}) :: {})", e.ty.unwrap().annotation(self.applied));
                }
                self.snapshots = true;
                return format!(
                    "(snapshot({raw}) :: {})",
                    e.ty.unwrap().annotation(self.applied)
                );
            }
            return raw;
        }
        match &e.kind {
            ExprKind::ProfileScope(label, body) => {
                self.profile_runtime = true;
                format!("profile_scope({}, function(): {} return {} end)", self.expr(label),
                    body.ty.unwrap().annotation(self.applied), self.expr(body))
            }
            ExprKind::ReleaseRecord(n) => format!(
                "(function() (v_{} :: any).drop(); return true end)()",
                n.text
            ),
            ExprKind::MoveField(n) | ExprKind::MoveRecord(n) => {
                format!("(v_{} :: any).move()", n.text)
            }
            ExprKind::OwnerMapContains(map, key, paths) => format!(
                "v_{}.contains({})",
                map.text,
                paths.luau(&self.expr(key), key.ty.unwrap())
            ),
            ExprKind::OwnerMapNew => "task_state.ownerMap()".into(),
            ExprKind::PackRecord(Type::Nominal(id), fields) => {
                let mut out = String::from("(function(): any local fields: any = {}\n");
                let mut keys = Vec::new();
                for moved in [false, true] {
                    for (n, arg) in fields
                        .iter()
                        .filter(|(_, e)| matches!(e.kind, ExprKind::MoveField(_)) == moved)
                    {
                        writeln!(out, "fields.f_{} = {}", n.text, self.expr(arg)).unwrap();
                        if moved {
                            keys.push(format!("'f_{}'", n.text));
                        }
                    }
                }
                write!(out,"return task_state.record(fields, {{{}}}, function(handle: any) seal({id}, handle) end) end)()",keys.join(", ")).unwrap();
                out
            }
            ExprKind::PackRecord(..) => unreachable!(),
            ExprKind::OwnerMapOp(map, op, key, paths, input, limit) => {
                let raw = self.expr(key);
                let path = paths.luau("raw", key.ty.unwrap());
                let input = input
                    .as_ref()
                    .map_or_else(|| "nil".into(), |e| self.expr(e));
                let limit = limit
                    .as_ref()
                    .map_or_else(|| "nil".into(), |v| self.expr(v));
                let ty = e.ty.unwrap();
                let Type::Applied(id) = ty else {
                    unreachable!()
                };
                let call=format!("(function(raw: {}, limit: number?) return v_{}.edit(raw, {path}, {input}, limit) end)({raw}, {limit})",key.ty.unwrap().luau(),map.text);
                if *op == maps::OwnerOp::TryInsert {
                    format!("(function(): G_{id} local v = {call}; if v then return seal(-{}, {{tag='Err',p_0=v}} :: G_{id}) else return seal(-{}, {{tag='Ok',p_0=true}} :: G_{id}) end end)()",id+1,id+1)
                } else {
                    format!("(function(): {} local v = {call}; if v then return {} end; return nil end)()",ty.annotation(self.applied),self.some(ty,"v".into()))
                }
            }
            ExprKind::TransferredToken(tx, n) => format!("v_{}.transfer(v_{})", tx.text, n.text),
            ExprKind::ClosePayload(n) => format!("v_{}.close()", n.text),
            ExprKind::CheckedPayload(inner) => self.expr(inner),
            ExprKind::ChannelArg(n) => format!("v_{}", n.text),
            ExprKind::ChannelOp(n, op, args) => {
                let name = &n.text;
                let ty = e.ty.unwrap();
                match op {
                    channels::Op::Dispose => format!("v_{name}.dispose()"),
                    channels::Op::Send => {
                        let Type::Applied(id) = ty else {
                            unreachable!()
                        };
                        let payload = self.expr(&args[0]);
                        format!("(function(): G_{id} local ok, value = v_{name}.send({payload}); if ok then return seal(-{}, {{tag = 'Ok', p_0 = true}} :: G_{id}) else return seal(-{}, {{tag = 'Err', p_0 = value}} :: G_{id}) end end)()",id+1,id+1)
                    }
                    channels::Op::Finish | channels::Op::Receive => {
                        let read = if *op == channels::Op::Finish {
                            format!("local box = v_{name}.finish(); local present, value = box.present, box.value")
                        } else {
                            format!("local present, value = v_{name}.receive()")
                        };
                        let some = self.some(ty, "value".into());
                        format!("(function(): {} {read}; if present then return {some} end; return nil end)()",ty.annotation(self.applied))
                    }
                }
            }
            ExprKind::RemoteEvent(name, _, op, args) => {
                let endpoint = format!("wire_transport[{:?}]", name.text);
                if *op == remote::Op::SendTo {
                    format!("{endpoint}.sendTo({}, {})", self.expr(&args[0]), self.expr(&args[1]))
                } else {
                    let handler = if matches!(args[0].kind, ExprKind::EventHandler(..)) {self.expr(&args[0])} else {self.checked_callable(&args[0])};
                    format!("task_state.connection(task_state.subscribe({endpoint}.listen, {handler}, nil))")
                }
            }
            ExprKind::RemoteSend(name, _, payload) => format!("wire_senders[{:?}]({})", name.text, self.expr(payload)),
            ExprKind::Sleep(seconds) => format!("task_state.sleep({}, 'R0002: negative sleep at {}')", self.expr(seconds), self.location(e.span.start)),
            ExprKind::LoopExit(stop) if self.finite_loop.is_some() => {
                self.finite_loop = Some(true);
                format!("finite_exit({stop})")
            }
            ExprKind::LoopExit(stop) => format!("task_state.loopExit({stop})"),
            ExprKind::UiBuilder => "ui_runtime.builder".into(),
            ExprKind::Unit => "true".into(),
            ExprKind::FunctionValue(n) => {
                let Type::Applied(id) = e.ty.unwrap() else {
                    unreachable!()
                };
                format!("seal(-{}, {{invoke = functions.f_{}}})", id + 1, n.text)
            }
            ExprKind::Implement(_, base) | ExprKind::Rebind(base) => {
                let Type::Applied(id) = e.ty.unwrap() else {
                    unreachable!()
                };
                format!(
                    "seal(-{}, {{invoke = {}}})",
                    id + 1,
                    self.checked_callable(base)
                )
            }
            ExprKind::InoutTransform(name) => format!("shared.inout_transform(functions.f_{})", name.text),
            ExprKind::Atom(_, value) => format!("shared.atom(-{}, {})", applied_id(e), self.expr(value)),
            ExprKind::EmptyDeque => format!("deque.new(-{})", applied_id(e)),
            ExprKind::EmptySet if composite_set(&self.applied[applied_id(e) - 1]).is_some() =>
                format!("map_new(-{})", applied_id(e)),
            ExprKind::EmptySet => format!("seal(-{}, {{}})", applied_id(e)),
            ExprKind::Transform(param, body) => format!("function(v_{}: any): any return {} end", param.text, self.expr(body)),
            ExprKind::Method(base, op, args) if matches!(Applied::of(base.ty.unwrap(), self.applied), Some(Applied::Deque(_))) => {
                let mut values = std::iter::once(base.as_ref()).chain(args.iter()).map(|x| self.expr(x)).collect::<Vec<_>>();
                if matches!(op.text.as_str(), "get" | "popFront") && self.applied[applied_id(e)-1].boxed(self.applied) {
                    values.push(format!("-{}", applied_id(e)));
                }
                format!("deque.{}({})", op.text, values.join(", "))
            }
            ExprKind::Method(base, op, args) if op.text == "transact" && matches!(Applied::of(base.ty.unwrap(), self.applied), Some(Applied::Atom(_))) => {
                let ExprKind::InoutTransform(name) = &args[0].kind else { unreachable!() };
                let request = args.get(1).map(|arg| format!(", {}", self.expr(arg))).unwrap_or_default();
                format!("shared.transact({}, functions.f_{}{request})", self.expr(base), name.text)
            }
            ExprKind::Method(base, op, args) if matches!(Applied::of(base.ty.unwrap(), self.applied), Some(Applied::Atom(_) | Applied::Set(_))) => {
                let values = std::iter::once(base.as_ref()).chain(args.iter()).map(|x| self.expr(x)).collect::<Vec<_>>().join(", ");
                let runtime = if let Type::Applied(id) = base.ty.unwrap() {
                    if composite_set(&self.applied[id]).is_some() { "value_set" } else { "shared" }
                } else { unreachable!() };
                format!("{runtime}.{}({values})", op.text)
            }
            ExprKind::Method(base, op, args) if matches!(base.ty, Some(Type::Ui(_))) => {
                let mut values = vec![self.expr(base)];
                for arg in args {
                    values.push(if matches!(arg.kind, ExprKind::EventHandler(..)) {
                        self.expr(arg)
                    } else if arg.ty.is_some_and(|ty| matches!(Applied::of(ty, self.applied), Some(Applied::Callable(_)))) {
                        self.checked_callable(arg)
                    } else { self.expr(arg) });
                }
                let call = format!("ui_runtime.{}({})", op.text, values.join(", "));
                if matches!(op.text.as_str(), "mount" | "mount_state") { format!("task_state.connection({call})") } else { call }
            }
            ExprKind::Invoke(base, args) | ExprKind::Method(base, _, args) => {
                let target = self.checked_callable(base);
                let arguments = args
                    .iter()
                    .map(|a| self.expr(a))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "({target}({arguments}) :: {})",
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::Signal(name, op, _, args) => {
                let name = &name.text;
                match op {
                    SignalOp::Connect => format!(
                        "task_state.connection(task_state.subscribe(function(invoke: any) return signal_connect('{name}', invoke) end, {}, {}))",
                        if matches!(args[0].kind, ExprKind::EventHandler(..)) {self.expr(&args[0])} else {self.checked_callable(&args[0])},
                        args.get(1).map(|arg| self.expr(arg)).unwrap_or_else(|| "nil".into())
                    ),
                    SignalOp::Emit => {
                        let mut values = vec![format!("'{name}'")];
                        values.extend(args.iter().map(|a| self.expr(a)));
                        format!("signal_emit({})", values.join(", "))
                    }
                }
            }
            ExprKind::Inout(p) => {
                if p.fields.is_empty() && self.inout.contains(&p.root.text) {
                    return format!("v_{}", p.root.text);
                }
                let ty = e.ty.unwrap().annotation(self.applied);
                let mut get = self.raw(p);
                if matches!(Applied::of(e.ty.unwrap(), self.applied), Some(Applied::Map(..))) {
                    get = format!("map_snapshot({get})");
                }
                let set = self.store(p, "value");
                self.copies.push(format!(
                    "{} {}: inout accessor (immediate write-back)",
                    self.location(e.span.start), p.root.text
                ));
                format!("{{get = function(): {ty} return {get} end, set = function(value: {ty}) {set} end}}")
            }
            ExprKind::ExtractOption(base) => {
                self.failure_runtime = true;
                let Type::Applied(id) = base.ty.unwrap() else {
                    unreachable!()
                };
                let value = self.expr(base);
                if self.applied[id].boxed(self.applied) {
                    format!("succeed({value}).p_0")
                } else {
                    format!("succeed({value})")
                }
            }
            ExprKind::EmptyMap => {
                let Type::Applied(id) = e.ty.unwrap() else {
                    unreachable!()
                };
                format!("map_new(-{})", id + 1)
            }
            ExprKind::MapGet(base, key, paths) => {
                // A plain local or literal key cannot write the base while evaluating the key.
                // More complex expressions must capture the ordinary snapshot first.
                let simple_key = match &key.kind {
                    ExprKind::Name(k) => !self.inout.contains(&k.text),
                    ExprKind::String(_) => true,
                    _ => false,
                };
                let base = match &base.kind {
                    ExprKind::Name(n) if simple_key && matches!(key.ty, Some(Type::String | Type::Bytes)) => self.root(n),
                    _ => self.expr(base),
                };
                format!(
                    "(map_get({}, {}) :: {})",
                    base,
                    paths.luau(&self.expr(key), key.ty.unwrap()),
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::Tuple(fields) => {
                let Type::Applied(id) = e.ty.unwrap() else {
                    unreachable!()
                };
                let body = fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| format!("f_{i} = {}", self.expr(f)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("seal(-{}, {{{body}}})", id + 1)
            }
            ExprKind::Variant(n, args) => {
                let ty = e.ty.unwrap();
                let Type::Applied(id) = ty else {
                    unreachable!()
                };
                if n.text == "None" {
                    return "nil".into();
                }
                let payload = self.expr(&args[0]);
                if n.text == "Some" {
                    self.some(ty, payload)
                } else {
                    format!(
                        "seal(-{}, {{tag = '{tag}', p_0 = {payload}}} :: G_{id})",
                        id + 1,
                        tag = n.text
                    )
                }
            }
            ExprKind::Try(arg) => format!("try_result({})", self.expr(arg)),
            ExprKind::ConstructionBound(bounds, field, arg) => format!(
                "(function(x: number): number assert(x >= {:e} and x <= {:e}, \"R0002 constructor field {field} outside refinement interval at {}\"); return x end)({})",
                bounds.lower(), bounds.upper(), self.location(e.span.start), self.expr(arg)),
            ExprKind::Construct(Type::Nominal(id), tag, args, base) => {
                let mut fields = Vec::new();
                if let Some(tag) = tag {
                    fields.push(format!("tag = '{0}' :: '{0}'", tag.text));
                }
                for (i, (n, arg)) in args.iter().enumerate() {
                    let key = n
                        .as_ref()
                        .map(|n| format!("f_{}", n.text))
                        .unwrap_or_else(|| format!("p_{i}"));
                    fields.push(format!("{key} = {}", self.expr(arg)));
                }
                if let Some(base) = base {
                    self.copies.push(format!(
                        "{}: record update clones base",
                        self.location(e.span.start)
                    ));
                    let assignments = args
                        .iter()
                        .map(|(field, _)| {
                            let name = &field.as_ref().unwrap().text;
                            format!("value.f_{name} = edits.f_{name}")
                        })
                        .collect::<Vec<_>>()
                        .join("; ");
                    format!("(function() local edits = {{{}}}; local value = table.clone({}); {assignments}; return seal({id}, value) end)()", fields.join(", "),self.expr(base))
                } else {
                    format!("seal({id}, {{{}}})", fields.join(", "))
                }
            }
            ExprKind::Construct(..) => unreachable!(),
            ExprKind::Field(base, n) => format!("({}).f_{}", self.expr(base), n.text),
            ExprKind::ClientPropertyRead(base, id, scope, prop) => {
                let spec = bindings::properties::get(*prop);
                let is_enum = if spec.ty.is_enum() { "true" } else { "false" };
                let spatial = if spec.ty.needs_spatial() {
                    "engine.spatial"
                } else {
                    "nil"
                };
                format!(
                    "client_api.readProp(client_api.raw({}, {id}, nominal_types), {:?}, {:?}, {:?}, {is_enum}, {spatial})",
                    self.expr(base),
                    scope,
                    spec.name,
                    spec.ty.runtime_tag()
                )
            }
            ExprKind::ClientPropertyWrite(base, id, scope, prop, value) => {
                let spec = bindings::properties::get(*prop);
                let is_enum = if spec.ty.is_enum() { "true" } else { "false" };
                let spatial = if spec.ty.needs_spatial() {
                    "engine.spatial"
                } else {
                    "nil"
                };
                format!(
                    "client_api.writeProp(client_api.raw({}, {id}, nominal_types), {:?}, {:?}, {:?}, {is_enum}, {}, {spatial})",
                    self.expr(base),
                    scope,
                    spec.name,
                    spec.ty.runtime_tag(),
                    self.expr(value)
                )
            }
            ExprKind::Match(value, arms) => {
                let mut out = format!(
                    "(function(): {}\nlocal subject = {}\n",
                    e.ty.unwrap().annotation(self.applied),
                    self.expr(value)
                );
                for (i, a) in arms.iter().enumerate() {
                    let shape = Applied::of(value.ty.unwrap(), self.applied);
                    let option = matches!(shape, Some(Applied::Option(_)));
                    let condition = match (option, a.variant.text.as_str()) {
                        (true, "Some") => "subject ~= nil".into(),
                        (true, _) => "subject == nil".into(),
                        _ => format!("subject.tag == '{}'", a.variant.text),
                    };
                    writeln!(
                        out,
                        "{} {condition} then",
                        if i == 0 { "if" } else { "elseif" }
                    )
                    .unwrap();
                    for (i, n) in a.bindings.iter().enumerate() {
                        let payload = if matches!(shape, Some(Applied::Admission(_) | Applied::Outcome(_))) {
                            match a.variant.text.as_str() {
                                "Done" => "subject.value", "Panicked" => "subject.panic", "Ok" => "subject.completion", "Err" => "subject.work", _ => unreachable!(),
                            }.into()
                        } else if option && !shape.as_ref().unwrap().boxed(self.applied) {
                            "subject".into()
                        } else {
                            format!("subject.p_{i}")
                        };
                        writeln!(out, "local v_{} = {payload}", n.text).unwrap();
                    }
                    out.push_str(&self.block(&a.body, "    "));
                }
                out.push_str("end\nerror('invalid variant')\nend)()");
                out
            }
            ExprKind::Block(b) => self.branch(b),
            ExprKind::IfLet(n, init, a, b) => {
                self.failure_runtime = true;
                format!("(function(): {} local ok, value = attempt(function() return {} end); if ok then local v_{} = value :: {}; return {} else return {} end end)()", e.ty.unwrap().annotation(self.applied),self.expr(init),n.text,init.ty.unwrap().annotation(self.applied),self.branch(a),self.branch(b))
            }
            ExprKind::OptionBlock(body) => {
                self.failure_runtime = true;
                let expr = self.expr(body);
                let present = self.some(
                    e.ty.unwrap(),
                    format!("(value :: {})", body.ty.unwrap().annotation(self.applied)),
                );
                format!("(function() local ok, value = attempt(function() return {expr} end); return if ok then {present} else nil end)()")
            }
            ExprKind::Default(a, b) => {
                // Plain scalar operands cannot propagate bracket failure. The
                // checked helper returns nil on failure; every number, including
                // either signed zero, is truthy in Luau.
                if let ExprKind::Primitive(failure::Primitive::Pow, args) = &a.kind {
                    if args.iter().all(|arg| match &arg.kind {
                        ExprKind::Number(_) | ExprKind::Int(_) => true,
                        ExprKind::Name(n) => !self.inout.contains(&n.text),
                        _ => false,
                    }) {
                        self.helpers.insert("pow".into());
                        return format!("(numeric.pow({}, {}) or {})", self.expr(&args[0]), self.expr(&args[1]), self.expr(b));
                    }
                }
                self.failure_runtime = true;
                format!("(function() local ok, value = attempt(function() return {} end); return if ok then (value :: {}) else {} end)()",self.expr(a),a.ty.unwrap().annotation(self.applied),self.expr(b))
            }
            ExprKind::Bracket(n, args) => {
                self.failure_runtime = true;
                format!(
                    "(propagate(functions.f_{}({})) :: {})",
                    n.text,
                    args.iter()
                        .map(|a| self.expr(a))
                        .collect::<Vec<_>>()
                        .join(", "),
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::Primitive(op, args) => {
                self.failure_runtime = true;
                self.helpers.insert(op.luau().into());
                if let failure::Primitive::Refine(bounds) = op {
                    return format!("succeed(numeric.refine({}, {:e}, {:e}))", self.expr(&args[0]), bounds.lower(), bounds.upper());
                }
                format!(
                    "succeed(numeric.{}({}))",
                    op.luau(),
                    args.iter()
                        .map(|a| self.expr(a))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            ExprKind::StringOp(op, args) => {
                let helper = match op {
                    strings::Op::AsBytes => return self.expr(&args[0]),
                    strings::Op::Concat | strings::Op::BytesConcat => {
                        return format!("({} .. {})", self.expr(&args[0]), self.expr(&args[1]));
                    }
                    strings::Op::ByteLen | strings::Op::BytesLen => return format!("(#({}))", self.expr(&args[0])),
                    strings::Op::BytesContains => {
                        return format!("(string.find({}, {}, 1, true) ~= nil)", self.expr(&args[0]), self.expr(&args[1]));
                    }
                    strings::Op::AsciiLower | strings::Op::BytesTrim => {
                        self.byte_runtime = true;
                        let method = if matches!(op, strings::Op::AsciiLower) { "lower" } else { "trim" };
                        return format!("byte_ops.{method}({})", self.expr(&args[0]));
                    }
                    // Parentheses discard gsub's second result, the number of replacements.
                    strings::Op::AsciiAlnum => {
                        return format!("(string.gsub({}, '[^A-Za-z0-9]', ''))", self.expr(&args[0]));
                    }
                    strings::Op::AsciiUpper => "ascii_upper",
                    strings::Op::TruncateBytes => "truncate_bytes",
                    strings::Op::IntText => "int_text",
                };
                self.string_runtime = true;
                let args = args.iter().map(|arg| self.expr(arg)).collect::<Vec<_>>();
                format!("text_ops.{helper}({})", args.join(", "))
            }
            ExprKind::NumericUnary(op, x) => {
                let value = self.expr(x);
                match op {
                    numeric::Unary::Sin => format!("math.sin({value})"),
                    // Modulo a power of two is exact throughout the safe integer
                    // domain. Normalize a possible negative zero to the word zero.
                    numeric::Unary::LowU32 => format!("(({value} % 4294967296) + 0)"),
                    numeric::Unary::U32ToInt => value,
                }
            }
            ExprKind::Number(n) => format!("{n:e}"),
            ExprKind::Int(n) => n.to_string(),
            ExprKind::Instantiate(..) => unreachable!(),
            ExprKind::Array(items) => format!(
                "{{{}}}",
                items
                    .iter()
                    .map(|x| self.expr(x))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            ExprKind::RobloxEnum(kind, code) => spatial::SpatialValue::Enum(*kind, *code).luau_literal(),
            ExprKind::Asset(_, _, uri) => strings::luau_literal(uri),
            ExprKind::Scene(scene) => scene.emit(),
            ExprKind::String(s) => strings::luau_literal(s),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Name(n) => format!("v_{}", n.text),
            ExprKind::Realm(op) => self.realm_expr(op, e.ty.unwrap()),
            ExprKind::EventHandler(param, body) => {
                let mut emitted = self.block(body, "    ");
                if body.value.is_none() { emitted.push_str("    return true\n"); }
                match param {
                    Some(param) => format!("function(v_{}: {})\n{emitted}end", param.text, e.ty.unwrap().annotation(self.applied)),
                    None => format!("function()\n{emitted}end"),
                }
            }
            ExprKind::Engine(op, args) if op.is_subscription() => {
                let (handler, params) = args.split_last().unwrap();
                let mut values: Vec<_> = params.iter().map(|arg| self.expr(arg)).collect();
                values.push(if matches!(handler.kind, ExprKind::EventHandler(..)) {self.expr(handler)} else {self.checked_callable(handler)});
                let path = if matches!(op, engine::Operation::Spatial(_)) { "engine.spatial" } else { "engine" };
                format!("{path}.{}({})", op.name(), values.join(", "))
            }
            ExprKind::Engine(engine::Operation::Spatial(op), args) => format!("engine.spatial.{}({})",op.name(),args.iter().map(|arg|self.expr(arg)).collect::<Vec<_>>().join(", ")),
            ExprKind::Engine(op, args) => format!(
                "engine.{}({})",
                op.name(),
                args.iter()
                    .map(|arg| self.expr(arg))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            ExprKind::Call(n, args) => format!(
                "functions.{}_{}({})",
                if self.checked_caller && self.checked_returns.contains(&n.text) { "post" } else { "f" },
                n.text,
                args.iter()
                    .map(|arg| self.expr(arg))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            ExprKind::Neg(a) => {
                let a = self.expr(a);
                let ty = e.ty.unwrap();
                if ty.dimension().is_some() {
                    format!("(-({a}))")
                } else {
                    self.arithmetic(ty, "sub", "0", &a, e)
                }
            }
            ExprKind::BitNot(a) => {
                let bits = format!("bit32.bnot({})", self.expr(a));
                self.word_result(e.ty.unwrap(), bits)
            }
            ExprKind::Not(a) => format!("(not {})", self.expr(a)),
            ExprKind::If(c, a, b) => format!(
                "(if {} then {} else {})",
                self.expr(c),
                self.branch(a),
                self.branch(b)
            ),
            ExprKind::Bin(op, a, b) => {
                if matches!(op, Op::Eq | Op::Ne)
                    && matches!(
                        a.ty,
                        Some(Type::Spatial(_) | Type::Param | Type::Nominal(_) | Type::Applied(_))
                    )
                {
                    return format!(
                        "({}same_value({}, {}))",
                        if matches!(op, Op::Ne) { "not " } else { "" },
                        self.expr(a),
                        self.expr(b)
                    );
                }
                let a = self.expr(a);
                let b = self.expr(b);
                let symbol = match op {
                    Op::Word(op) => {
                        let ty = e.ty.unwrap();
                        let name = match op {
                            WordOp::And => "band",
                            WordOp::Or => "bor",
                            WordOp::Xor => "bxor",
                            WordOp::Shl => "lshift",
                            WordOp::Shr if ty == Type::I32 => "arshift",
                            WordOp::Shr => "rshift",
                        };
                        let rhs = if matches!(op, WordOp::Shl | WordOp::Shr) {
                            format!("math.clamp({b}, -32, 32)")
                        } else {
                            b
                        };
                        return self.word_result(ty, format!("bit32.{name}({a}, {rhs})"));
                    }
                    Op::Add | Op::Sub | Op::Mul | Op::Div => {
                        let name = match op {
                            Op::Add => "add",
                            Op::Sub => "sub",
                            Op::Mul => "mul",
                            _ => "div",
                        };
                        return self.arithmetic(e.ty.unwrap(), name, &a, &b, e);
                    }
                    Op::Eq => "==",
                    Op::Ne => "~=",
                    Op::Lt => "<",
                    Op::Le => "<=",
                    Op::Gt => ">",
                    Op::Ge => ">=",
                    Op::And => "and",
                    Op::Or => "or",
                };
                format!("({a} {symbol} {b})")
            }
        }
    }
}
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

    pub(crate) fn emit_linked(
        &self,
        target: Target<'_>,
        optimize: Option<u8>,
        part: Option<&placement::Part<'_>>,
    ) -> Result<(String, Vec<String>)> {
        self.emit_reported(target, optimize, part, false)
            .map(|(code, copies, _)| (code, copies))
    }

    /// Arithmetic check decisions from the same pass that emits each operation.
    pub fn emit_with_check_report(&self, target: Target<'_>, optimize: Option<u8>)
        -> Result<(String, Vec<release_checks::CheckSite>)> {
        self.emit_reported(target, optimize, None, true)
            .map(|(code, _, checks)| (code, checks))
    }

    pub(crate) fn emit_reported(&self, target: Target<'_>, optimize: Option<u8>,
        part: Option<&placement::Part<'_>>, report: bool)
        -> Result<(String, Vec<String>, Vec<release_checks::CheckSite>)> {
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
            out.push_str(include_str!("native/bind_host.luau"));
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
                out.push_str(include_str!("ui_roblox.luau"));
                out.push_str(include_str!("ui.luau"));
                out.push_str("state.ui = ui_runtime\n");
            }
        }
        if client_catalog {
            if part.is_none_or(|p| p.root) {
                out.push_str(include_str!("native/client.luau"));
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
                    out.push_str(include_str!("atom_state.luau"));
                    out.push_str("local atom_watchers = setmetatable({} :: {[any]: {[any]: () -> ()}}, {__mode = \"k\"})\n");
                    out.push_str(include_str!("ui_fake.luau"));
                    out.push_str(include_str!("ui.luau"));
                }
                Some(p) if !p.root => out.push_str("local ui_runtime = state.ui\n"),
                _ => (),
            }
        }
        if self.has_realm { out.push_str(if part.is_some() { "local realm_host: any = state.realm\n" } else { "local realm_host: any = nil\n" }); }
        if self.has_scopes || self.has_engine {
            if part.is_some() {
                out.push_str("local task_state = state.task_state\n");
            } else if client_catalog && matches!(target, Target::Module) {
                out.push_str(&tasks::embedded_host(tasks::Platform::Roblox));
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
            out.push_str(include_str!("scene.luau"));
        }
        let header_len = out.len();
        if self.has_spatial || !self.declarations.is_empty()
            || !self.applied.is_empty()
            || self.functions.iter().any(|f| f.generic)
        {
            out.push_str(if part.is_some() {
                "local nominal_types = state.nominal_types\n"
            } else {
                include_str!("nominal_state.luau")
            });
            out.push_str(include_str!("nominal.luau"));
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
                out.push_str(include_str!("callable.luau"));
            }
            if self.applied.iter().any(|t| matches!(t, Applied::Array(_))) {
                out.push_str(include_str!("array.luau"));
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
                out.push_str(include_str!("try_result.luau"));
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
                include_str!("maps_state.luau")
            });
            out.push_str(include_str!("maps.luau"));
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
                out.push_str(include_str!("atom_state.luau"));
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
            out.push_str(include_str!("shared.luau"));
            if self.applied.iter().any(|ty| matches!(ty, Applied::Deque(_))) {
                out.push_str(include_str!("deque.luau"));
            }
        }
        if !composite_sets.is_empty() {
            out.push_str(include_str!("value_set.luau"));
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
            float_proofs: release_checks::FloatProofs::for_module(self),
            failure_runtime: has_maps,
            check_sites: report.then(Vec::new),
            ..Default::default()
        };
        let mut decoder_shapes = Vec::new();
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
            let mut body = if f.native {
                let record_decoder = if !f.native_client && matches!(f.result, Type::Nominal(_)) {
                    Some(decoder::emit_type(f.result, None, self, &mut emitter, &mut decoder_shapes, &mut out))
                } else {
                    None
                };
                native::body(f, &self.applied, emitter.guard(f.result, "value"), record_decoder,
                    native_module.is_some_and(|n| n.host_library.is_some()))
            } else { emitter.block(&f.body, "    ") };
            if !f.native && f.result == Type::Unit && f.body.value.is_none() {
                body.push_str("    return true\n");
            }
            for (name, ty) in f.params.iter().rev() {
                if matches!(ty,Type::Nominal(_)) && self.is_owned_record(*ty) {
                    body=format!("    return task_state.withPayload((v_{0} :: any).move(), function(v_{0}: any)\n{body}    end)\n",name.text);
                }
                if matches!(Applied::of(*ty,&self.applied), Some(Applied::Endpoint(kind,_,one)) if kind!=channels::Kind::Sender || one)
                {
                    body = format!(
                        "    return task_state.withEndpoint(v_{0}, function(v_{0}: any)
{body}    end)
",
                        name.text
                    );
                }
            }
            if let Some((n,Type::Owner(_))) = f.params.first().filter(|_|!f.native) {
                body = format!("    return v_{}.withOwner(function()\n{body}    end)\n",n.text);
            }
            if f.propagates {
                let Type::Applied(id) = f.result else {
                    unreachable!()
                };
                body = format!(
                    "    return catch_result(-{}, function()\n{body}    end)\n",
                    id + 1
                );
            }
            let mut result = f.result.annotation(&self.applied);
            if f.effects.invocation.contains(&Effect::Fails) {
                emitter.failure_runtime = true;
                body = format!("    return attempt(function()\n{body}    end)\n");
                result = format!("(boolean, {result}?)");
            }
            if let Some((doc, bounds)) = &f.config {
                writeln!(out, "-- {} (range {bounds:?})", strings::luau_contents(doc)).unwrap();
            }
            writeln!(
                out,
                "function functions.f_{}{}({params}): {}\n{}{}end",
                f.name.text,
                if f.generic { "<P>" } else { "" },
                result,
                guards,
                body
            )
            .unwrap();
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
            Target::Tests | Target::SeededTests(_) => {
                let seed = if let Target::SeededTests(seed) = target { seed } else { property::DEFAULT_PROPERTY_SEED };
                for t in &self.tests {
                    if report {
                        emitter.function.clone_from(&t.name.text);
                        emitter.file = t.source.as_ref().map(|s| s.path.clone());
                    }
                    emitter.mutable.clear();
                    emitter.source = t.source.as_ref().and_then(|s| self.generated_sources.get(&s.path));
                    let code = emitter.block(&t.body, "    ");
                    if let Some(params) = &t.params {
                        let location = emitter.source.map(|s| s.location(t.name.span.start));
                        property::Cases::new(self, params, seed).emit(t, params, seed, location, &code, &mut out);
                    } else if t.body.value.is_some() {
                        writeln!(out, "do local _ = (function()\n{code}end)() end").unwrap();
                    } else {
                        writeln!(out, "do\n{code}end").unwrap();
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
        if emitter.snapshots {
            out.insert_str(mutation_offset, include_str!("snapshot.luau"));
        }
        if emitter.mutation_runtime {
            out.insert_str(mutation_offset, include_str!("mutation.luau"));
        }
        if emitter.string_runtime { out.insert_str(header_len, include_str!("string_ops.luau")); }
        if emitter.byte_runtime { out.insert_str(header_len, include_str!("byte_ops.luau")); }
        if emitter.loop_runtime { out.insert_str(header_len, include_str!("finite_iteration.luau")); }
        let control = emitter.loop_runtime || emitter.failure_runtime || self.functions.iter().any(|f| f.propagates);
        let task_host = self.has_scopes || self.has_engine;
        out.insert_str(header_len, &emitter.runtime());
        out.insert_str(header_len, &profile::runtime(part.is_some(), task_host, emitter.profile_runtime, control));
        if self.has_asset_types { out.insert_str(header_len, &self.assets.luau()); }
        Ok((out, emitter.copies, emitter.check_sites.unwrap_or_default()))
    }
}
