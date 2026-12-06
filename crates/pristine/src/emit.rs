mod stmt;
mod expr;
mod module;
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
    FilteredTests(u64, Option<&'a str>),
    Call(&'a str, &'a [Value]),
}
pub use Target as EmitTarget;

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockMode {
    Ordinary,
    Task,
    NativeLoop,
}

struct IfBranch<'a> {
    binding: Option<&'a Name>,
    cond: &'a Expr,
    yes: &'a Block,
    no: &'a Block,
}

#[derive(Default)]
struct Emitter<'a> {
    applied: &'a [Applied],
    declarations: &'a [Declaration],
    helpers: HashSet<String>,
    need_failure_token: bool,
    need_succeed: bool,
    need_propagate: bool,
    need_attempt: bool,
    need_signal: bool,
    need_valid_array: bool,
    need_array_snapshot: bool,
    need_array_ops: bool,
    need_array_at: bool,
    need_json_codec: bool,
    need_same_value: bool,
    need_realm_host: bool,
    profile_runtime: bool,
    finite_loop: Option<bool>,
    loop_runtime: bool,
    string_runtime: bool,
    byte_runtime: bool,
    property_runtime: bool,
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
    stmt_marks: Option<Vec<(usize, usize, Span)>>,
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
        let mut failure = String::new();
        if self.need_failure_token || self.need_succeed || self.need_propagate || self.need_attempt {
            failure.push_str("local failure = table.freeze({})\n");
            if self.need_succeed {
                failure.push_str(
                    "local function succeed<T>(value: T?): T\n    if value == nil then error(profile_guards().controlExit(failure), 0) end\n    return value\nend\n",
                );
            }
            if self.need_propagate {
                failure.push_str(
                    "local function propagate<T>(ok: boolean, value: T): T\n    if not ok then error(profile_guards().controlExit(failure), 0) end\n    return value\nend\n",
                );
            }
            if self.need_attempt {
                failure.push_str(
                    "local function attempt<T>(operation: () -> T): (boolean, T?)\n    local ok, value = profile_guards().guarded(operation)\n    if ok then return true, value end\n    if value == failure then return false, nil end\n    error(value, 0)\nend\n",
                );
            }
        }
        if self.helpers.is_empty() {
            return failure;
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
        out.push_str(&failure);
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
            Type::Realm(RealmType::AppScope) => {
                self.need_realm_host = true;
                format!("(realm_host ~= nil and {v} == realm_host.app)")
            }
            Type::Ui(kind) => format!("ui_runtime.valid({v}, '{kind:?}')"),
            Type::Realm(_) => "false".into(),
            Type::Spatial(k) => format!("engine.spatial.valid({v}, '{}')", k.name()),
            Type::Engine(class) => format!("engine.valid({v}, '{}')", class.name()),
            Type::Unit => format!("{v} == true"),
            Type::Param => "true".into(),
            Type::Applied(id) => match self.applied[id] {
                Applied::Completion(item) => {
                    let native = if item == Type::Unit {
                        self.need_realm_host = true;
                        format!(" or (nominal_types[{v}] == nil and ((realm_host ~= nil and realm_host.isCompletion({v})) or (task_state.valid ~= nil and task_state.valid({v}, 'completion'))))")
                    } else {
                        String::new()
                    };
                    format!("(nominal_types[{v}] == -{}{native})", id + 1)
                }
                Applied::Admission(_) | Applied::Outcome(_) => "false".into(),
                Applied::Endpoint(..) => format!("nominal_types[{v}] == -{}",id+1),
                Applied::Callable(_) => format!("callable_body({v}, -{}) ~= nil", id + 1),
                Applied::Array(t) => {
                    self.need_valid_array = true;
                    format!(
                        "valid_array({v}, function(item: any): boolean return {} end)",
                        self.guard(t, "item")
                    )
                }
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
                self.need_array_snapshot = true;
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

}
