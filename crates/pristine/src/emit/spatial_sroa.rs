use super::stmt::ValueTarget;
use super::*;

#[derive(Clone, Debug)]
pub(super) struct ScalarVec3Sig {
    pub param_vec3: Vec<bool>,
    pub return_vec3: bool,
}

fn is_vec3_ty(ty: Option<Type>) -> bool {
    ty == Some(Type::Spatial(spatial::Kind::Vector))
}

/// Returns true if a `Vector3` expression produces a fresh or scalarizable value
/// directly without needing an existing boxed table.
pub(super) fn is_scalarizable_vec3_producer(
    e: &Expr,
    scalar_fns: &HashMap<String, ScalarVec3Sig>,
    inline_fns: &HashMap<String, &Function>,
) -> bool {
    use spatial::Op as S;
    match &e.kind {
        ExprKind::Engine(engine::Operation::Spatial(op), _) => matches!(
            op,
            S::Vector
                | S::Add
                | S::Delta
                | S::Scale
                | S::Cross
                | S::RightVector
                | S::UpVector
                | S::LookVector
                | S::Position
                | S::LerpVector
                | S::DirectionToLocal
                | S::DirectionToWorld
                | S::PointToLocal
                | S::PointToWorld
        ),
        ExprKind::Call(n, _) => {
            scalar_fns
                .get(&n.text)
                .is_some_and(|sig| sig.return_vec3)
                || inline_fns.get(&n.text).is_some_and(|f| {
                    f.result == Type::Spatial(spatial::Kind::Vector)
                })
        }
        ExprKind::Name(_) => true,
        _ => false,
    }
}

