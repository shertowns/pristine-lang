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
            scalar_fns.get(&n.text).is_some_and(|sig| sig.return_vec3)
                || inline_fns
                    .get(&n.text)
                    .is_some_and(|f| f.result == Type::Spatial(spatial::Kind::Vector))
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

        fn visit_child(&mut self, child: AstChild<'_>) {
            match child {
                AstChild::Expr(e) => self.visit_expr(e),
                AstChild::Block(b) => self.visit_block(b, false),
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
                _ => s.for_each_child(|c| self.visit_child(c)),
            }
        }

        /// Visits an expression whose `Vector3` value is consumed scalarized
        /// (does NOT mark a bare `Name` as boxed-used).
        fn visit_vec3_consumed(&mut self, e: &Expr) {
            use spatial::Op as S;
            match &e.kind {
                ExprKind::Name(_) => {}
                ExprKind::Engine(engine::Operation::Spatial(op), args) => {
                    match (op, args.as_slice()) {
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
                    }
                }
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
                _ => e.for_each_child(|c| self.visit_child(c)),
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
            engine::Operation::Spatial(spatial::Op::X | spatial::Op::Y | spatial::Op::Z),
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

/// True if `e` is a compile-time constant literal that cannot trap, cannot have
/// side effects, and cannot be mutated by a later `inout` sibling operand.
pub(super) fn is_const_literal(e: &Expr) -> bool {
    matches!(
        e.kind,
        ExprKind::Int(_)
            | ExprKind::Number(_)
            | ExprKind::Bool(_)
            | ExprKind::String(_)
            | ExprKind::Unit
            | ExprKind::RobloxEnum(..)
            | ExprKind::Asset(..)
    )
}

impl Emitter<'_> {
    // Decomposing a vector replaces one local with three.
    pub(super) fn vec3_local_budget(&self) -> usize {
        (self.spare_locals / 2).min(40)
    }

    /// A sibling's spatial prelude may run before this operand is read.
    /// Even a pure read is unsafe to postpone if the sibling can assign
    /// to the same local, for example through an inout call.
    pub(super) fn can_delay(&self, e: &Expr) -> bool {
        use ExprKind::*;
        match &e.kind {
            Int(_) | Bool(_) | String(_) | Unit | RobloxEnum(..) | Asset(..) => true,
            Name(n) => !self.mutable.contains(&n.text),
            Number(v) => v.is_finite(),
            Field(x, _) | Not(x) | BitNot(x) | NumericUnary(_, x) => self.can_delay(x),
            Neg(x) => e.ty.is_some_and(|t| t.is_number()) && self.can_delay(x),
            Bin(Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::Word(_), a, b) => {
                self.can_delay(a) && self.can_delay(b)
            }
            MathOp(
                numeric::MathOp::Pi
                | numeric::MathOp::Abs
                | numeric::MathOp::Sign
                | numeric::MathOp::Min
                | numeric::MathOp::Max
                | numeric::MathOp::Atan2
                | numeric::MathOp::Clamp,
                xs,
            ) => xs.iter().all(|item| self.can_delay(item)),
            Engine(
                engine::Operation::Spatial(
                    spatial::Op::X
                    | spatial::Op::Y
                    | spatial::Op::Z
                    | spatial::Op::Position
                    | spatial::Op::RightVector
                    | spatial::Op::UpVector
                    | spatial::Op::LookVector,
                ),
                xs,
            ) => xs.iter().all(|item| self.can_delay(item)),
            _ => false,
        }
    }
}

fn indent_lines(s: &str, extra: &str) -> String {
    let mut out = String::with_capacity(s.len() + 32);
    for line in s.lines() {
        out.push_str(extra);
        out.push_str(line);
        out.push('\n');
    }
    out
}

pub(super) fn cframe_axis_components(op: spatial::Op, base: &str) -> Option<[String; 3]> {
    use spatial::Op as S;
    let (idxs, neg) = match op {
        S::Position => ([1, 2, 3], false),
        S::RightVector => ([4, 7, 10], false),
        S::UpVector => ([5, 8, 11], false),
        S::LookVector => ([6, 9, 12], true),
        _ => return None,
    };
    Some(idxs.map(|i| {
        if neg {
            format!("(-{base}[{i}])")
        } else {
            format!("{base}[{i}]")
        }
    }))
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

    #[inline(never)]
    pub(super) fn expr_no_pre(&mut self, e: &Expr) -> String {
        let saved = self.vec3_pre.take();
        let res = self.expr(e);
        self.vec3_pre = saved;
        res
    }

    pub(super) fn without_vec3_pre<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = self.vec3_pre.take();
        let res = f(self);
        self.vec3_pre = saved;
        res
    }

    #[inline(never)]
    pub(super) fn emit_exprs_ordered(&mut self, exprs: &[Expr]) -> Vec<String> {
        let mut out = Vec::with_capacity(exprs.len());
        let mut prefix_pure = true;
        for a in exprs {
            if prefix_pure {
                out.push(self.expr(a));
                prefix_pure = self.can_delay(a);
            } else {
                out.push(self.expr_no_pre(a));
            }
        }
        out
    }

    pub(super) fn snapshot_vec3(
        &mut self,
        stmts: &mut String,
        indent: &str,
        xyz: [String; 3],
    ) -> [String; 3] {
        let out = self.alloc_vec3_names();
        emitln!(
            stmts,
            "{indent}local {}, {}, {} = {}, {}, {}",
            out[0],
            out[1],
            out[2],
            xyz[0],
            xyz[1],
            xyz[2]
        );
        out
    }

    pub(super) fn with_vec3_pre<R>(
        &mut self,
        indent: &str,
        f: impl FnOnce(&mut Self) -> R,
    ) -> (String, R) {
        if !self.sroa_enabled {
            return (String::new(), f(self));
        }
        let saved = self.vec3_pre.replace((indent.to_owned(), String::new()));
        // A hoisted temporary must also own its outlined operands. The
        // surrounding expression executes after this prelude.
        let res = self.with_expression_scope(f);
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
                let base = self.simple_cframe_name(e)?;
                Some([
                    format!("{base}[1]"),
                    format!("{base}[2]"),
                    format!("{base}[3]"),
                ])
            }
            ExprKind::Engine(engine::Operation::Spatial(op), args) => match (op, args.as_slice()) {
                (S::Position | S::RightVector | S::UpVector | S::LookVector, [cf]) => {
                    cframe_axis_components(*op, &self.simple_cframe_name(cf)?)
                }
                (S::Vector, [x, y, z])
                    if [x, y, z]
                        .iter()
                        .all(|a| self.is_cheap_pure(a) && is_trivially_finite_scalar(a)) =>
                {
                    let wrap_neg = |s: String| {
                        if s.starts_with('-') {
                            format!("({s})")
                        } else {
                            s
                        }
                    };
                    Some([
                        wrap_neg(self.expr(x)),
                        wrap_neg(self.expr(y)),
                        wrap_neg(self.expr(z)),
                    ])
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

    fn spatial_err(&self) -> String {
        format!(
            "\"{}\"",
            err_msg(
                self.release && !self.model_trace,
                "R0001",
                "nonfinite spatial component"
            )
        )
    }

    fn emit_finite_check3(&self, stmts: &mut String, indent: &str, xyz: &[String; 3]) {
        let [x, y, z] = xyz;
        let err = self.spatial_err();
        emitln!(stmts, "{indent}if {x} - {x} ~= 0 or {y} - {y} ~= 0 or {z} - {z} ~= 0 then error({err}, 0) end");
    }

    fn eval_scalar_expr(&mut self, stmts: &mut String, indent: &str, e: &Expr) -> String {
        let (pre, val) = self.with_vec3_pre(indent, |this| this.expr(e));
        stmts.push_str(&pre);
        val
    }

    fn spill_if_complex(&mut self, stmts: &mut String, indent: &str, expr: String) -> String {
        if is_simple_atom(&expr) {
            expr
        } else {
            let tmp = self.alloc_vec3_tmp();
            emitln!(stmts, "{indent}local {tmp} = {expr}");
            tmp
        }
    }

    fn spill_tmp(&mut self, stmts: &mut String, indent: &str, expr: &str) -> String {
        let tmp = self.alloc_vec3_tmp();
        emitln!(stmts, "{indent}local {tmp} = {expr}");
        tmp
    }

    // Scalarizing a single long expression can leave hundreds of temporary
    // coordinates live even if the source declares only one local. Fall back
    // to boxed operations (which use the normal expression budget) first.
    pub(super) fn large_vector_tree(&self, exprs: &[Expr]) -> bool {
        use std::ops::ControlFlow;
        let mut budget = self
            .vec3_local_budget()
            .saturating_sub(self.vec3_locals.len())
            .min(12);
        exprs.iter().any(|e| {
            e.try_walk(|node| {
                if let AstNode::Expr(value) = node {
                    // Scalar operands with their own prelude start a new
                    // expression scope but still share the caller's frame.
                    let cost = match &value.kind {
                        ExprKind::Call(n, args) => self.call_weight(n, args.len()),
                        ExprKind::Name(_) => 0,
                        _ => usize::from(is_vec3_ty(value.ty)),
                    };
                    if cost > budget {
                        return ControlFlow::Break(());
                    }
                    budget -= cost;
                }
                ControlFlow::Continue(())
            })
            .is_break()
        })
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
        if self.large_vector_tree(std::slice::from_ref(e)) {
            return None;
        }
        use spatial::Op as S;
        match &e.kind {
            ExprKind::Name(n) => {
                // Inout Vector3: read `.get()` once into a local temp.
                let tmp = self.spill_tmp(stmts, indent, &format!("v_{}.get()", n.text));
                Some([
                    format!("{tmp}[1]"),
                    format!("{tmp}[2]"),
                    format!("{tmp}[3]"),
                ])
            }
            ExprKind::Field(..) if Place::from_expr(e).is_some() => {
                let val = self.eval_scalar_expr(stmts, indent, e);
                let tmp = self.spill_tmp(stmts, indent, &val);
                Some([
                    format!("{tmp}[1]"),
                    format!("{tmp}[2]"),
                    format!("{tmp}[3]"),
                ])
            }
            ExprKind::Engine(engine::Operation::Spatial(op), args) => match (op, args.as_slice()) {
                (S::Vector, [x, y, z]) => {
                    let mut vals = Vec::with_capacity(3);
                    let mut unspilled = Vec::new();
                    for (i, a) in [x, y, z].iter().enumerate() {
                        let later_io = [x, y, z][i + 1..].iter().any(|e| expr_has_inout(e));
                        self.push_scalar_arg(stmts, indent, a, later_io, &mut vals, &mut unspilled);
                    }
                    let out = self.alloc_vec3_names();
                    emitln!(
                        stmts,
                        "{indent}local {}, {}, {} = {}, {}, {}",
                        out[0],
                        out[1],
                        out[2],
                        vals[0],
                        vals[1],
                        vals[2]
                    );
                    if ![x, y, z].iter().all(|a| is_trivially_finite_scalar(a)) {
                        self.emit_finite_check3(stmts, indent, &out);
                    }
                    Some(out)
                }
                (S::Position | S::RightVector | S::UpVector | S::LookVector, [cf]) => {
                    let cf_s = self.eval_scalar_expr(stmts, indent, cf);
                    let tmp = self.spill_tmp(stmts, indent, &cf_s);
                    cframe_axis_components(*op, &tmp)
                }
                (S::Add | S::Delta, [a, b]) => {
                    let [ax, ay, az] = self.emit_vec3_pair_lhs(stmts, indent, a, expr_has_inout(b));
                    let [bx, by, bz] = self.emit_vec3_components_any(stmts, indent, b);
                    let sym = if *op == S::Add { "+" } else { "-" };
                    let out = self.alloc_vec3_names();
                    emitln!(stmts, "{indent}local {}, {}, {} = {ax} {sym} {bx}, {ay} {sym} {by}, {az} {sym} {bz}", out[0], out[1], out[2]);
                    self.emit_finite_check3(stmts, indent, &out);
                    Some(out)
                }
                (S::Scale, [v, s]) => {
                    let [vx, vy, vz] = self.emit_vec3_pair_lhs(stmts, indent, v, expr_has_inout(s));
                    let s_expr = self.eval_scalar_expr(stmts, indent, s);
                    let s_atom = self.spill_if_complex(stmts, indent, s_expr);
                    let out = self.alloc_vec3_names();
                    emitln!(stmts, "{indent}local {}, {}, {} = {vx} * {s_atom}, {vy} * {s_atom}, {vz} * {s_atom}", out[0], out[1], out[2]);
                    self.emit_finite_check3(stmts, indent, &out);
                    Some(out)
                }
                (S::Cross, [a, b]) => {
                    let [ax, ay, az] = self.emit_vec3_pair_lhs(stmts, indent, a, expr_has_inout(b));
                    let [bx, by, bz] = self.emit_vec3_components_any(stmts, indent, b);
                    let out = self.alloc_vec3_names();
                    emitln!(stmts, "{indent}local {}, {}, {} = {ay} * {bz} - {az} * {by}, {az} * {bx} - {ax} * {bz}, {ax} * {by} - {ay} * {bx}", out[0], out[1], out[2]);
                    self.emit_finite_check3(stmts, indent, &out);
                    Some(out)
                }
                (S::LerpVector, [a, b, t]) => {
                    let t_io = expr_has_inout(t);
                    let [ax, ay, az] =
                        self.emit_vec3_pair_lhs(stmts, indent, a, expr_has_inout(b) || t_io);
                    let [bx, by, bz] = self.emit_vec3_pair_lhs(stmts, indent, b, t_io);
                    let t_expr = self.eval_scalar_expr(stmts, indent, t);
                    let t_atom = self.spill_if_complex(stmts, indent, t_expr);
                    let out = self.alloc_vec3_names();
                    emitln!(stmts, "{indent}local {}, {}, {} = {ax} + ({bx} - {ax}) * {t_atom}, {ay} + ({by} - {ay}) * {t_atom}, {az} + ({bz} - {az}) * {t_atom}", out[0], out[1], out[2]);
                    self.emit_finite_check3(stmts, indent, &out);
                    Some(out)
                }
                (
                    S::DirectionToLocal | S::DirectionToWorld | S::PointToLocal | S::PointToWorld,
                    [cf, v],
                ) => {
                    let p = if !expr_has_inout(v) {
                        self.simple_cframe_name(cf)
                    } else {
                        None
                    }
                    .unwrap_or_else(|| {
                        let cf_s = self.eval_scalar_expr(stmts, indent, cf);
                        self.spill_tmp(stmts, indent, &cf_s)
                    });
                    let [vx, vy, vz] = self.emit_vec3_components_any(stmts, indent, v);
                    let [x, y, z] = if *op == S::PointToLocal {
                        let d = self.alloc_vec3_names();
                        emitln!(stmts, "{indent}local {}, {}, {} = {vx} - {p}[1], {vy} - {p}[2], {vz} - {p}[3]", d[0], d[1], d[2]);
                        d
                    } else {
                        [vx, vy, vz]
                    };
                    let out = self.alloc_vec3_names();
                    match op {
                        S::DirectionToLocal | S::PointToLocal => emitln!(
                            stmts,
                            "{indent}local {}, {}, {} = {p}[4] * {x} + {p}[7] * {y} + {p}[10] * {z}, {p}[5] * {x} + {p}[8] * {y} + {p}[11] * {z}, {p}[6] * {x} + {p}[9] * {y} + {p}[12] * {z}",
                            out[0], out[1], out[2]
                        ),
                        S::DirectionToWorld => emitln!(
                            stmts,
                            "{indent}local {}, {}, {} = {p}[4] * {x} + {p}[5] * {y} + {p}[6] * {z}, {p}[7] * {x} + {p}[8] * {y} + {p}[9] * {z}, {p}[10] * {x} + {p}[11] * {y} + {p}[12] * {z}",
                            out[0], out[1], out[2]
                        ),
                        S::PointToWorld => emitln!(
                            stmts,
                            "{indent}local {}, {}, {} = {p}[4] * {x} + {p}[5] * {y} + {p}[6] * {z} + {p}[1], {p}[7] * {x} + {p}[8] * {y} + {p}[9] * {z} + {p}[2], {p}[10] * {x} + {p}[11] * {y} + {p}[12] * {z} + {p}[3]",
                            out[0], out[1], out[2]
                        ),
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
                if let Some(sig) = self.return_vec3_sig(n, args) {
                    let flat_args = self.emit_scalar_vec3_args(stmts, indent, args, &sig);
                    self.used_local_fns.insert(n.text.clone());
                    let out = self.alloc_vec3_names();
                    emitln!(
                        stmts,
                        "{indent}local {}, {}, {} = f_{}({})",
                        out[0],
                        out[1],
                        out[2],
                        n.text,
                        flat_args.join(", ")
                    );
                    return Some(out);
                }
                None
            }
            _ => None,
        }
    }

    fn return_vec3_sig(&self, name: &Name, args: &[Expr]) -> Option<ScalarVec3Sig> {
        // A wide call needs bounded_expr's own frame. Keep the scalar
        // calling convention but box its result on that path.
        if (self.checked_caller && self.checked_returns.contains(&name.text))
            || self.direct_inout_fns.contains_key(&name.text)
            || self.call_weight(name, args.len()) > outline::EXPR_CHUNK
        {
            return None;
        }
        let sig = self.scalar_vec3_fns.get(&name.text)?;
        (sig.return_vec3 && !self.large_vector_tree(args)).then(|| sig.clone())
    }

    fn emit_vec3_pair_lhs(
        &mut self,
        stmts: &mut String,
        indent: &str,
        e: &Expr,
        snapshot: bool,
    ) -> [String; 3] {
        let xyz = self.emit_vec3_components_any(stmts, indent, e);
        if snapshot {
            self.snapshot_vec3(stmts, indent, xyz)
        } else {
            xyz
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
        let tmp = self.spill_tmp(stmts, indent, &val);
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
        let mut scratch = String::new();
        let mut new_vec3 = HashMap::new();
        let mut new_subst = HashMap::new();
        for (arg, (param, ty)) in args.iter().zip(&f.params) {
            if *ty == Type::Spatial(spatial::Kind::Vector) {
                let xyz = self.emit_vec3_components_any(&mut scratch, indent, arg);
                new_vec3.insert(param.text.clone(), xyz);
            } else {
                let val = self.eval_scalar_expr(&mut scratch, indent, arg);
                let atom = self.spill_if_complex(&mut scratch, indent, val);
                new_subst.insert(param.text.clone(), atom);
            }
        }
        let out = self.with_inline_scope(&name.text, new_subst, new_vec3, |this| {
            this.emit_vec3_components(&mut scratch, indent, body_expr)
        });
        if out.is_some() {
            stmts.push_str(&scratch);
        }
        out
    }

    fn flush_unspilled(
        &mut self,
        stmts: &mut String,
        indent: &str,
        step_pre: &str,
        flat: &mut [String],
        unspilled: &mut Vec<usize>,
    ) {
        if !step_pre.is_empty() {
            for idx in unspilled.drain(..) {
                let tmp = self.spill_tmp(stmts, indent, &flat[idx]);
                flat[idx] = tmp;
            }
            stmts.push_str(step_pre);
        }
    }

    pub(super) fn push_vec3_arg(
        &mut self,
        stmts: &mut String,
        indent: &str,
        arg: &Expr,
        later_inout: bool,
        flat: &mut Vec<String>,
        unspilled: &mut Vec<usize>,
    ) {
        let mut step_pre = String::new();
        let mut xyz = self.emit_vec3_components_any(&mut step_pre, indent, arg);
        self.flush_unspilled(stmts, indent, &step_pre, flat, unspilled);
        if later_inout {
            xyz = self.snapshot_vec3(stmts, indent, xyz);
        }
        flat.extend(xyz);
    }

    pub(super) fn push_scalar_arg(
        &mut self,
        stmts: &mut String,
        indent: &str,
        arg: &Expr,
        later_inout: bool,
        flat: &mut Vec<String>,
        unspilled: &mut Vec<usize>,
    ) {
        let (step_pre, val) = self.with_vec3_pre(indent, |this| this.expr(arg));
        self.flush_unspilled(stmts, indent, &step_pre, flat, unspilled);
        if later_inout && !is_const_literal(arg) {
            let tmp = self.spill_tmp(stmts, indent, &val);
            flat.push(tmp);
        } else {
            if !self.can_delay(arg) {
                unspilled.push(flat.len());
            }
            flat.push(val);
        }
    }

    // At most one temporary per original parameter, in source order. The
    // scalar calling convention caps the expanded argument count at 100.
    // This leaves room for both the temporaries and the full argument range
    // in the call's own frame, even when every operand is a vector tree.
    pub(super) fn push_boxed_arg(
        &mut self,
        stmts: &mut String,
        indent: &str,
        arg: &Expr,
        vector: bool,
        flat: &mut Vec<String>,
    ) {
        let value = self.expr_no_pre(arg);
        let tmp = self.fresh_tmp();
        let ty = arg.ty.unwrap().annotation(self.applied);
        emitln!(stmts, "{indent}local {tmp}: {ty} = {value}");
        if vector {
            flat.extend((1..=3).map(|i| format!("{tmp}[{i}]")));
        } else {
            flat.push(tmp);
        }
    }

    pub(super) fn emit_scalar_vec3_args(
        &mut self,
        stmts: &mut String,
        indent: &str,
        args: &[Expr],
        sig: &ScalarVec3Sig,
    ) -> Vec<String> {
        let mut flat = Vec::with_capacity(args.len() + 6);
        let mut unspilled_impure = Vec::new();
        let boxed = self.large_vector_tree(args);
        for (i, (arg, &is_v3)) in args.iter().zip(&sig.param_vec3).enumerate() {
            if boxed {
                self.push_boxed_arg(stmts, indent, arg, is_v3, &mut flat);
                continue;
            }
            let later_has_inout = args[i + 1..].iter().any(expr_has_inout);
            if is_v3 {
                self.push_vec3_arg(
                    stmts,
                    indent,
                    arg,
                    later_has_inout,
                    &mut flat,
                    &mut unspilled_impure,
                );
            } else {
                self.push_scalar_arg(
                    stmts,
                    indent,
                    arg,
                    later_has_inout,
                    &mut flat,
                    &mut unspilled_impure,
                );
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
            || self.vec3_locals.len() >= self.vec3_local_budget()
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
            && pre.matches("local ").count() <= 1
            && rx.starts_with("_v3x")
            && !self.vec3_locals.values().any(|v| v[0] == rx);
        let names = if can_reuse {
            out.push_str(&pre);
            [rx, ry, rz]
        } else {
            let names = self.alloc_vec3_names();
            if pre.is_empty() {
                emitln!(
                    out,
                    "{indent}local {}: number, {}: number, {}: number = {rx}, {ry}, {rz}",
                    names[0],
                    names[1],
                    names[2]
                );
            } else {
                emitln!(
                    out,
                    "{indent}local {}: number, {}: number, {}: number",
                    names[0],
                    names[1],
                    names[2]
                );
                emitln!(out, "{indent}do");
                out.push_str(&indent_lines(&pre, "  "));
                emitln!(
                    out,
                    "{indent}  {}, {}, {} = {rx}, {ry}, {rz}",
                    names[0],
                    names[1],
                    names[2]
                );
                emitln!(out, "{indent}end");
            }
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
            emitln!(out, "{indent}do");
            emitln!(
                out,
                "{inner}local {tmp}: {}",
                e.ty.unwrap().annotation(self.applied)
            );
            self.emit_value_to(out, &inner, e, stmt_mode, ValueTarget::Assign(&tmp));
            emitln!(
                out,
                "{inner}{bx}, {by}, {bz} = {tmp}[1], {tmp}[2], {tmp}[3]"
            );
            emitln!(out, "{indent}end");
            return true;
        }
        let mut pre = String::new();
        let [rx, ry, rz] = self.emit_vec3_components_any(&mut pre, indent, e);
        if pre.is_empty() {
            emitln!(out, "{indent}{bx}, {by}, {bz} = {rx}, {ry}, {rz}");
        } else {
            emitln!(out, "{indent}do");
            out.push_str(&indent_lines(&pre, "  "));
            emitln!(out, "{indent}  {bx}, {by}, {bz} = {rx}, {ry}, {rz}");
            emitln!(out, "{indent}end");
        }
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
        let ret_indent = if wrapped_do {
            format!("{indent}  ")
        } else {
            indent.to_owned()
        };
        let ret_expr = if let ExprKind::Call(n, args) = &e.kind {
            if let Some(sig) = self.return_vec3_sig(n, args) {
                let flat_args = self.emit_scalar_vec3_args(&mut pre, &ret_indent, args, &sig);
                self.used_local_fns.insert(n.text.clone());
                format!("f_{}({})", n.text, flat_args.join(", "))
            } else {
                let [rx, ry, rz] = self.emit_vec3_components_any(&mut pre, &ret_indent, e);
                format!("{rx}, {ry}, {rz}")
            }
        } else {
            let [rx, ry, rz] = self.emit_vec3_components_any(&mut pre, &ret_indent, e);
            format!("{rx}, {ry}, {rz}")
        };
        if wrapped_do {
            if pre.is_empty() {
                emitln!(out, "{indent}do return {ret_expr} end");
            } else {
                emitln!(
                    out,
                    "{indent}do\n{pre}{ret_indent}return {ret_expr}\n{indent}end"
                );
            }
        } else {
            out.push_str(&pre);
            emitln!(out, "{indent}return {ret_expr}");
        }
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
        let all_inline = !args.iter().any(expr_has_inout)
            && args
                .iter()
                .zip(&sig.param_vec3)
                .all(|(arg, &is_v3)| !is_v3 || self.emit_vec3_inline(arg).is_some());
        let (flat, local_pre) = if all_inline {
            let mut flat = Vec::with_capacity(args.len() + 6);
            let mut prefix_pure = true;
            for (arg, &is_v3) in args.iter().zip(&sig.param_vec3) {
                if is_v3 {
                    flat.extend(self.emit_vec3_inline(arg).unwrap());
                } else if prefix_pure {
                    flat.push(self.expr(arg));
                    prefix_pure = self.can_delay(arg);
                } else {
                    flat.push(self.expr_no_pre(arg));
                }
            }
            (flat, None)
        } else if self.vec3_pre.is_some() && !self.large_vector_tree(args) {
            let (indent, mut pre_buf) = self.vec3_pre.take().unwrap();
            let flat = self.emit_scalar_vec3_args(&mut pre_buf, &indent, args, &sig);
            self.vec3_pre = Some((indent, pre_buf));
            (flat, None)
        } else {
            let mut local_pre = String::new();
            let flat = self.emit_scalar_vec3_args(&mut local_pre, "  ", args, &sig);
            (flat, Some(local_pre))
        };
        self.used_local_fns.insert(n.text.clone());
        let call = format!("f_{}({})", n.text, flat.join(", "));
        let expr = if sig.return_vec3 {
            self.need_spatial_helpers.insert("sp_vec_raw");
            format!("sp_vec_raw({call})")
        } else {
            call
        };
        Some(match local_pre {
            Some(pre) => format!(
                "(function(): {}\n{pre}  return {expr}\nend)()",
                ret_ty.annotation(self.applied)
            ),
            None => expr,
        })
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
        let err = self.spatial_err();
        match (op, args) {
            (S::X | S::Y | S::Z, [v]) => {
                let comp = match op {
                    S::X => 0,
                    S::Y => 1,
                    _ => 2,
                };
                Some(self.emit_vec3_inline(v)?[comp].clone())
            }
            (S::Dot, [a, b]) => {
                if let Some((indent, mut pre_buf)) = self.vec3_pre.take() {
                    let [ax, ay, az] =
                        self.emit_vec3_pair_lhs(&mut pre_buf, &indent, a, expr_has_inout(b));
                    let [bx, by, bz] = self.emit_vec3_components_any(&mut pre_buf, &indent, b);
                    let tmp = self.spill_tmp(
                        &mut pre_buf,
                        &indent,
                        &format!("{ax} * {bx} + {ay} * {by} + {az} * {bz}"),
                    );
                    emitln!(
                        pre_buf,
                        "{indent}if {tmp} - {tmp} ~= 0 then error({err}, 0) end"
                    );
                    self.vec3_pre = Some((indent, pre_buf));
                    return Some(tmp);
                }
                let (Some([ax, ay, az]), Some([bx, by, bz])) =
                    (self.emit_vec3_inline(a), self.emit_vec3_inline(b))
                else {
                    return None;
                };
                self.need_spatial_helpers.insert("sp_dot3");
                Some(format!("sp_dot3({ax}, {ay}, {az}, {bx}, {by}, {bz})"))
            }
            (S::Magnitude, [v]) => {
                if let ExprKind::Engine(engine::Operation::Spatial(S::Delta), d_args) = &v.kind {
                    if d_args.len() == 2 {
                        return self.emit_spatial_op_sroa(S::Distance, d_args);
                    }
                }
                if let Some((indent, mut pre_buf)) = self.vec3_pre.take() {
                    let [x, y, z] = self.emit_vec3_components_any(&mut pre_buf, &indent, v);
                    let tmp = self.spill_tmp(
                        &mut pre_buf,
                        &indent,
                        &format!("math.sqrt({x} * {x} + {y} * {y} + {z} * {z})"),
                    );
                    emitln!(
                        pre_buf,
                        "{indent}if {tmp} - {tmp} ~= 0 then error({err}, 0) end"
                    );
                    self.vec3_pre = Some((indent, pre_buf));
                    return Some(tmp);
                }
                let [x, y, z] = self.emit_vec3_inline(v)?;
                self.need_spatial_helpers.insert("sp_mag3");
                Some(format!("sp_mag3({x}, {y}, {z})"))
            }
            (S::Distance, [a, b]) => {
                if let Some((indent, mut pre_buf)) = self.vec3_pre.take() {
                    let [ax, ay, az] =
                        self.emit_vec3_pair_lhs(&mut pre_buf, &indent, a, expr_has_inout(b));
                    let [bx, by, bz] = self.emit_vec3_components_any(&mut pre_buf, &indent, b);
                    let d = self.alloc_vec3_names();
                    emitln!(
                        pre_buf,
                        "{indent}local {}, {}, {} = {ax} - {bx}, {ay} - {by}, {az} - {bz}",
                        d[0],
                        d[1],
                        d[2]
                    );
                    let tmp = self.spill_tmp(
                        &mut pre_buf,
                        &indent,
                        &format!(
                            "math.sqrt({0} * {0} + {1} * {1} + {2} * {2})",
                            d[0], d[1], d[2]
                        ),
                    );
                    emitln!(
                        pre_buf,
                        "{indent}if {tmp} - {tmp} ~= 0 then error({err}, 0) end"
                    );
                    self.vec3_pre = Some((indent, pre_buf));
                    return Some(tmp);
                }
                let (Some([ax, ay, az]), Some([bx, by, bz])) =
                    (self.emit_vec3_inline(a), self.emit_vec3_inline(b))
                else {
                    return None;
                };
                self.need_spatial_helpers.insert("sp_dist3");
                Some(format!("sp_dist3({ax}, {ay}, {az}, {bx}, {by}, {bz})"))
            }
            _ => None,
        }
    }
}