/// Scans a function body to determine which local `Vector3` variable names
/// should NOT be scalarized into 3 `number` locals:
/// - Any variable passed by `inout` (requires a single lvalue/handle).
/// - Any `let` variable used in a boxed context (e.g. `Engine.pose(zero_v, ...)`
///   or `arr[i] ?? zero_v` inside a loop), to avoid re-boxing repeatedly.
/// - Any `var` variable that is never initialized or assigned from a
///   scalarizable producer (or whose `let`/shadow also uses it boxed).
pub(super) fn collect_non_sroa_vec3(
    b: &Block,
    scalar_fns: &HashMap<String, ScalarVec3Sig>,
    inline_fns: &HashMap<String, &Function>,
    return_vec3: bool,
) -> HashSet<String> {
    struct Scan<'a> {
        scalar_fns: &'a HashMap<String, ScalarVec3Sig>,
        inline_fns: &'a HashMap<String, &'a Function>,
        inout_used: HashSet<String>,
        boxed_used: HashSet<String>,
        vars: HashSet<String>,
        lets: HashSet<String>,
        var_scalar_assign: HashSet<String>,
    }

    impl Scan<'_> {
        fn visit_block(&mut self, b: &Block, tail_scalar_vec3: bool) {
            for s in &b.statements {
                self.visit_stmt(s);
            }
            if let Some(v) = &b.value {
                if tail_scalar_vec3 && is_vec3_ty(v.ty) {
                    self.visit_vec3_consumed(v);
                } else {
                    self.visit_expr(v);
                }
            }
        }

        fn visit_stmt(&mut self, s: &Statement) {
            match s {
                Statement::Let(n, _, e) => {
                    if is_vec3_ty(e.ty) {
                        self.lets.insert(n.text.clone());
                        self.visit_vec3_consumed(e);
                    } else {
                        self.visit_expr(e);
                    }
                }
                Statement::Var(n, _, e) => {
                    if is_vec3_ty(e.ty) {
                        self.vars.insert(n.text.clone());
                        if is_scalarizable_vec3_producer(e, self.scalar_fns, self.inline_fns) {
                            self.var_scalar_assign.insert(n.text.clone());
                        }
                        self.visit_vec3_consumed(e);
                    } else {
                        self.visit_expr(e);
                    }
                }
                Statement::Assign(p, e) => {
                    if p.fields.is_empty() && is_vec3_ty(e.ty) {
                        if is_scalarizable_vec3_producer(e, self.scalar_fns, self.inline_fns) {
                            self.var_scalar_assign.insert(p.root.text.clone());
                        }
                        self.visit_vec3_consumed(e);
                    } else {
                        self.visit_expr(e);
                    }
                }
                Statement::LetTuple(_, e)
                | Statement::Discard(e)
                | Statement::Assert(e)
                | Statement::PayloadLet(_, e) => self.visit_expr(e),
                Statement::MapSet(_, k, v, _)
                | Statement::ArraySet(_, k, v)
                | Statement::IndexSet(_, k, v) => {
                    self.visit_expr(k);
                    self.visit_expr(v);
                }
                Statement::MapRemove(_, k, _) => self.visit_expr(k),
                Statement::If(_, c, a, b) => {
                    self.visit_expr(c);
                    self.visit_block(a, false);
                    self.visit_block(b, false);
                }
                Statement::ForArray(_, src, body)
                | Statement::ForSet(_, src, body, _)
                | Statement::ForMap(_, _, src, body) => {
                    self.visit_expr(src);
                    self.visit_block(body, false);
                }
                Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                    self.visit_expr(a);
                    self.visit_expr(b);
                    self.visit_block(body, false);
                }
                Statement::ForReceiver(_, _, body)
                | Statement::ForDrained(_, _, body)
                | Statement::ForOwnerMap(_, _, _, body)
                | Statement::Defer(_, body, _)
                | Statement::Spawn(_, body, _)
                | Statement::Branch(_, body, _) => self.visit_block(body, false),
                Statement::Group { arms, .. } => {
                    for (arm, _) in arms {
                        self.visit_block(arm, false);
                    }
                }
                Statement::OpenScope(_, _, Some((_, args))) => {
                    for a in args {
                        self.visit_expr(a);
                    }
                }
                _ => {}
            }
        }

        /// Visits an expression whose `Vector3` value is consumed scalarized
        /// (does NOT mark a bare `Name` as boxed-used).
        fn visit_vec3_consumed(&mut self, e: &Expr) {
            use spatial::Op as S;
            match &e.kind {
                ExprKind::Name(_) => {}
                ExprKind::Engine(engine::Operation::Spatial(op), args) => match (op, args.as_slice()) {
                    (S::Vector, [x, y, z]) => {
                        self.visit_expr(x);
                        self.visit_expr(y);
                        self.visit_expr(z);
                    }
                    (S::Add | S::Delta | S::Cross, [a, b]) => {
                        self.visit_vec3_consumed(a);
                        self.visit_vec3_consumed(b);
                    }
                    (S::Scale, [v, s]) => {
                        self.visit_vec3_consumed(v);
                        self.visit_expr(s);
                    }
                    (S::LerpVector, [a, b, t]) => {
                        self.visit_vec3_consumed(a);
                        self.visit_vec3_consumed(b);
                        self.visit_expr(t);
                    }
                    (S::RightVector | S::UpVector | S::LookVector | S::Position, [cf]) => {
                        self.visit_expr(cf);
                    }
                    (
                        S::DirectionToLocal
                        | S::DirectionToWorld
                        | S::PointToLocal
                        | S::PointToWorld,
                        [cf, v],
                    ) => {
                        self.visit_expr(cf);
                        self.visit_vec3_consumed(v);
                    }
                    _ => self.visit_expr(e),
                },
                ExprKind::Call(n, args) => {
                    self.visit_call_args(n, args);
                }
                ExprKind::If(c, yes, no) => {
                    self.visit_expr(c);
                    self.visit_block(yes, true);
                    self.visit_block(no, true);
                }
                ExprKind::Block(b) => self.visit_block(b, true),
                ExprKind::Match(v, arms) => {
                    self.visit_expr(v);
                    for a in arms {
                        self.visit_block(&a.body, true);
                    }
                }
                _ => self.visit_expr(e),
            }
        }

        fn visit_call_args(&mut self, n: &Name, args: &[Expr]) {
            if let Some(sig) = self.scalar_fns.get(&n.text) {
                for (arg, &is_v3) in args.iter().zip(&sig.param_vec3) {
                    if is_v3 {
                        self.visit_vec3_consumed(arg);
                    } else {
                        self.visit_expr(arg);
                    }
                }
                return;
            }
            if let Some(f) = self.inline_fns.get(&n.text) {
                if f.params.len() == args.len() {
                    for (arg, (_, ty)) in args.iter().zip(&f.params) {
                        if *ty == Type::Spatial(spatial::Kind::Vector) {
                            self.visit_vec3_consumed(arg);
                        } else {
                            self.visit_expr(arg);
                        }
                    }
                    return;
                }
            }
            for a in args {
                self.visit_expr(a);
            }
        }

        fn visit_expr(&mut self, e: &Expr) {
            use spatial::Op as S;
            match &e.kind {
                ExprKind::Inout(p) => {
                    self.inout_used.insert(p.root.text.clone());
                }
                ExprKind::Name(n) => {
                    if is_vec3_ty(e.ty) {
                        self.boxed_used.insert(n.text.clone());
                    }
                }
                ExprKind::Engine(engine::Operation::Spatial(op), args) => {
                    match (op, args.as_slice()) {
                        (S::X | S::Y | S::Z | S::Magnitude, [v]) => {
                            self.visit_vec3_consumed(v);
                        }
                        (S::Dot | S::Distance | S::Add | S::Delta | S::Cross, [a, b]) => {
                            self.visit_vec3_consumed(a);
                            self.visit_vec3_consumed(b);
                        }
                        (S::Scale, [v, s]) => {
                            self.visit_vec3_consumed(v);
                            self.visit_expr(s);
                        }
                        (S::LerpVector, [a, b, t]) => {
                            self.visit_vec3_consumed(a);
                            self.visit_vec3_consumed(b);
                            self.visit_expr(t);
                        }
                        (
                            S::DirectionToLocal
                            | S::DirectionToWorld
                            | S::PointToLocal
                            | S::PointToWorld,
                            [cf, v],
                        ) => {
                            self.visit_expr(cf);
                            self.visit_vec3_consumed(v);
                        }
                        _ => {
                            for a in args {
                                self.visit_expr(a);
                            }
                        }
                    }
                }
                ExprKind::Call(n, args) => self.visit_call_args(n, args),
                ExprKind::Return(Some(x)) => {
                    if is_vec3_ty(x.ty) {
                        self.visit_vec3_consumed(x);
                    } else {
                        self.visit_expr(x);
                    }
                }
                ExprKind::Not(x)
                | ExprKind::Neg(x)
                | ExprKind::BitNot(x)
                | ExprKind::Field(x, _)
                | ExprKind::CheckedPayload(x)
                | ExprKind::ExtractOption(x)
                | ExprKind::NumericUnary(_, x)
                | ExprKind::ConstructionBound(_, _, x)
                | ExprKind::Try(x)
                | ExprKind::Rebind(x)
                | ExprKind::Atom(_, x)
                | ExprKind::Sleep(x)
                | ExprKind::JsonEncode(x)
                | ExprKind::JsonDecode(_, _, x)
                | ExprKind::RobloxPropertyRead(x, ..)
                | ExprKind::RemoteSend(_, _, x)
                | ExprKind::OptionBlock(x)
                | ExprKind::Transform(_, x) => self.visit_expr(x),
                ExprKind::Bin(_, a, b)
                | ExprKind::ArrayRepeat(a, b)
                | ExprKind::MapGet(a, b, _)
                | ExprKind::MapOptionGet(a, b, _)
                | ExprKind::MapContains(a, b, _)
                | ExprKind::ArrayGet(a, b)
                | ExprKind::Default(a, b)
                | ExprKind::RobloxPropertyWrite(a, _, _, b)
                | ExprKind::ProfileScope(a, b) => {
                    self.visit_expr(a);
                    self.visit_expr(b);
                }
                ExprKind::Array(xs)
                | ExprKind::Tuple(xs)
                | ExprKind::Bracket(_, xs)
                | ExprKind::Engine(_, xs)
                | ExprKind::Parallel(_, xs)
                | ExprKind::Variant(_, xs)
                | ExprKind::Instantiate(_, _, _, xs)
                | ExprKind::Primitive(_, xs)
                | ExprKind::MathOp(_, xs)
                | ExprKind::StringOp(_, xs)
                | ExprKind::ChannelOp(_, _, xs)
                | ExprKind::RemoteEvent(_, _, _, xs)
                | ExprKind::Signal(_, _, _, xs) => {
                    for x in xs {
                        self.visit_expr(x);
                    }
                }
                ExprKind::Method(base, _, args) | ExprKind::Invoke(base, args) => {
                    self.visit_expr(base);
                    for a in args {
                        self.visit_expr(a);
                    }
                }
                ExprKind::Construct(_, _, fields, base) => {
                    for (_, v) in fields {
                        self.visit_expr(v);
                    }
                    if let Some(b) = base {
                        self.visit_expr(b);
                    }
                }
                ExprKind::PackRecord(_, fields) => {
                    for (_, v) in fields {
                        self.visit_expr(v);
                    }
                }
                ExprKind::OwnerMapContains(_, k, _) => self.visit_expr(k),
                ExprKind::OwnerMapOp(_, _, k, _, input, limit) => {
                    self.visit_expr(k);
                    if let Some(v) = input {
                        self.visit_expr(v);
                    }
                    if let Some(v) = limit {
                        self.visit_expr(v);
                    }
                }
                ExprKind::If(c, a, b) | ExprKind::IfLet(_, c, a, b) => {
                    self.visit_expr(c);
                    self.visit_block(a, false);
                    self.visit_block(b, false);
                }
                ExprKind::Block(b) | ExprKind::EventHandler(_, b) | ExprKind::Closure(_, b) => {
                    self.visit_block(b, false);
                }
                ExprKind::Match(v, arms) => {
                    self.visit_expr(v);
                    for a in arms {
                        self.visit_block(&a.body, false);
                    }
                }
                ExprKind::Realm(RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body)) => {
                    self.visit_block(body, false);
                }
                ExprKind::Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => {
                    self.visit_expr(x);
                }
                _ => {}
            }
        }
    }

    let mut scan = Scan {
        scalar_fns,
        inline_fns,
        inout_used: HashSet::new(),
        boxed_used: HashSet::new(),
        vars: HashSet::new(),
        lets: HashSet::new(),
        var_scalar_assign: HashSet::new(),
    };
    scan.visit_block(b, return_vec3);

    let mut blocked = scan.inout_used;
    for name in &scan.lets {
        if !scan.vars.contains(name) && scan.boxed_used.contains(name) {
            blocked.insert(name.clone());
        }
    }
    for name in &scan.vars {
        if !scan.var_scalar_assign.contains(name) && scan.boxed_used.contains(name) {
            blocked.insert(name.clone());
        }
    }
    blocked
}

fn is_trivially_finite_scalar(e: &Expr) -> bool {
    use ExprKind::*;
    match &e.kind {
        Number(v) => v.is_finite(),
        Int(_) => true,
        Name(_) => true,
        NumericUnary(
            numeric::Unary::ToNumber
            | numeric::Unary::I32ToInt
            | numeric::Unary::U32ToInt
            | numeric::Unary::Sin
            | numeric::Unary::Cos
            | numeric::Unary::Atan
            | numeric::Unary::Rad,
            x,
        ) => is_trivially_finite_scalar(x),
        MathOp(
            numeric::MathOp::Pi
            | numeric::MathOp::Abs
            | numeric::MathOp::Sign
            | numeric::MathOp::Min
            | numeric::MathOp::Max
            | numeric::MathOp::Clamp,
            xs,
        ) => xs.iter().all(is_trivially_finite_scalar),
        Engine(
            engine::Operation::Spatial(
                spatial::Op::X | spatial::Op::Y | spatial::Op::Z,
            ),
            xs,
        ) => xs.len() == 1 && is_simple_spatial_source(&xs[0]),
        _ => false,
    }
}

fn is_simple_spatial_source(e: &Expr) -> bool {
    use spatial::Op as S;
    match &e.kind {
        ExprKind::Name(_) => true,
        ExprKind::Engine(
            engine::Operation::Spatial(S::Position | S::RightVector | S::UpVector | S::LookVector),
            xs,
        ) => xs.len() == 1 && matches!(xs[0].kind, ExprKind::Name(_)),
        _ => false,
    }
}

fn is_simple_atom(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'[' | b']' | b'+' | b'-')
        })
        && !s.contains(" + ")
        && !s.contains(" - ")
}

/// True if `e` has no observable side effects (no inout, no calls, no failing ops
/// other than numeric/spatial arithmetic) so hoisting a sibling spatial op in the
/// same expression cannot reorder side effects.
pub(super) fn is_pure_for_hoist(e: &Expr) -> bool {
    use ExprKind::*;
    match &e.kind {
        Int(_) | Number(_) | Bool(_) | String(_) | Unit | Name(_) | RobloxEnum(..) | Asset(..) => {
            true
        }
        Field(x, _) | Not(x) | Neg(x) | BitNot(x) | NumericUnary(_, x) => is_pure_for_hoist(x),
        Bin(op, a, b) if !matches!(op, Op::And | Op::Or | Op::Div) => {
            is_pure_for_hoist(a) && is_pure_for_hoist(b)
        }
        MathOp(op, xs) if !matches!(op, numeric::MathOp::Clamp) => {
            xs.iter().all(is_pure_for_hoist)
        }
        Engine(engine::Operation::Spatial(op), xs) if op.binding().is_none() => {
            xs.iter().all(is_pure_for_hoist)
        }
        _ => false,
    }
}

impl Emitter<'_> {
    pub(super) fn alloc_vec3_names(&mut self) -> [String; 3] {
        let id = self.tmp_counter;
        self.tmp_counter += 1;
        [
            format!("_v3x{id}"),
            format!("_v3y{id}"),
            format!("_v3z{id}"),
        ]
    }

    pub(super) fn alloc_vec3_tmp(&mut self) -> String {
        let id = self.tmp_counter;
        self.tmp_counter += 1;
        format!("_v3t{id}")
    }

    pub(super) fn with_vec3_pre<R>(&mut self, indent: &str, f: impl FnOnce(&mut Self) -> R) -> (String, R) {
        if !self.sroa_enabled {
            return (String::new(), f(self));
        }
        let saved = self.vec3_pre.replace((indent.to_owned(), String::new()));
        let res = f(self);
        let (_, pre) = self.vec3_pre.take().unwrap();
        self.vec3_pre = saved;
        (pre, res)
    }

    /// Zero-statement pure decomposition of a `Vector3` expression into 3 Luau scalar
    /// expressions. Safe to evaluate once per component without duplicating side effects.
    pub(super) fn emit_vec3_inline(&mut self, e: &Expr) -> Option<[String; 3]> {
        use spatial::Op as S;
        match &e.kind {
            ExprKind::Name(n) => {
                if let Some(xyz) = self.vec3_locals.get(&n.text) {
                    return Some(xyz.clone());
                }
                if let Some(sub) = self.param_subst.get(&n.text) {
                    return Some([
                        format!("{sub}[1]"),
                        format!("{sub}[2]"),
                        format!("{sub}[3]"),
                    ]);
                }
                if !self.inout.contains(&n.text) {
                    return Some([
                        format!("v_{}[1]", n.text),
                        format!("v_{}[2]", n.text),
                        format!("v_{}[3]", n.text),
                    ]);
                }
                None
            }
            ExprKind::Engine(engine::Operation::Spatial(op), args) => match (op, args.as_slice()) {
                (S::Position, [cf]) => {
                    let base = self.simple_cframe_name(cf)?;
                    Some([
                        format!("{base}[1]"),
                        format!("{base}[2]"),
                        format!("{base}[3]"),
                    ])
                }
                (S::RightVector, [cf]) => {
                    let base = self.simple_cframe_name(cf)?;
                    Some([
                        format!("{base}[4]"),
                        format!("{base}[7]"),
                        format!("{base}[10]"),
                    ])
                }
                (S::UpVector, [cf]) => {
                    let base = self.simple_cframe_name(cf)?;
                    Some([
                        format!("{base}[5]"),
                        format!("{base}[8]"),
                        format!("{base}[11]"),
                    ])
                }
                (S::LookVector, [cf]) => {
                    let base = self.simple_cframe_name(cf)?;
                    Some([
                        format!("(-{base}[6])"),
                        format!("(-{base}[9])"),
                        format!("(-{base}[12])"),
                    ])
                }
                (S::Vector, [x, y, z])
                    if self.is_cheap_pure(x)
                        && self.is_cheap_pure(y)
                        && self.is_cheap_pure(z)
                        && is_trivially_finite_scalar(x)
                        && is_trivially_finite_scalar(y)
                        && is_trivially_finite_scalar(z) =>
                {
                    let wrap_neg = |s: String| {
                        if s.starts_with('-') {
                            format!("({s})")
                        } else {
                            s
                        }
                    };
                    let xs = wrap_neg(self.expr(x));
                    let ys = wrap_neg(self.expr(y));
                    let zs = wrap_neg(self.expr(z));
                    Some([xs, ys, zs])
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn simple_cframe_name(&self, e: &Expr) -> Option<String> {
        if let ExprKind::Name(n) = &e.kind {
            if let Some(sub) = self.param_subst.get(&n.text) {
                return Some(sub.clone());
            }
            if !self.inout.contains(&n.text) {
                return Some(format!("v_{}", n.text));
            }
        }
        None
    }

    fn emit_finite_check3(&self, stmts: &mut String, indent: &str, xyz: &[String; 3]) {
        let [x, y, z] = xyz;
        let err = if self.release {
            "\"R0001\""
        } else {
            "\"R0001: nonfinite spatial component\""
        };
        writeln!(
            stmts,
            "{indent}if {x} - {x} ~= 0 or {y} - {y} ~= 0 or {z} - {z} ~= 0 then error({err}, 0) end"
        )
        .unwrap();
    }

    fn eval_scalar_expr(&mut self, stmts: &mut String, indent: &str, e: &Expr) -> String {
        let saved = self.vec3_pre.replace((indent.to_owned(), String::new()));
        let val = self.expr(e);
        let (_, pre) = self.vec3_pre.take().unwrap();
        self.vec3_pre = saved;
        stmts.push_str(&pre);
        val
    }

    /// Decomposes a `Vector3` expression into 3 scalar Luau expressions, appending
    /// any prerequisite temp bindings and `R0001` finite checks to `stmts`.
    /// Returns `None` if `e` is not directly decomposable (caller can use
    /// `emit_vec3_components_any` to box-and-unpack it).
    pub(super) fn emit_vec3_components(
        &mut self,
        stmts: &mut String,
        indent: &str,
        e: &Expr,
    ) -> Option<[String; 3]> {
        if let Some(inline) = self.emit_vec3_inline(e) {
            return Some(inline);
        }
        use spatial::Op as S;
        match &e.kind {
            ExprKind::Name(n) => {
                // Inout Vector3: read `.get()` once into a local temp.
                let tmp = self.alloc_vec3_tmp();
                writeln!(stmts, "{indent}local {tmp} = v_{}.get()", n.text).unwrap();
                Some([
                    format!("{tmp}[1]"),
                    format!("{tmp}[2]"),
                    format!("{tmp}[3]"),
                ])
            }
            ExprKind::Field(..) if Place::from_expr(e).is_some() => {
                let val = self.eval_scalar_expr(stmts, indent, e);
                let tmp = self.alloc_vec3_tmp();
                writeln!(stmts, "{indent}local {tmp} = {val}").unwrap();
                Some([
                    format!("{tmp}[1]"),
                    format!("{tmp}[2]"),
                    format!("{tmp}[3]"),
                ])
            }
            ExprKind::Engine(engine::Operation::Spatial(op), args) => match (op, args.as_slice()) {
                (S::Vector, [x, y, z]) => {
                    let xs = self.eval_scalar_expr(stmts, indent, x);
                    let ys = self.eval_scalar_expr(stmts, indent, y);
                    let zs = self.eval_scalar_expr(stmts, indent, z);
                    let out = self.alloc_vec3_names();
                    writeln!(
                        stmts,
                        "{indent}local {}, {}, {} = {xs}, {ys}, {zs}",
                        out[0], out[1], out[2]
                    )
                    .unwrap();
                    if !(is_trivially_finite_scalar(x)
                        && is_trivially_finite_scalar(y)
                        && is_trivially_finite_scalar(z))
                    {
                        self.emit_finite_check3(stmts, indent, &out);
                    }
                    Some(out)
                }
                (S::Position | S::RightVector | S::UpVector | S::LookVector, [cf]) => {
                    let cf_s = self.eval_scalar_expr(stmts, indent, cf);
                    let tmp = self.alloc_vec3_tmp();
                    writeln!(stmts, "{indent}local {tmp} = {cf_s}").unwrap();
                    let xyz = match op {
                        S::Position => [format!("{tmp}[1]"), format!("{tmp}[2]"), format!("{tmp}[3]")],
                        S::RightVector => [format!("{tmp}[4]"), format!("{tmp}[7]"), format!("{tmp}[10]")],
                        S::UpVector => [format!("{tmp}[5]"), format!("{tmp}[8]"), format!("{tmp}[11]")],
                        S::LookVector => [format!("(-{tmp}[6])"), format!("(-{tmp}[9])"), format!("(-{tmp}[12])")],
                        _ => unreachable!(),
                    };
                    Some(xyz)
                }
                (S::Add | S::Delta, [a, b]) => {
                    let [ax, ay, az] = self.emit_vec3_components_any(stmts, indent, a);
                    let [bx, by, bz] = self.emit_vec3_components_any(stmts, indent, b);
                    let sym = if *op == S::Add { "+" } else { "-" };
                    let out = self.alloc_vec3_names();
                    writeln!(
                        stmts,
                        "{indent}local {}, {}, {} = {ax} {sym} {bx}, {ay} {sym} {by}, {az} {sym} {bz}",
                        out[0], out[1], out[2]
                    )
                    .unwrap();
                    self.emit_finite_check3(stmts, indent, &out);
                    Some(out)
                }
                (S::Scale, [v, s]) => {
                    let [vx, vy, vz] = self.emit_vec3_components_any(stmts, indent, v);
                    let s_expr = self.eval_scalar_expr(stmts, indent, s);
                    let s_atom = if is_simple_atom(&s_expr) {
                        s_expr
                    } else {
                        let tmp = self.alloc_vec3_tmp();
                        writeln!(stmts, "{indent}local {tmp} = {s_expr}").unwrap();
                        tmp
                    };
                    let out = self.alloc_vec3_names();
                    writeln!(
                        stmts,
                        "{indent}local {}, {}, {} = {vx} * {s_atom}, {vy} * {s_atom}, {vz} * {s_atom}",
                        out[0], out[1], out[2]
                    )
                    .unwrap();
                    self.emit_finite_check3(stmts, indent, &out);
                    Some(out)
                }
                (S::Cross, [a, b]) => {
                    let [ax, ay, az] = self.emit_vec3_components_any(stmts, indent, a);
                    let [bx, by, bz] = self.emit_vec3_components_any(stmts, indent, b);
                    let out = self.alloc_vec3_names();
                    writeln!(
                        stmts,
                        "{indent}local {}, {}, {} = {ay} * {bz} - {az} * {by}, {az} * {bx} - {ax} * {bz}, {ax} * {by} - {ay} * {bx}",
                        out[0], out[1], out[2]
                    )
                    .unwrap();
                    self.emit_finite_check3(stmts, indent, &out);
                    Some(out)
                }
                (S::LerpVector, [a, b, t]) => {
                    let [ax, ay, az] = self.emit_vec3_components_any(stmts, indent, a);
                    let [bx, by, bz] = self.emit_vec3_components_any(stmts, indent, b);
                    let t_expr = self.eval_scalar_expr(stmts, indent, t);
                    let t_atom = if is_simple_atom(&t_expr) {
                        t_expr
                    } else {
                        let tmp = self.alloc_vec3_tmp();
                        writeln!(stmts, "{indent}local {tmp} = {t_expr}").unwrap();
                        tmp
                    };
                    let out = self.alloc_vec3_names();
                    writeln!(
                        stmts,
                        "{indent}local {}, {}, {} = {ax} + ({bx} - {ax}) * {t_atom}, {ay} + ({by} - {ay}) * {t_atom}, {az} + ({bz} - {az}) * {t_atom}",
                        out[0], out[1], out[2]
                    )
                    .unwrap();
                    self.emit_finite_check3(stmts, indent, &out);
                    Some(out)
                }
                (
                    S::DirectionToLocal
                    | S::DirectionToWorld
                    | S::PointToLocal
                    | S::PointToWorld,
                    [cf, v],
                ) => {
                    let p = if let Some(name) = self.simple_cframe_name(cf) {
                        name
                    } else {
                        let cf_s = self.eval_scalar_expr(stmts, indent, cf);
                        let tmp = self.alloc_vec3_tmp();
                        writeln!(stmts, "{indent}local {tmp} = {cf_s}").unwrap();
                        tmp
                    };
                    let [vx, vy, vz] = self.emit_vec3_components_any(stmts, indent, v);
                    let [x, y, z] = if *op == S::PointToLocal {
                        let d = self.alloc_vec3_names();
                        writeln!(
                            stmts,
                            "{indent}local {}, {}, {} = {vx} - {p}[1], {vy} - {p}[2], {vz} - {p}[3]",
                            d[0], d[1], d[2]
                        )
                        .unwrap();
                        d
                    } else {
                        [vx, vy, vz]
                    };
                    let out = self.alloc_vec3_names();
                    match op {
                        S::DirectionToLocal | S::PointToLocal => {
                            writeln!(
                                stmts,
                                "{indent}local {}, {}, {} = {p}[4] * {x} + {p}[7] * {y} + {p}[10] * {z}, {p}[5] * {x} + {p}[8] * {y} + {p}[11] * {z}, {p}[6] * {x} + {p}[9] * {y} + {p}[12] * {z}",
                                out[0], out[1], out[2]
                            )
                            .unwrap();
                        }
                        S::DirectionToWorld => {
                            writeln!(
                                stmts,
                                "{indent}local {}, {}, {} = {p}[4] * {x} + {p}[5] * {y} + {p}[6] * {z}, {p}[7] * {x} + {p}[8] * {y} + {p}[9] * {z}, {p}[10] * {x} + {p}[11] * {y} + {p}[12] * {z}",
                                out[0], out[1], out[2]
                            )
                            .unwrap();
                        }
                        S::PointToWorld => {
                            writeln!(
                                stmts,
                                "{indent}local {}, {}, {} = {p}[4] * {x} + {p}[5] * {y} + {p}[6] * {z} + {p}[1], {p}[7] * {x} + {p}[8] * {y} + {p}[9] * {z} + {p}[2], {p}[10] * {x} + {p}[11] * {y} + {p}[12] * {z} + {p}[3]",
                                out[0], out[1], out[2]
                            )
                            .unwrap();
                        }
                        _ => unreachable!(),
                    }
                    self.emit_finite_check3(stmts, indent, &out);
                    Some(out)
                }
                _ => None,
            },
            ExprKind::Call(n, args) => {
                // 1. Trivial inline fn returning Vector3 (e.g. `abs_vec`).
                if let Some(xyz) = self.emit_inline_vec3_call(stmts, indent, n, args) {
                    return Some(xyz);
                }
                // 2. Scalarized `return_vec3` local function call.
                if !(self.checked_caller && self.checked_returns.contains(&n.text))
                    && !self.direct_inout_fns.contains_key(&n.text)
                {
                    if let Some(sig) = self.scalar_vec3_fns.get(&n.text).cloned() {
                        if sig.return_vec3 {
                            let flat_args = self.emit_scalar_vec3_args(stmts, indent, args, &sig);
                            self.used_local_fns.insert(n.text.clone());
                            let out = self.alloc_vec3_names();
                            writeln!(
                                stmts,
                                "{indent}local {}, {}, {} = f_{}({})",
                                out[0],
                                out[1],
                                out[2],
                                n.text,
                                flat_args.join(", ")
                            )
                            .unwrap();
                            return Some(out);
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    pub(super) fn emit_vec3_components_any(
        &mut self,
        stmts: &mut String,
        indent: &str,
        e: &Expr,
    ) -> [String; 3] {
        if let Some(xyz) = self.emit_vec3_components(stmts, indent, e) {
            return xyz;
        }
        let val = self.eval_scalar_expr(stmts, indent, e);
        let tmp = self.alloc_vec3_tmp();
        writeln!(stmts, "{indent}local {tmp} = {val}").unwrap();
        [
            format!("{tmp}[1]"),
            format!("{tmp}[2]"),
            format!("{tmp}[3]"),
        ]
    }

    fn emit_inline_vec3_call(
        &mut self,
        stmts: &mut String,
        indent: &str,
        name: &Name,
        args: &[Expr],
    ) -> Option<[String; 3]> {
        if !self.release || self.inline_depth >= 2 {
            return None;
        }
        let &f = self.inline_fns.get(&name.text)?;
        if f.result != Type::Spatial(spatial::Kind::Vector)
            || !self.inline_proofs.contains_key(&name.text)
            || args.len() != f.params.len()
            || args.iter().any(expr_has_inout)
        {
            return None;
        }
        let body_expr = f.body.value.as_deref()?;
        let mut new_vec3 = HashMap::new();
        let mut new_subst = HashMap::new();
        for (arg, (param, ty)) in args.iter().zip(&f.params) {
            if *ty == Type::Spatial(spatial::Kind::Vector) {
                let xyz = self.emit_vec3_components_any(stmts, indent, arg);
                new_vec3.insert(param.text.clone(), xyz);
            } else {
                let val = self.eval_scalar_expr(stmts, indent, arg);
                let atom = if is_simple_atom(&val) {
                    val
                } else {
                    let tmp = self.alloc_vec3_tmp();
                    writeln!(stmts, "{indent}local {tmp} = {val}").unwrap();
                    tmp
                };
                new_subst.insert(param.text.clone(), atom);
            }
        }
        let saved_vec3 = std::mem::replace(&mut self.vec3_locals, new_vec3);
        let saved_subst = std::mem::replace(&mut self.param_subst, new_subst);
        let saved_inout = std::mem::take(&mut self.inout);
        let saved_mutable = std::mem::take(&mut self.mutable);
        let saved_unfrozen = std::mem::take(&mut self.unfrozen_locals);
        let saved_frozen = std::mem::take(&mut self.frozen_locals);
        let fn_proofs = self.inline_proofs.remove(&name.text).unwrap();
        let prev_proofs = std::mem::replace(&mut self.proofs, fn_proofs);
        self.inline_depth += 1;
        let out = self.emit_vec3_components(stmts, indent, body_expr);
        self.inline_depth -= 1;
        let fn_proofs = std::mem::replace(&mut self.proofs, prev_proofs);
        self.inline_proofs.insert(name.text.clone(), fn_proofs);
        self.vec3_locals = saved_vec3;
        self.param_subst = saved_subst;
        self.inout = saved_inout;
        self.mutable = saved_mutable;
        self.unfrozen_locals = saved_unfrozen;
        self.frozen_locals = saved_frozen;
        out
    }

    pub(super) fn emit_scalar_vec3_args(
        &mut self,
        stmts: &mut String,
        indent: &str,
        args: &[Expr],
        sig: &ScalarVec3Sig,
    ) -> Vec<String> {
        let mut flat = Vec::with_capacity(args.len() + 6);
        let last_non_inline = args
            .iter()
            .zip(&sig.param_vec3)
            .enumerate()
            .filter(|(_, (arg, &is_v3))| is_v3 && self.emit_vec3_inline(arg).is_none())
            .map(|(i, _)| i)
            .next_back();
        for (i, (arg, &is_v3)) in args.iter().zip(&sig.param_vec3).enumerate() {
            if is_v3 {
                let [x, y, z] = self.emit_vec3_components_any(stmts, indent, arg);
                flat.push(x);
                flat.push(y);
                flat.push(z);
            } else {
                let val = self.eval_scalar_expr(stmts, indent, arg);
                if last_non_inline.is_some_and(|last| i < last) && !self.is_cheap_pure(arg) {
                    let tmp = self.alloc_vec3_tmp();
                    writeln!(stmts, "{indent}local {tmp} = {val}").unwrap();
                    flat.push(tmp);
                } else {
                    flat.push(val);
                }
            }
        }
        flat
    }

    /// Emits `Statement::Let` or `Statement::Var` of `Vector3` into 3 scalar `number`
    /// locals when eligible for SROA.
    pub(super) fn emit_vec3_let(
        &mut self,
        out: &mut String,
        indent: &str,
        n: &Name,
        e: &Expr,
        is_var: bool,
    ) -> bool {
        if !self.sroa_enabled
            || !is_vec3_ty(e.ty)
            || self.non_sroa_vec3.contains(&n.text)
            || self.is_liftable_value(e, false)
        {
            return false;
        }
        let mut pre = String::new();
        let Some([rx, ry, rz]) = self.emit_vec3_components(&mut pre, indent, e) else {
            return false;
        };
        out.push_str(&pre);
        if is_var {
            self.mutable.insert(n.text.clone());
        } else {
            self.mutable.remove(&n.text);
        }
        self.mutable_arrays.remove(&n.text);
        self.unfrozen_locals.remove(&n.text);
        self.frozen_locals.remove(&n.text);
        let can_reuse = !is_var
            && !pre.is_empty()
            && rx.starts_with("_v3x")
            && !self.vec3_locals.values().any(|v| v[0] == rx);
        let names = if can_reuse {
            [rx, ry, rz]
        } else {
            let names = self.alloc_vec3_names();
            writeln!(
                out,
                "{indent}local {}: number, {}: number, {}: number = {rx}, {ry}, {rz}",
                names[0], names[1], names[2]
            )
            .unwrap();
            names
        };
        self.vec3_locals.insert(n.text.clone(), names);
        true
    }

    /// Emits `Statement::Assign` to a scalarized `var: Vector3` local.
    pub(super) fn emit_vec3_assign(
        &mut self,
        out: &mut String,
        indent: &str,
        place: &Place,
        e: &Expr,
        stmt_mode: BlockMode,
    ) -> bool {
        if !place.fields.is_empty() {
            return false;
        }
        let Some([bx, by, bz]) = self.vec3_locals.get(&place.root.text).cloned() else {
            return false;
        };
        self.frozen_locals.remove(&place.root.text);
        self.unfrozen_locals.remove(&place.root.text);
        if self.is_liftable_value(e, false) {
            let tmp = self.alloc_vec3_tmp();
            let inner = format!("{indent}  ");
            writeln!(out, "{indent}do").unwrap();
            writeln!(
                out,
                "{inner}local {tmp}: {}",
                e.ty.unwrap().annotation(self.applied)
            )
            .unwrap();
            self.emit_value_to(out, &inner, e, stmt_mode, ValueTarget::Assign(&tmp));
            writeln!(out, "{inner}{bx}, {by}, {bz} = {tmp}[1], {tmp}[2], {tmp}[3]").unwrap();
            writeln!(out, "{indent}end").unwrap();
            return true;
        }
        let mut pre = String::new();
        let [rx, ry, rz] = self.emit_vec3_components_any(&mut pre, indent, e);
        out.push_str(&pre);
        writeln!(out, "{indent}{bx}, {by}, {bz} = {rx}, {ry}, {rz}").unwrap();
        true
    }

    /// Emits `return` of a `Vector3` inside a `return_vec3` function.
    pub(super) fn emit_vec3_return(
        &mut self,
        out: &mut String,
        indent: &str,
        e: &Expr,
        wrapped_do: bool,
    ) {
        let mut pre = String::new();
        let ret_kw = if wrapped_do { "do return" } else { "return" };
        let ret_end = if wrapped_do { " end" } else { "" };
        if let ExprKind::Call(n, args) = &e.kind {
            if !(self.checked_caller && self.checked_returns.contains(&n.text))
                && !self.direct_inout_fns.contains_key(&n.text)
            {
                if let Some(sig) = self.scalar_vec3_fns.get(&n.text).cloned() {
                    if sig.return_vec3 {
                        let flat_args = self.emit_scalar_vec3_args(&mut pre, indent, args, &sig);
                        self.used_local_fns.insert(n.text.clone());
                        out.push_str(&pre);
                        writeln!(
                            out,
                            "{indent}{ret_kw} f_{}({}){ret_end}",
                            n.text,
                            flat_args.join(", ")
                        )
                        .unwrap();
                        return;
                    }
                }
            }
        }
        let [rx, ry, rz] = self.emit_vec3_components_any(&mut pre, indent, e);
        out.push_str(&pre);
        writeln!(out, "{indent}{ret_kw} {rx}, {ry}, {rz}{ret_end}").unwrap();
    }

    /// Emits a call to a `scalar_vec3_fns` function in expression position.
    pub(super) fn emit_scalar_vec3_call(
        &mut self,
        n: &Name,
        args: &[Expr],
        ret_ty: Type,
    ) -> Option<String> {
        if (self.checked_caller && self.checked_returns.contains(&n.text))
            || self.direct_inout_fns.contains_key(&n.text)
        {
            return None;
        }
        let sig = self.scalar_vec3_fns.get(&n.text)?.clone();
        let all_inline = args.iter().zip(&sig.param_vec3).all(|(arg, &is_v3)| {
            !is_v3 || self.emit_vec3_inline(arg).is_some()
        });
        if all_inline {
            let mut flat = Vec::with_capacity(args.len() + 6);
            for (arg, &is_v3) in args.iter().zip(&sig.param_vec3) {
                if is_v3 {
                    let [x, y, z] = self.emit_vec3_inline(arg).unwrap();
                    flat.push(x);
                    flat.push(y);
                    flat.push(z);
                } else {
                    flat.push(self.expr(arg));
                }
            }
            self.used_local_fns.insert(n.text.clone());
            let call = format!("f_{}({})", n.text, flat.join(", "));
            if sig.return_vec3 {
                self.need_spatial_helpers.insert("sp_vec_raw");
                return Some(format!("sp_vec_raw({call})"));
            }
            return Some(call);
        }
        if let Some((indent, mut pre_buf)) = self.vec3_pre.take() {
            let flat = self.emit_scalar_vec3_args(&mut pre_buf, &indent, args, &sig);
            self.vec3_pre = Some((indent, pre_buf));
            self.used_local_fns.insert(n.text.clone());
            let call = format!("f_{}({})", n.text, flat.join(", "));
            if sig.return_vec3 {
                self.need_spatial_helpers.insert("sp_vec_raw");
                return Some(format!("sp_vec_raw({call})"));
            }
            return Some(call);
        }
        // Conditional / non-statement expression fallback: small IIFE.
        let mut local_pre = String::new();
        let flat = self.emit_scalar_vec3_args(&mut local_pre, "  ", args, &sig);
        self.used_local_fns.insert(n.text.clone());
        let call = format!("f_{}({})", n.text, flat.join(", "));
        let ann = ret_ty.annotation(self.applied);
        if sig.return_vec3 {
            self.need_spatial_helpers.insert("sp_vec_raw");
            Some(format!(
                "(function(): {ann}\n{local_pre}  return sp_vec_raw({call})\nend)()"
            ))
        } else {
            Some(format!(
                "(function(): {ann}\n{local_pre}  return {call}\nend)()"
            ))
        }
    }

    /// SROA fast path for scalar-returning spatial ops (`X`/`Y`/`Z`, `Dot`,
    /// `Magnitude`, `Distance`) consuming `vec3_locals` / decomposed `Vector3`s
    /// with zero table allocation.
    pub(super) fn emit_spatial_op_sroa(
        &mut self,
        op: spatial::Op,
        args: &[Expr],
    ) -> Option<String> {
        if !self.sroa_enabled {
            return None;
        }
        use spatial::Op as S;
        let err = if self.release {
            "\"R0001\""
        } else {
            "\"R0001: nonfinite spatial component\""
        };
        match (op, args) {
            (S::X | S::Y | S::Z, [v]) => {
                let comp = match op {
                    S::X => 0,
                    S::Y => 1,
                    _ => 2,
                };
                let xyz = self.emit_vec3_inline(v)?;
                Some(xyz[comp].clone())
            }
            (S::Dot, [a, b]) => {
                if let (Some([ax, ay, az]), Some([bx, by, bz])) =
                    (self.emit_vec3_inline(a), self.emit_vec3_inline(b))
                {
                    if let Some((indent, mut pre_buf)) = self.vec3_pre.take() {
                        let tmp = self.alloc_vec3_tmp();
                        writeln!(
                            pre_buf,
                            "{indent}local {tmp} = {ax} * {bx} + {ay} * {by} + {az} * {bz}"
                        )
                        .unwrap();
                        writeln!(pre_buf, "{indent}if {tmp} - {tmp} ~= 0 then error({err}, 0) end")
                            .unwrap();
                        self.vec3_pre = Some((indent, pre_buf));
                        return Some(tmp);
                    }
                    self.need_spatial_helpers.insert("sp_dot3");
                    return Some(format!("sp_dot3({ax}, {ay}, {az}, {bx}, {by}, {bz})"));
                }
                if let Some((indent, mut pre_buf)) = self.vec3_pre.take() {
                    let [ax, ay, az] = self.emit_vec3_components_any(&mut pre_buf, &indent, a);
                    let [bx, by, bz] = self.emit_vec3_components_any(&mut pre_buf, &indent, b);
                    let tmp = self.alloc_vec3_tmp();
                    writeln!(
                        pre_buf,
                        "{indent}local {tmp} = {ax} * {bx} + {ay} * {by} + {az} * {bz}"
                    )
                    .unwrap();
                    writeln!(pre_buf, "{indent}if {tmp} - {tmp} ~= 0 then error({err}, 0) end")
                        .unwrap();
                    self.vec3_pre = Some((indent, pre_buf));
                    return Some(tmp);
                }
                None
            }
            (S::Magnitude, [v]) => {
                if let ExprKind::Engine(engine::Operation::Spatial(S::Delta), d_args) = &v.kind {
                    if let [a, b] = d_args.as_slice() {
                        return self.emit_spatial_op_sroa(S::Distance, &[a.clone(), b.clone()]);
                    }
                }
                if let Some([x, y, z]) = self.emit_vec3_inline(v) {
                    if let Some((indent, mut pre_buf)) = self.vec3_pre.take() {
                        let tmp = self.alloc_vec3_tmp();
                        writeln!(
                            pre_buf,
                            "{indent}local {tmp} = math.sqrt({x} * {x} + {y} * {y} + {z} * {z})"
                        )
                        .unwrap();
                        writeln!(pre_buf, "{indent}if {tmp} - {tmp} ~= 0 then error({err}, 0) end")
                            .unwrap();
                        self.vec3_pre = Some((indent, pre_buf));
                        return Some(tmp);
                    }
                    self.need_spatial_helpers.insert("sp_mag3");
                    return Some(format!("sp_mag3({x}, {y}, {z})"));
                }
                if let Some((indent, mut pre_buf)) = self.vec3_pre.take() {
                    let [x, y, z] = self.emit_vec3_components_any(&mut pre_buf, &indent, v);
                    let tmp = self.alloc_vec3_tmp();
                    writeln!(
                        pre_buf,
                        "{indent}local {tmp} = math.sqrt({x} * {x} + {y} * {y} + {z} * {z})"
                    )
                    .unwrap();
                    writeln!(pre_buf, "{indent}if {tmp} - {tmp} ~= 0 then error({err}, 0) end")
                        .unwrap();
                    self.vec3_pre = Some((indent, pre_buf));
                    return Some(tmp);
                }
                None
            }
            (S::Distance, [a, b]) => {
                if let (Some([ax, ay, az]), Some([bx, by, bz])) =
                    (self.emit_vec3_inline(a), self.emit_vec3_inline(b))
                {
                    if let Some((indent, mut pre_buf)) = self.vec3_pre.take() {
                        let d = self.alloc_vec3_names();
                        let tmp = self.alloc_vec3_tmp();
                        writeln!(
                            pre_buf,
                            "{indent}local {}, {}, {} = {ax} - {bx}, {ay} - {by}, {az} - {bz}",
                            d[0], d[1], d[2]
                        )
                        .unwrap();
                        writeln!(
                            pre_buf,
                            "{indent}local {tmp} = math.sqrt({0} * {0} + {1} * {1} + {2} * {2})",
                            d[0], d[1], d[2]
                        )
                        .unwrap();
                        writeln!(pre_buf, "{indent}if {tmp} - {tmp} ~= 0 then error({err}, 0) end")
                            .unwrap();
                        self.vec3_pre = Some((indent, pre_buf));
                        return Some(tmp);
                    }
                    self.need_spatial_helpers.insert("sp_dist3");
                    return Some(format!("sp_dist3({ax}, {ay}, {az}, {bx}, {by}, {bz})"));
                }
                if let Some((indent, mut pre_buf)) = self.vec3_pre.take() {
                    let [ax, ay, az] = self.emit_vec3_components_any(&mut pre_buf, &indent, a);
                    let [bx, by, bz] = self.emit_vec3_components_any(&mut pre_buf, &indent, b);
                    let d = self.alloc_vec3_names();
                    let tmp = self.alloc_vec3_tmp();
                    writeln!(
                        pre_buf,
                        "{indent}local {}, {}, {} = {ax} - {bx}, {ay} - {by}, {az} - {bz}",
                        d[0], d[1], d[2]
                    )
                    .unwrap();
                    writeln!(
                        pre_buf,
                        "{indent}local {tmp} = math.sqrt({0} * {0} + {1} * {1} + {2} * {2})",
                        d[0], d[1], d[2]
                    )
                    .unwrap();
                    writeln!(pre_buf, "{indent}if {tmp} - {tmp} ~= 0 then error({err}, 0) end")
                        .unwrap();
                    self.vec3_pre = Some((indent, pre_buf));
                    return Some(tmp);
                }
                None
            }
            _ => None,
        }
    }
}
