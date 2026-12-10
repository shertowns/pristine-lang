use super::*;

pub(super) fn wrap_base(s: &str) -> String {
    let simple = !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.');
    if simple {
        s.to_owned()
    } else {
        format!("({s})")
    }
}

pub(super) fn is_single_call_or_grouped(s: &str, prefix: &str) -> bool {
    let Some(rest) = s.strip_prefix(prefix) else { return false };
    if !rest.starts_with('(') {
        return false;
    }
    let mut depth = 0i32;
    for (i, b) in rest.bytes().enumerate() {
        if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
            if depth == 0 {
                return i + 1 == rest.len();
            }
        }
    }
    false
}

pub(super) fn wrap_term(s: &str) -> String {
    let simple = !s.is_empty()
        && (s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
            || is_single_call_or_grouped(s, "chk_i")
            || is_single_call_or_grouped(s, ""));
    if simple {
        s.to_owned()
    } else {
        format!("({s})")
    }
}

fn block_has_free_names(block: &Block, bound: &HashSet<String>) -> bool {
    let mut scope = bound.clone();
    for s in &block.statements {
        match s {
            Statement::Let(n, _, e) | Statement::Var(n, _, e) | Statement::PayloadLet(n, e) => {
                if expr_has_free_names(e, &scope) {
                    return true;
                }
                scope.insert(n.text.clone());
            }
            Statement::LetTuple(ns, e) => {
                if expr_has_free_names(e, &scope) {
                    return true;
                }
                for n in ns {
                    scope.insert(n.text.clone());
                }
            }
            Statement::Assign(p, e) => {
                if !scope.contains(&p.root.text) || expr_has_free_names(e, &scope) {
                    return true;
                }
            }
            Statement::Discard(e) | Statement::Assert(e) => {
                if expr_has_free_names(e, &scope) {
                    return true;
                }
            }
            Statement::MapSet(p, k, v, _) => {
                if !scope.contains(&p.root.text)
                    || expr_has_free_names(k, &scope)
                    || expr_has_free_names(v, &scope)
                {
                    return true;
                }
            }
            Statement::MapRemove(p, k, _) => {
                if !scope.contains(&p.root.text) || expr_has_free_names(k, &scope) {
                    return true;
                }
            }
            Statement::ArraySet(p, i, v) | Statement::IndexSet(p, i, v) => {
                if !scope.contains(&p.root.text)
                    || expr_has_free_names(i, &scope)
                    || expr_has_free_names(v, &scope)
                {
                    return true;
                }
            }
            Statement::If(binding, c, a, b) => {
                if expr_has_free_names(c, &scope) || block_has_free_names(b, &scope) {
                    return true;
                }
                let mut yes_scope = scope.clone();
                if let Some(n) = binding {
                    yes_scope.insert(n.text.clone());
                }
                if block_has_free_names(a, &yes_scope) {
                    return true;
                }
            }
            Statement::ForArray(n, src, body) | Statement::ForSet(n, src, body, _) => {
                if expr_has_free_names(src, &scope) {
                    return true;
                }
                let mut inner = scope.clone();
                inner.insert(n.text.clone());
                if block_has_free_names(body, &inner) {
                    return true;
                }
            }
            Statement::ForMap(k, v, src, body) => {
                if expr_has_free_names(src, &scope) {
                    return true;
                }
                let mut inner = scope.clone();
                inner.insert(k.text.clone());
                inner.insert(v.text.clone());
                if block_has_free_names(body, &inner) {
                    return true;
                }
            }
            Statement::ForRange(n, lo, hi, body) => {
                if expr_has_free_names(lo, &scope) || expr_has_free_names(hi, &scope) {
                    return true;
                }
                let mut inner = scope.clone();
                inner.insert(n.text.clone());
                if block_has_free_names(body, &inner) {
                    return true;
                }
            }
            Statement::WhileBounded(cond, bound_e, body) => {
                if expr_has_free_names(cond, &scope)
                    || expr_has_free_names(bound_e, &scope)
                    || block_has_free_names(body, &scope)
                {
                    return true;
                }
            }
            Statement::Defer(_, body, _) => {
                if block_has_free_names(body, &scope) {
                    return true;
                }
            }
            _ => return true,
        }
    }
    block
        .value
        .as_deref()
        .is_some_and(|e| expr_has_free_names(e, &scope))
}

fn expr_has_free_names(e: &Expr, bound: &HashSet<String>) -> bool {
    use ExprKind::*;
    match &e.kind {
        Name(n) => !bound.contains(&n.text),
        Inout(p) => !bound.contains(&p.root.text),
        Int(_) | Number(_) | Bool(_) | String(_) | Unit | FunctionValue(_) | EmptyMap
        | EmptySet | RobloxEnum(..) | Asset(..) | Scene(_) | LoopExit(_) | Return(None) => false,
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
        | JsonEncode(x)
        | JsonDecode(_, _, x)
        | OptionBlock(x) => expr_has_free_names(x, bound),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b)
        | ProfileScope(a, b) => expr_has_free_names(a, bound) || expr_has_free_names(b, bound),
        Array(xs)
        | Tuple(xs)
        | Call(_, xs)
        | Bracket(_, xs)
        | Engine(_, xs)
        | Variant(_, xs)
        | Instantiate(_, _, _, xs)
        | Primitive(_, xs)
        | MathOp(_, xs)
        | StringOp(_, xs) => xs.iter().any(|x| expr_has_free_names(x, bound)),
        Method(base, _, args) | Invoke(base, args) => {
            expr_has_free_names(base, bound) || args.iter().any(|a| expr_has_free_names(a, bound))
        }
        Construct(_, _, fields, base) => {
            fields.iter().any(|(_, v)| expr_has_free_names(v, bound))
                || base
                    .as_deref()
                    .is_some_and(|b| expr_has_free_names(b, bound))
        }
        Block(b) => block_has_free_names(b, bound),
        If(c, a, b) => {
            expr_has_free_names(c, bound)
                || block_has_free_names(a, bound)
                || block_has_free_names(b, bound)
        }
        IfLet(n, c, a, b) => {
            if expr_has_free_names(c, bound) || block_has_free_names(b, bound) {
                return true;
            }
            let mut yes = bound.clone();
            yes.insert(n.text.clone());
            block_has_free_names(a, &yes)
        }
        Match(v, arms) => {
            if expr_has_free_names(v, bound) {
                return true;
            }
            for arm in arms {
                let mut inner = bound.clone();
                for b in &arm.bindings {
                    inner.insert(b.text.clone());
                }
                if block_has_free_names(&arm.body, &inner) {
                    return true;
                }
            }
            false
        }
        Closure(ps, b) | EventHandler(ps, b) => {
            let mut inner = bound.clone();
            for p in ps {
                inner.insert(p.text.clone());
            }
            block_has_free_names(b, &inner)
        }
        Transform(p, body) => {
            let mut inner = bound.clone();
            inner.insert(p.text.clone());
            expr_has_free_names(body, &inner)
        }
        _ => true,
    }
}

impl Emitter<'_> {
    fn is_pure_index(&self, e: &Expr) -> bool {
        use ExprKind::*;
        match &e.kind {
            Int(_) => true,
            Name(n) => !self.inout.contains(&n.text),
            Field(base, _) => self.is_pure_index(base),
            Neg(x) => self.is_pure_index(x),
            Bin(Op::Add | Op::Sub | Op::Mul, a, b) => {
                self.is_pure_index(a) && self.is_pure_index(b)
            }
            _ => false,
        }
    }

    fn is_float_tree_pure(&self, e: &Expr) -> bool {
        use ExprKind::*;
        match &e.kind {
            Number(_) | Int(_) => true,
            Name(n) => self.param_subst.contains_key(&n.text) || !self.inout.contains(&n.text),
            Field(base, _) => self.is_float_tree_pure(base),
            Neg(x) => self.is_float_tree_pure(x),
            NumericUnary(op, x) => {
                matches!(
                    op,
                    numeric::Unary::ToNumber
                        | numeric::Unary::U32ToInt
                        | numeric::Unary::I32ToInt
                        | numeric::Unary::Sin
                        | numeric::Unary::Cos
                        | numeric::Unary::Atan
                        | numeric::Unary::Rad
                ) && self.is_float_tree_pure(x)
            }
            MathOp(op, args) => {
                matches!(
                    op,
                    numeric::MathOp::Pi
                        | numeric::MathOp::Abs
                        | numeric::MathOp::Sign
                        | numeric::MathOp::Min
                        | numeric::MathOp::Max
                        | numeric::MathOp::Clamp
                        | numeric::MathOp::Atan2
                        | numeric::MathOp::Noise
                ) && args.iter().all(|a| self.is_float_tree_pure(a))
            }
            Engine(engine::Operation::Spatial(op), args) => {
                use spatial::Op as S;
                match (op, args.as_slice()) {
                    (S::X | S::Y | S::Z, [v]) => self.is_pure_vec3_leaf(v),
                    (S::Dot, [a, b]) => self.is_pure_vec3_leaf(a) && self.is_pure_vec3_leaf(b),
                    _ => false,
                }
            }
            Bin(Op::Add | Op::Sub | Op::Mul, a, b)
                if e.ty.is_some_and(|t| t.is_number()) =>
            {
                self.is_float_tree_pure(a) && self.is_float_tree_pure(b)
            }
            Default(a, b) => match &a.kind {
                ArrayGet(base, index) => {
                    self.is_float_tree_pure(base)
                        && self.is_pure_index(index)
                        && self.is_float_tree_pure(b)
                }
                MapGet(base, key, _) if is_flat_map_key(key.ty) => {
                    self.is_float_tree_pure(base)
                        && (self.is_float_tree_pure(key) || self.is_pure_index(key))
                        && self.is_float_tree_pure(b)
                }
                _ => false,
            },
            _ => false,
        }
    }

    fn emit_float_tree(&mut self, e: &Expr) -> String {
        if e.ty.is_some_and(|t| t.is_number()) {
            match &e.kind {
                ExprKind::Bin(op @ (Op::Add | Op::Sub | Op::Mul), a, b) => {
                    let (operation, sym) = match op {
                        Op::Add => ("number_add", "+"),
                        Op::Sub => ("number_sub", "-"),
                        Op::Mul => ("number_mul", "*"),
                        _ => unreachable!(),
                    };
                    if let Some(sites) = &mut self.check_sites {
                        let proof = self.float_proofs.get(e);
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
                    let lhs = self.emit_float_tree(a);
                    let rhs = self.emit_float_tree(b);
                    return format!("({lhs} {sym} {rhs})");
                }
                ExprKind::Neg(x) => return format!("(-({}))", self.emit_float_tree(x)),
                ExprKind::MathOp(numeric::MathOp::Abs, args) => {
                    return format!("math.abs({})", self.emit_float_tree(&args[0]));
                }
                ExprKind::Engine(engine::Operation::Spatial(spatial::Op::Dot), args)
                    if self.sroa_enabled && args.len() == 2 =>
                {
                    if let (Some([ax, ay, az]), Some([bx, by, bz])) =
                        (self.emit_vec3_inline(&args[0]), self.emit_vec3_inline(&args[1]))
                    {
                        return format!("({ax} * {bx} + {ay} * {by} + {az} * {bz})");
                    }
                }
                _ => {}
            }
        }
        self.expr(e)
    }

    fn is_pure_vec3_leaf(&self, e: &Expr) -> bool {
        use spatial::Op as S;
        match &e.kind {
            ExprKind::Name(n) => {
                self.param_subst.contains_key(&n.text) || !self.inout.contains(&n.text)
            }
            ExprKind::Engine(
                engine::Operation::Spatial(S::Position | S::RightVector | S::UpVector | S::LookVector),
                args,
            ) => {
                args.len() == 1
                    && matches!(&args[0].kind, ExprKind::Name(n) if self.param_subst.contains_key(&n.text) || !self.inout.contains(&n.text))
            }
            _ => false,
        }
    }

    pub(super) fn is_cheap_pure(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(_)
            | ExprKind::Number(_)
            | ExprKind::Bool(_)
            | ExprKind::String(_)
            | ExprKind::Unit
            | ExprKind::RobloxEnum(..)
            | ExprKind::Asset(..) => true,
            ExprKind::Array(items) => items.is_empty(),
            ExprKind::Field(base, _) => self.is_cheap_pure(base),
            ExprKind::Neg(x) => matches!(x.kind, ExprKind::Int(_) | ExprKind::Number(_)),
            ExprKind::Name(n) => {
                self.param_subst.contains_key(&n.text)
                    || (!self.inout.contains(&n.text)
                        && (!self.mutable.contains(&n.text)
                            || matches!(
                                e.ty,
                                Some(
                                    Type::Int
                                        | Type::Number
                                        | Type::Refined(_)
                                        | Type::Bool
                                        | Type::String
                                        | Type::Bytes
                                        | Type::U32
                                        | Type::I32
                                )
                            )))
            }
            _ => false,
        }
    }

    pub(super) fn raw_read(&mut self, e: &Expr) -> String {
        if let Some(place) = Place::from_expr(e) {
            if place.fields.is_empty() {
                if let Some([x, y, z]) = self.vec3_locals.get(&place.root.text).cloned() {
                    self.need_spatial_helpers.insert("sp_vec_raw");
                    return format!("sp_vec_raw({x}, {y}, {z})");
                }
            }
            return self.raw(&place);
        }
        self.expr(e)
    }

    pub(super) fn emit_closure_fn(
        &mut self,
        params: &[Name],
        body: &Block,
        ty: Type,
    ) -> String {
        let callable = Callable::of(ty, self.applied).unwrap();
        let sig = params
            .iter()
            .zip(&callable.params)
            .map(|(p, ty)| {
                let name = if p.text == "_" {
                    "_".to_owned()
                } else {
                    format!("v_{}", p.text)
                };
                format!("{name}: {}", ty.annotation(self.applied))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let ret_ann = callable.result.annotation(self.applied);
        let has_ret = super::iteration::block_has_return(body);
        let has_try = super::iteration::block_has_try(body);
        let direct_ret = has_ret && !has_try && super::iteration::direct_return_block(body);
        let saved_unfrozen = std::mem::take(&mut self.unfrozen_locals);
        let saved_frozen = std::mem::take(&mut self.frozen_locals);
        let saved_mutable = std::mem::take(&mut self.mutable);
        let saved_mutable_arrays = std::mem::take(&mut self.mutable_arrays);
        let saved_inout = std::mem::take(&mut self.inout);
        let saved_direct = std::mem::replace(&mut self.direct_return, direct_ret);
        let saved_io_ret = self.direct_inout_ret.take();
        let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
        let saved_pre = self.vec3_pre.take();
        let saved_vec3 = self.vec3_locals.clone();
        for p in params {
            self.vec3_locals.remove(&p.text);
        }
        let saved_finite = self.finite_loop.take();
        let mut emitted = self.block(body, "    ");
        if callable.result == Type::Unit
            && body.value.is_none()
            && !crate::check::block_always_returns(body)
        {
            emitted.push_str("    return true\n");
        }
        self.finite_loop = saved_finite;
        self.vec3_locals = saved_vec3;
        self.vec3_pre = saved_pre;
        self.return_vec3 = saved_ret_v3;
        self.direct_inout_ret = saved_io_ret;
        self.direct_return = saved_direct;
        self.inout = saved_inout;
        self.mutable_arrays = saved_mutable_arrays;
        self.mutable = saved_mutable;
        self.frozen_locals = saved_frozen;
        self.unfrozen_locals = saved_unfrozen;
        if has_ret && !direct_ret {
            self.need_early_return = true;
            emitted = format!(
                "    return catch_return(function(): {ret_ann}\n{emitted}    end)\n"
            );
        }
        if has_try {
            self.need_try_result = true;
            let Type::Applied(res_id) = callable.result else {
                unreachable!("try inside closure requires Result return type");
            };
            emitted = format!(
                "    return catch_result(-{}, function(): {ret_ann}\n{emitted}    end)\n",
                res_id + 1
            );
        }
        format!("function({sig}): {ret_ann}\n{emitted}end")
    }

    #[inline(never)]
    fn emit_expr_after(&mut self, prefix_pure: &mut bool, e: &Expr) -> String {
        if *prefix_pure {
            let s = self.expr(e);
            *prefix_pure = spatial_sroa::is_pure_for_hoist(e);
            s
        } else {
            self.expr_no_pre(e)
        }
    }

    #[inline(never)]
    fn emit_concat_chain(&mut self, e: &Expr) -> String {
        fn collect_concat<'a>(expr: &'a Expr, out: &mut Vec<&'a Expr>) {
            if let ExprKind::StringOp(strings::Op::Concat | strings::Op::BytesConcat, args) =
                &expr.kind
            {
                collect_concat(&args[0], out);
                collect_concat(&args[1], out);
            } else {
                out.push(expr);
            }
        }
        let mut parts = Vec::new();
        collect_concat(e, &mut parts);
        let mut rendered = Vec::with_capacity(parts.len());
        let mut prefix_pure = true;
        for p in parts {
            rendered.push(self.emit_expr_after(&mut prefix_pure, p));
        }
        // Chunk at 32 operands so huge chains stay well under
        // Luau's 255-register LOP_CONCAT limit.
        let first_end = rendered.len().min(32);
        let mut acc = format!("({})", rendered[..first_end].join(" .. "));
        for chunk in rendered[first_end..].chunks(31) {
            acc = format!("({acc} .. {})", chunk.join(" .. "));
        }
        acc
    }

    pub(super) fn expr(&mut self, e: &Expr) -> String {
        if let Some(place) = Place::from_expr(e) {
            if place.fields.is_empty() {
                if let Some([x, y, z]) = self.vec3_locals.get(&place.root.text).cloned() {
                    self.need_spatial_helpers.insert("sp_vec_raw");
                    return format!("sp_vec_raw({x}, {y}, {z})");
                }
            }
            let raw = self.raw(&place);
            if self.mutable.contains(&place.root.text)
                && matches!(
                    e.ty,
                    Some(Type::Param(_) | Type::Nominal(_) | Type::Applied(_))
                )
            {
                let was_unfrozen = self.unfrozen_locals.remove(&place.root.text);
                if matches!(Applied::of(e.ty.unwrap(), self.applied), Some(Applied::Map(..))) {
                    return format!("(map_snapshot({raw}) :: {})", e.ty.unwrap().annotation(self.applied));
                }
                if matches!(Applied::of(e.ty.unwrap(), self.applied), Some(Applied::Array(_))) {
                    if place.fields.is_empty() && self.frozen_locals.contains(&place.root.text) {
                        return raw;
                    }
                    if place.fields.is_empty() && !self.inout.contains(&place.root.text) {
                        self.frozen_locals.insert(place.root.text.clone());
                        if was_unfrozen {
                            return format!(
                                "(table.freeze({raw}) :: {})",
                                e.ty.unwrap().annotation(self.applied)
                            );
                        }
                    }
                    self.snapshots = true;
                    return format!(
                        "(shallow_snapshot({raw}) :: {})",
                        e.ty.unwrap().annotation(self.applied)
                    );
                }
                if place.fields.is_empty()
                    && !self.inout.contains(&place.root.text)
                    && self.frozen_locals.contains(&place.root.text)
                {
                    return raw;
                }
                self.snapshots = true;
                if place.fields.is_empty() && !self.inout.contains(&place.root.text) {
                    self.frozen_locals.insert(place.root.text.clone());
                }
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
                let label_s = self.expr(label);
                let body_s = self.expr_no_pre(body);
                format!(
                    "profile_scope({label_s}, function(): {} return {body_s} end)",
                    body.ty.unwrap().annotation(self.applied)
                )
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
                let mut prefix_pure = true;
                for moved in [false, true] {
                    for (n, arg) in fields
                        .iter()
                        .filter(|(_, e)| matches!(e.kind, ExprKind::MoveField(_)) == moved)
                    {
                        let v = self.emit_expr_after(&mut prefix_pure, arg);
                        writeln!(out, "fields.f_{} = {v}", n.text).unwrap();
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
                let mut prefix_pure = true;
                let raw = self.emit_expr_after(&mut prefix_pure, key);
                let path = paths.luau("raw", key.ty.unwrap());
                let input = input
                    .as_ref()
                    .map_or_else(|| "nil".into(), |e| self.emit_expr_after(&mut prefix_pure, e));
                let limit = limit
                    .as_ref()
                    .map_or_else(|| "nil".into(), |v| self.emit_expr_after(&mut prefix_pure, v));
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
                    let vals = self.emit_exprs_ordered(args);
                    format!("{endpoint}.sendTo({}, {})", vals[0], vals[1])
                } else {
                    let handler = if matches!(args[0].kind, ExprKind::EventHandler(..)) {self.expr(&args[0])} else {self.checked_callable(&args[0])};
                    format!("task_state.connection(task_state.subscribe({endpoint}.listen, {handler}, nil))")
                }
            }
            ExprKind::RemoteSend(name, _, payload) => format!("wire_senders[{:?}]({})", name.text, self.expr(payload)),
            ExprKind::Sleep(seconds) => {
                if self.release {
                    format!("task_state.sleep({}, 'R0002')", self.expr(seconds))
                } else {
                    format!("task_state.sleep({}, 'R0002: negative sleep at {}')", self.expr(seconds), self.location(e.span.start))
                }
            }
            ExprKind::LoopExit(stop) if self.finite_loop.is_some() => {
                self.finite_loop = Some(true);
                format!("finite_exit({stop})")
            }
            ExprKind::LoopExit(stop) => format!("task_state.loopExit({stop})"),
            ExprKind::Return(arg) => {
                self.need_early_return = true;
                let val = match arg {
                    Some(a) => self.expr(a),
                    None => "true".into(),
                };
                format!("early_return({val})")
            }
            ExprKind::UiBuilder => "ui_runtime.builder".into(),
            ExprKind::Unit => "true".into(),
            ExprKind::FunctionValue(n) => {
                let Type::Applied(id) = e.ty.unwrap() else {
                    unreachable!()
                };
                format!("seal(-{}, {{invoke = functions.f_{}}})", id + 1, n.text)
            }
            ExprKind::Rebind(base) => {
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
            ExprKind::EmptySet if composite_set(&self.applied[applied_id(e) - 1]).is_some() =>
                format!("map_new(-{})", applied_id(e)),
            ExprKind::EmptySet => format!("seal(-{}, {{}})", applied_id(e)),
            ExprKind::Transform(param, body) => {
                let saved_pre = self.vec3_pre.take();
                let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
                let saved_vec3 = self.vec3_locals.clone();
                self.vec3_locals.remove(&param.text);
                let out = format!("function(v_{}: any): any return {} end", param.text, self.expr(body));
                self.vec3_locals = saved_vec3;
                self.return_vec3 = saved_ret_v3;
                self.vec3_pre = saved_pre;
                out
            }
            ExprKind::Method(base, op, args) if op.text == "transact" && matches!(Applied::of(base.ty.unwrap(), self.applied), Some(Applied::Atom(_))) => {
                let ExprKind::InoutTransform(name) = &args[0].kind else { unreachable!() };
                let mut prefix_pure = true;
                let base_s = self.emit_expr_after(&mut prefix_pure, base);
                let request = args
                    .get(1)
                    .map(|arg| format!(", {}", self.emit_expr_after(&mut prefix_pure, arg)))
                    .unwrap_or_default();
                format!("shared.transact({base_s}, functions.f_{}{request})", name.text)
            }
            ExprKind::Method(base, op, args) if matches!(Applied::of(base.ty.unwrap(), self.applied), Some(Applied::Atom(_) | Applied::Set(_))) => {
                let mut prefix_pure = true;
                let mut vals = Vec::with_capacity(1 + args.len());
                vals.push(self.emit_expr_after(&mut prefix_pure, base));
                for x in args {
                    vals.push(self.emit_expr_after(&mut prefix_pure, x));
                }
                let values = vals.join(", ");
                let runtime = if let Type::Applied(id) = base.ty.unwrap() {
                    if composite_set(&self.applied[id]).is_some() { "value_set" } else { "shared" }
                } else { unreachable!() };
                format!("{runtime}.{}({values})", op.text)
            }
            ExprKind::Method(base, op, args) if matches!(Applied::of(base.ty.unwrap(), self.applied), Some(Applied::Array(_))) => {
                self.emit_expr_array_method(e, base, op, args)
            }
            ExprKind::Method(base, op, _) if op.text == "len" && matches!(Applied::of(base.ty.unwrap(), self.applied), Some(Applied::Map(..))) => {
                format!("map_sizes[{}]", self.raw_read(base))
            }
            ExprKind::Method(base, op, args) if matches!(base.ty, Some(Type::Ui(_))) => {
                if op.text == "rim" {
                    let border = spatial::SpatialValue::Enum(
                        spatial::Kind::ApplyStrokeMode,
                        spatial::Kind::ApplyStrokeMode.enum_code("Border").unwrap(),
                    )
                    .luau_literal();
                    let inner = spatial::SpatialValue::Enum(
                        spatial::Kind::BorderStrokePosition,
                        spatial::Kind::BorderStrokePosition.enum_code("Inner").unwrap(),
                    )
                    .luau_literal();
                    let mut prefix_pure = true;
                    let b_s = self.emit_expr_after(&mut prefix_pure, base);
                    let a1 = self.emit_expr_after(&mut prefix_pure, &args[1]);
                    let a2 = self.emit_expr_after(&mut prefix_pure, &args[2]);
                    let a3 = self.emit_expr_after(&mut prefix_pure, &args[3]);
                    let a0 = self.emit_expr_after(&mut prefix_pure, &args[0]);
                    return format!(
                        "ui_runtime.stroke_name(ui_runtime.stroke({b_s}, {a1}, {a2}, {a3}, {border}, {inner}), {a0})",
                    );
                }
                let mut prefix_pure = true;
                let mut values = vec![self.emit_expr_after(&mut prefix_pure, base)];
                for arg in args {
                    values.push(if matches!(arg.kind, ExprKind::EventHandler(..)) {
                        self.emit_expr_after(&mut prefix_pure, arg)
                    } else if arg.ty.is_some_and(|ty| matches!(Applied::of(ty, self.applied), Some(Applied::Callable(_)))) {
                        let s = if prefix_pure {
                            self.checked_callable(arg)
                        } else {
                            self.without_vec3_pre(|this| this.checked_callable(arg))
                        };
                        prefix_pure = false;
                        s
                    } else {
                        self.emit_expr_after(&mut prefix_pure, arg)
                    });
                }
                let call = format!("ui_runtime.{}({})", op.text, values.join(", "));
                if matches!(op.text.as_str(), "mount" | "mount_state") { format!("task_state.connection({call})") } else { call }
            }
            ExprKind::Invoke(base, args) | ExprKind::Method(base, _, args) => {
                let target = self.checked_callable(base);
                let mut prefix_pure = spatial_sroa::is_pure_for_hoist(base);
                let arguments = args
                    .iter()
                    .map(|a| self.emit_expr_after(&mut prefix_pure, a))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "({target}({arguments}) :: {})",
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::Signal(name, op, _, args) => {
                self.need_signal = true;
                let name = &name.text;
                match op {
                    SignalOp::Connect => {
                        let handler = if matches!(args[0].kind, ExprKind::EventHandler(..)) {
                            self.expr(&args[0])
                        } else {
                            self.checked_callable(&args[0])
                        };
                        let extra = args
                            .get(1)
                            .map(|arg| self.expr_no_pre(arg))
                            .unwrap_or_else(|| "nil".into());
                        format!(
                            "task_state.connection(task_state.subscribe(function(invoke: any) return signal_connect('{name}', invoke) end, {handler}, {extra}))",
                        )
                    }
                    SignalOp::Emit => {
                        let mut values = vec![format!("'{name}'")];
                        values.extend(self.emit_exprs_ordered(args));
                        format!("signal_emit({})", values.join(", "))
                    }
                }
            }
            ExprKind::Inout(p) => {
                self.unfrozen_locals.remove(&p.root.text);
                self.frozen_locals.remove(&p.root.text);
                if p.fields.is_empty() && self.inout.contains(&p.root.text) {
                    return format!("v_{}", p.root.text);
                }
                let ty = e.ty.unwrap().annotation(self.applied);
                let get = self.raw(p);
                let set = self.store(p, "value");
                self.copies.push(format!(
                    "{} {}: inout accessor (immediate write-back)",
                    self.location(e.span.start), p.root.text
                ));
                format!("{{get = function(): {ty} return {get} end, set = function(value: {ty}) {set} end}}")
            }
            ExprKind::ExtractOption(base) => {
                self.need_succeed = true;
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
                let no_mut = !expr_has_inout(key);
                let mut prefix_pure = spatial_sroa::is_pure_for_hoist(base);
                if is_flat_map_key(key.ty) {
                    let base_s = if no_mut { self.raw_read(base) } else { self.expr(base) };
                    let key_s = self.emit_expr_after(&mut prefix_pure, key);
                    return format!(
                        "(map_get_scalar({base_s}, {key_s}) :: {})",
                        e.ty.unwrap().annotation(self.applied)
                    );
                }
                let base_s = self.expr(base);
                let key_s = self.emit_expr_after(&mut prefix_pure, key);
                format!(
                    "(map_get({}, {}) :: {})",
                    base_s,
                    paths.luau(&key_s, key.ty.unwrap()),
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::MapOptionGet(base, key, paths) => {
                let no_mut = !expr_has_inout(key);
                let mut prefix_pure = spatial_sroa::is_pure_for_hoist(base);
                if is_flat_map_key(key.ty) {
                    let base_s = if no_mut { self.raw_read(base) } else { self.expr(base) };
                    let key_s = self.emit_expr_after(&mut prefix_pure, key);
                    let mut call_args = vec![base_s, key_s];
                    if self.applied[applied_id(e) - 1].boxed(self.applied) {
                        call_args.push(format!("-{}", applied_id(e)));
                    }
                    return format!(
                        "(map_option_get_scalar({}) :: {})",
                        call_args.join(", "),
                        e.ty.unwrap().annotation(self.applied)
                    );
                }
                let base_s = self.expr(base);
                let key_s = self.emit_expr_after(&mut prefix_pure, key);
                let mut call_args = vec![base_s, paths.luau(&key_s, key.ty.unwrap())];
                if self.applied[applied_id(e) - 1].boxed(self.applied) {
                    call_args.push(format!("-{}", applied_id(e)));
                }
                format!(
                    "(map_option_get({}) :: {})",
                    call_args.join(", "),
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::MapContains(base, key, paths) => {
                let no_mut = !expr_has_inout(key);
                let mut prefix_pure = spatial_sroa::is_pure_for_hoist(base);
                if is_flat_map_key(key.ty) {
                    let base_s = if no_mut { self.raw_read(base) } else { self.expr(base) };
                    let key_s = self.emit_expr_after(&mut prefix_pure, key);
                    return format!("(({base_s})[{key_s}] ~= nil)");
                }
                let base_s = self.expr(base);
                let key_s = self.emit_expr_after(&mut prefix_pure, key);
                format!("map_contains({base_s}, {})", paths.luau(&key_s, key.ty.unwrap()))
            }
            ExprKind::ArrayGet(base, index) => {
                let item_ty = e.ty.unwrap();
                let sent = array_uses_sentinel(item_ty, self.applied);
                let mut prefix_pure = spatial_sroa::is_pure_for_hoist(base);
                if !expr_has_inout(index) && self.proofs.is_get_in_bounds(e) {
                    let base_s = self.raw_read(base);
                    let idx_s = self.emit_expr_after(&mut prefix_pure, index);
                    let raw = format!("{}[{} + 1]", wrap_base(&base_s), wrap_term(&idx_s));
                    let val = self.decode_array_item(item_ty, raw);
                    return format!("({val} :: {})", item_ty.annotation(self.applied));
                }
                self.need_array_at = true;
                self.need_failure_token = true;
                let base_s = if !expr_has_inout(index) { self.raw_read(base) } else { self.expr(base) };
                let idx_s = self.emit_expr_after(&mut prefix_pure, index);
                let raw = format!("array_at({base_s}, {idx_s})");
                let val = if sent { self.decode_array_item(item_ty, raw) } else { raw };
                format!("({val} :: {})", item_ty.annotation(self.applied))
            }
            ExprKind::Tuple(fields) => {
                let Type::Applied(id) = e.ty.unwrap() else {
                    unreachable!()
                };
                let vals = self.emit_exprs_ordered(fields);
                let body = vals
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| format!("f_{i} = {v}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                if self.needs_seal(e.ty.unwrap()) {
                    format!("seal(-{}, {{{body}}})", id + 1)
                } else {
                    format!("{{{body}}}")
                }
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
            ExprKind::Try(arg) => {
                self.need_try_result = true;
                format!("try_result({})", self.expr(arg))
            }
            ExprKind::ConstructionBound(bounds, field, arg) => {
                let arg_s = self.expr(arg);
                if self.release {
                    format!(
                        "(function(x: number): number assert(x >= {:e} and x <= {:e}, \"R0002\"); return x end)({arg_s})",
                        bounds.lower(), bounds.upper()
                    )
                } else {
                    format!(
                        "(function(x: number): number assert(x >= {:e} and x <= {:e}, \"R0002 constructor field {field} outside refinement interval at {}\"); return x end)({arg_s})",
                        bounds.lower(), bounds.upper(), self.location(e.span.start)
                    )
                }
            }
            ExprKind::Construct(Type::Nominal(id), tag, args, base) => {
                if let Some(tag) = tag {
                    if args.is_empty()
                        && base.is_none()
                        && !self
                            .declarations
                            .iter()
                            .any(|d| d.id == Type::Nominal(*id) && d.resource)
                    {
                        self.unit_enum_singletons.insert((*id, tag.text.clone()));
                        return format!("UE_{id}_{}", tag.text);
                    }
                }
                let mut fields = Vec::new();
                if let Some(tag) = tag {
                    fields.push(format!("tag = '{0}' :: '{0}'", tag.text));
                }
                let mut prefix_pure = true;
                for (i, (n, arg)) in args.iter().enumerate() {
                    let key = n
                        .as_ref()
                        .map(|n| format!("f_{}", n.text))
                        .unwrap_or_else(|| format!("p_{i}"));
                    let val = self.emit_expr_after(&mut prefix_pure, arg);
                    fields.push(format!("{key} = {val}"));
                }
                let need_seal = self.needs_seal(Type::Nominal(*id));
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
                    let finish = if need_seal {
                        format!("seal({id}, value)")
                    } else {
                        "value".into()
                    };
                    format!("(function() local edits = {{{}}}; local value = table.clone({}); {assignments}; return {finish} end)()", fields.join(", "),self.expr(base))
                } else if need_seal {
                    format!("seal({id}, {{{}}})", fields.join(", "))
                } else {
                    format!("{{{}}}", fields.join(", "))
                }
            }
            ExprKind::Construct(..) => unreachable!(),
            ExprKind::Field(base, n) => format!("({}).f_{}", self.expr(base), n.text),
            ExprKind::RobloxPropertyRead(base, class, prop) => {
                self.property_runtime = true;
                let spec = bindings::properties::get(*prop);
                let is_enum = if spec.ty.is_enum() { "true" } else { "false" };
                let spatial = if spec.ty.needs_spatial() {
                    "engine.spatial"
                } else {
                    "nil"
                };
                let raw = format!("engine.propRaw({}, {:?})", self.expr(base), class.name());
                format!(
                    "readRobloxProp({raw}, {:?}, {:?}, {is_enum}, {spatial})",
                    spec.name,
                    spec.ty.runtime_tag()
                )
            }
            ExprKind::RobloxPropertyWrite(base, class, prop, value) => {
                self.property_runtime = true;
                let spec = bindings::properties::get(*prop);
                let is_enum = if spec.ty.is_enum() { "true" } else { "false" };
                let spatial = if spec.ty.needs_spatial() {
                    "engine.spatial"
                } else {
                    "nil"
                };
                let raw = format!("engine.propRaw({}, {:?})", self.expr(base), class.name());
                let val_s = self.expr_no_pre(value);
                format!(
                    "writeRobloxProp({raw}, {:?}, {:?}, {is_enum}, {val_s}, {spatial})",
                    spec.name,
                    spec.ty.runtime_tag(),
                )
            }
            ExprKind::Match(value, arms) => self.emit_expr_match(e, value, arms),
            ExprKind::Block(b) => self.branch(b),
            ExprKind::IfLet(n, init, a, b) => {
                self.need_attempt = true;
                let saved_direct = std::mem::replace(&mut self.direct_return, false);
                let saved_io_ret = self.direct_inout_ret.take();
                let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
                let saved_pre = self.vec3_pre.take();
                let before_u = self.unfrozen_locals.clone();
                let before_f = self.frozen_locals.clone();
                let init_s = self.expr(init);
                self.unfrozen_locals.retain(|k| before_u.contains(k));
                self.frozen_locals.retain(|k| before_f.contains(k));
                let after_init_u = self.unfrozen_locals.clone();
                let after_init_f = self.frozen_locals.clone();
                let saved_vec3 = self.vec3_locals.clone();
                self.vec3_locals.remove(&n.text);
                let a_s = self.branch(a);
                self.vec3_locals = saved_vec3;
                let after_u = std::mem::replace(&mut self.unfrozen_locals, after_init_u);
                let after_f = std::mem::replace(&mut self.frozen_locals, after_init_f);
                let b_s = self.branch(b);
                self.unfrozen_locals.retain(|k| after_u.contains(k));
                self.frozen_locals.retain(|k| after_f.contains(k));
                self.vec3_pre = saved_pre;
                self.return_vec3 = saved_ret_v3;
                self.direct_return = saved_direct;
                self.direct_inout_ret = saved_io_ret;
                format!("(function(): {} local ok, value = attempt(function() return {init_s} end); if ok then local v_{} = value :: {}; return {a_s} else return {b_s} end end)()", e.ty.unwrap().annotation(self.applied),n.text,init.ty.unwrap().annotation(self.applied))
            }
            ExprKind::OptionBlock(body) => {
                self.need_attempt = true;
                let saved_direct = std::mem::replace(&mut self.direct_return, false);
                let saved_io_ret = self.direct_inout_ret.take();
                let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
                let saved_pre = self.vec3_pre.take();
                let before_u = self.unfrozen_locals.clone();
                let before_f = self.frozen_locals.clone();
                let expr = self.expr(body);
                self.unfrozen_locals.retain(|k| before_u.contains(k));
                self.frozen_locals.retain(|k| before_f.contains(k));
                self.vec3_pre = saved_pre;
                self.return_vec3 = saved_ret_v3;
                self.direct_return = saved_direct;
                self.direct_inout_ret = saved_io_ret;
                let present = self.some(
                    e.ty.unwrap(),
                    format!("(value :: {})", body.ty.unwrap().annotation(self.applied)),
                );
                format!("(function() local ok, value = attempt(function() return {expr} end); return if ok then {present} else nil end)()")
            }
            ExprKind::Default(a, b) => self.emit_expr_default(a, b),
            ExprKind::Bracket(n, args) => {
                self.need_propagate = true;
                let callee = if self.local_fns.contains(&n.text) {
                    self.used_local_fns.insert(n.text.clone());
                    format!("f_{}", n.text)
                } else {
                    format!("functions.f_{}", n.text)
                };
                format!(
                    "(propagate({callee}({})) :: {})",
                    self.emit_exprs_ordered(args).join(", "),
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::Primitive(op, args) => {
                if matches!(op, failure::Primitive::Sqrt)
                    && self.float_proofs.is_non_negative(&args[0])
                {
                    return format!("math.sqrt({})", self.expr(&args[0]));
                }
                if matches!(op, failure::Primitive::DivFloor)
                    && self.proofs.is_div_floor_safe(e)
                {
                    let vals = self.emit_exprs_ordered(args);
                    return format!("math.floor({} / {})", wrap_term(&vals[0]), wrap_term(&vals[1]));
                }
                if matches!(op, failure::Primitive::Mod) && self.proofs.is_mod_safe(e) {
                    let vals = self.emit_exprs_ordered(args);
                    return format!("({} % {})", wrap_term(&vals[0]), wrap_term(&vals[1]));
                }
                self.need_succeed = true;
                self.helpers.insert(op.luau().into());
                let ann = e.ty.unwrap().annotation(self.applied);
                if let failure::Primitive::Refine(bounds) = op {
                    return format!("(succeed(n_refine({}, {:e}, {:e})) :: {ann})", self.expr(&args[0]), bounds.lower(), bounds.upper());
                }
                format!(
                    "(succeed(n_{}({})) :: {ann})",
                    op.luau(),
                    self.emit_exprs_ordered(args).join(", ")
                )
            }
            ExprKind::JsonEncode(arg) => {
                let arg_ty = arg.ty.unwrap();
                let arg_s = self.expr(arg);
                if self.release {
                    let id = if let Some(pos) = self.json_enc_order.iter().position(|t| *t == arg_ty)
                    {
                        pos
                    } else {
                        let next = self.json_enc_order.len();
                        self.json_enc_order.push(arg_ty);
                        next
                    };
                    format!("_je.r{id}({arg_s})")
                } else {
                    self.need_json_codec = true;
                    let schema = json_codec::luau_schema(arg_ty, self.applied, self.declarations);
                    format!("json_codec.encode({arg_s}, {schema})")
                }
            }
            ExprKind::JsonDecode(target_ty, _, arg) => {
                self.need_json_codec = true;
                let arg_s = self.expr(arg);
                if self.release {
                    let id = if let Some(pos) =
                        self.json_dec_order.iter().position(|t| *t == *target_ty)
                    {
                        pos
                    } else {
                        let next = self.json_dec_order.len();
                        self.json_dec_order.push(*target_ty);
                        next
                    };
                    format!(
                        "(_jd.r{id}({arg_s}, -{}) :: {})",
                        applied_id(e),
                        e.ty.unwrap().annotation(self.applied)
                    )
                } else {
                    let schema = json_codec::luau_schema(*target_ty, self.applied, self.declarations);
                    format!(
                        "(json_codec.decode({arg_s}, {schema}, -{}) :: {})",
                        applied_id(e),
                        e.ty.unwrap().annotation(self.applied)
                    )
                }
            }
            ExprKind::StringOp(op, args) => {
                let helper = match op {
                    strings::Op::AsBytes => return self.expr(&args[0]),
                    strings::Op::Concat | strings::Op::BytesConcat => {
                        return self.emit_concat_chain(e);
                    }
                    strings::Op::ByteLen | strings::Op::BytesLen => return format!("(#({}))", self.expr(&args[0])),
                    strings::Op::BytesContains | strings::Op::StrContains => {
                        let vals = self.emit_exprs_ordered(args);
                        return format!("(string.find({}, {}, 1, true) ~= nil)", vals[0], vals[1]);
                    }
                    strings::Op::BoolText => {
                        return format!("(if {} then 'true' else 'false')", self.expr(&args[0]));
                    }
                    strings::Op::StrJoin => {
                        let vals = self.emit_exprs_ordered(args);
                        return format!("table.concat({}, {})", vals[0], vals[1]);
                    }
                    strings::Op::AsciiLower | strings::Op::AsciiLowerStr => {
                        return format!("string.lower({})", self.expr(&args[0]));
                    }
                    strings::Op::AsciiUpper => {
                        return format!("string.upper({})", self.expr(&args[0]));
                    }
                    strings::Op::BytesTrim | strings::Op::StrTrim => {
                        self.byte_runtime = true;
                        return format!("byte_ops.trim({})", self.expr(&args[0]));
                    }
                    // Parentheses discard gsub's second result, the number of replacements.
                    strings::Op::AsciiAlnum => {
                        return format!("(string.gsub({}, '[^A-Za-z0-9]', ''))", self.expr(&args[0]));
                    }
                    strings::Op::TruncateBytes => "truncate_bytes",
                    strings::Op::IntText => {
                        self.need_int_text = true;
                        return format!("n_int_text({})", self.expr(&args[0]));
                    }
                    strings::Op::StartsWith => "starts_with",
                    strings::Op::EndsWith => "ends_with",
                    strings::Op::StrSlice => "str_slice",
                    strings::Op::StrSplit => "str_split",
                    strings::Op::StrReplace => "str_replace",
                };
                self.string_runtime = true;
                let args = self.emit_exprs_ordered(args);
                format!("text_ops.{helper}({})", args.join(", "))
            }
            ExprKind::NumericUnary(op, x) => {
                let value = self.expr(x);
                match op {
                    numeric::Unary::Sin => format!("math.sin({value})"),
                    numeric::Unary::Cos => format!("math.cos({value})"),
                    numeric::Unary::Atan => format!("math.atan({value})"),
                    numeric::Unary::Rad => format!("math.rad({value})"),
                    // Modulo a power of two is exact throughout the safe integer
                    // domain. Normalize a possible negative zero to the word zero.
                    numeric::Unary::LowU32 => format!("(({value} % 4294967296) + 0)"),
                    numeric::Unary::U32ToInt | numeric::Unary::I32ToInt | numeric::Unary::ToNumber => value,
                    numeric::Unary::LowI32 => {
                        self.helpers.insert("low_i32".into());
                        format!("numeric.low_i32({value})")
                    }
                }
            }
            ExprKind::MathOp(op, args) => {
                let mut vals = Vec::with_capacity(args.len());
                let mut prefix_pure = true;
                for a in args {
                    if prefix_pure {
                        vals.push(self.expr(a));
                        prefix_pure = spatial_sroa::is_pure_for_hoist(a);
                    } else {
                        let saved_pre = self.vec3_pre.take();
                        vals.push(self.expr(a));
                        self.vec3_pre = saved_pre;
                    }
                }
                match op {
                    numeric::MathOp::Pi => "math.pi".into(),
                    numeric::MathOp::Abs => format!("math.abs({})", vals[0]),
                    numeric::MathOp::Sign => format!("math.sign({})", vals[0]),
                    numeric::MathOp::Min => format!("math.min({}, {})", vals[0], vals[1]),
                    numeric::MathOp::Max => format!("math.max({}, {})", vals[0], vals[1]),
                    numeric::MathOp::Atan2 => format!("math.atan2({}, {})", vals[0], vals[1]),
                    numeric::MathOp::Noise => {
                        if self.float_proofs.is_noise_safe(e) {
                            format!("math.noise({}, {}, {})", vals[0], vals[1], vals[2])
                        } else {
                            self.helpers.insert("noise".into());
                            format!("n_noise({}, {}, {})", vals[0], vals[1], vals[2])
                        }
                    }
                    numeric::MathOp::Clamp => format!("math.min(math.max({}, {}), {})", vals[0], vals[1], vals[2]),
                }
            }
            ExprKind::Number(n) => format!("{n:e}"),
            ExprKind::Int(n) => n.to_string(),
            ExprKind::Instantiate(..) => unreachable!(),
            ExprKind::Array(items) if items.is_empty() => {
                self.need_empty_array = true;
                format!("(empty_array :: {})", e.ty.unwrap().annotation(self.applied))
            }
            ExprKind::Array(items) => {
                let Some(Applied::Array(item_ty)) = Applied::of(e.ty.unwrap(), self.applied) else {
                    unreachable!()
                };
                let elems = self
                    .emit_exprs_ordered(items)
                    .into_iter()
                    .map(|s| self.encode_array_item(item_ty, s))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "table.freeze({{{elems}}} :: {})",
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::ArrayRepeat(val, count) => {
                let Some(Applied::Array(item_ty)) = Applied::of(e.ty.unwrap(), self.applied) else {
                    unreachable!()
                };
                let mut prefix_pure = true;
                let val_s = self.emit_expr_after(&mut prefix_pure, val);
                let count_s = self.emit_expr_after(&mut prefix_pure, count);
                let val_enc = self.encode_array_item(item_ty, val_s);
                let ann = e.ty.unwrap().annotation(self.applied);
                if !self.is_cheap_pure(val) || !self.is_cheap_pure(count) {
                    format!(
                        "table.freeze((function() local _v = {val_enc}; return table.create(math.max(0, {count_s}), _v) end)() :: {ann})"
                    )
                } else {
                    format!("table.freeze(table.create(math.max(0, {count_s}), {val_enc}) :: {ann})")
                }
            }
            ExprKind::RobloxEnum(kind, code) => spatial::SpatialValue::Enum(*kind, *code).luau_literal(),
            ExprKind::Asset(_, _, uri) => strings::luau_literal(uri),
            ExprKind::Scene(scene) => scene.emit(),
            ExprKind::String(s) => strings::luau_literal(s),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Name(n) => format!("v_{}", n.text),
            ExprKind::Realm(op) => self.realm_expr(op, e.ty.unwrap()),
            ExprKind::EventHandler(params, body) => {
                let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
                let saved_pre = self.vec3_pre.take();
                let saved_vec3 = self.vec3_locals.clone();
                for p in params {
                    self.vec3_locals.remove(&p.text);
                }
                let mut emitted = self.block(body, "    ");
                self.vec3_locals = saved_vec3;
                self.vec3_pre = saved_pre;
                self.return_vec3 = saved_ret_v3;
                if body.value.is_none() { emitted.push_str("    return true\n"); }
                let param_types = Callable::of(e.ty.unwrap(), self.applied)
                    .map(|c| c.params)
                    .unwrap_or_default();
                let sig = params
                    .iter()
                    .zip(param_types)
                    .map(|(p, ty)| {
                        let name = if p.text == "_" {
                            "_".to_owned()
                        } else {
                            format!("v_{}", p.text)
                        };
                        format!("{name}: {}", ty.annotation(self.applied))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("function({sig})\n{emitted}end")
            }
            ExprKind::Closure(params, body) => {
                let Type::Applied(id) = e.ty.unwrap() else {
                    unreachable!()
                };
                let func = self.emit_closure_fn(params, body, e.ty.unwrap());
                format!("seal(-{}, {{invoke = {func}}})", id + 1)
            }
            ExprKind::Engine(op, args) if op.is_subscription() => {
                let (handler, params) = args.split_last().unwrap();
                let mut values = self.emit_exprs_ordered(params);
                values.push(self.without_vec3_pre(|this| {
                    if matches!(handler.kind, ExprKind::EventHandler(..)) {
                        this.expr(handler)
                    } else {
                        this.checked_callable(handler)
                    }
                }));
                if op.returns_result() {
                    values.push(format!("-{}", applied_id(e)));
                    values.push("seal".into());
                }
                let path = if matches!(op, engine::Operation::Spatial(_)) {
                    "engine.spatial"
                } else if op.is_client() {
                    "engine.client"
                } else {
                    "engine"
                };
                format!("{path}.{}({})", op.name(), values.join(", "))
            }
            ExprKind::Engine(engine::Operation::Spatial(op), args) => {
                self.emit_spatial_op(*op, args)
            }
            ExprKind::Engine(engine::Operation::Narrow(class), args) => {
                format!("engine.narrow({}, {:?})", self.expr(&args[0]), class.name())
            }
            ExprKind::Engine(engine::Operation::DatastoreUpdate, args) => {
                let mut prefix_pure = true;
                let store = self.emit_expr_after(&mut prefix_pure, &args[0]);
                let key = self.emit_expr_after(&mut prefix_pure, &args[1]);
                let transform = self.without_vec3_pre(|this| {
                    if matches!(args[2].kind, ExprKind::Transform(..)) {
                        this.expr(&args[2])
                    } else {
                        this.checked_callable(&args[2])
                    }
                });
                format!(
                    "engine.datastoreUpdate({store}, {key}, {transform}, -{}, seal)",
                    applied_id(e)
                )
            }
            ExprKind::Engine(op, args) if op.is_client() => {
                let values = self.emit_exprs_ordered(args);
                format!("engine.client.{}({})", op.name(), values.join(", "))
            }
            ExprKind::Engine(op, args) => {
                let mut values = self.emit_exprs_ordered(args);
                if op.returns_result() {
                    values.push(format!("-{}", applied_id(e)));
                    values.push("seal".into());
                }
                format!("engine.{}({})", op.name(), values.join(", "))
            }
            ExprKind::Parallel(op, args) => self.emit_expr_parallel(e, *op, args),
            ExprKind::Call(n, args) => {
                if let Some(code) = self.emit_inline_call(n, args) {
                    return code;
                }
                if let Some(code) = self.emit_direct_inout_expr(n, args, e.ty.unwrap()) {
                    return code;
                }
                if let Some(code) = self.emit_scalar_vec3_call(n, args, e.ty.unwrap()) {
                    return code;
                }
                let callee = if self.checked_caller && self.checked_returns.contains(&n.text) {
                    format!("functions.post_{}", n.text)
                } else if self.local_fns.contains(&n.text)
                    && !self.direct_inout_fns.contains_key(&n.text)
                {
                    self.used_local_fns.insert(n.text.clone());
                    format!("f_{}", n.text)
                } else {
                    format!("functions.f_{}", n.text)
                };
                let mut rendered = Vec::with_capacity(args.len());
                let mut prefix_pure = true;
                for arg in args {
                    if prefix_pure {
                        rendered.push(self.expr(arg));
                        prefix_pure = spatial_sroa::is_pure_for_hoist(arg);
                    } else {
                        let saved_pre = self.vec3_pre.take();
                        rendered.push(self.expr(arg));
                        self.vec3_pre = saved_pre;
                    }
                }
                format!("{callee}({})", rendered.join(", "))
            }
            ExprKind::Neg(a) => {
                let a = self.expr(a);
                let ty = e.ty.unwrap();
                if ty.is_number() {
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
            ExprKind::If(c, a, b) => {
                let cond_s = self.expr(c);
                let before = self.unfrozen_locals.clone();
                let before_frozen = self.frozen_locals.clone();
                let a_s = self.branch(a);
                let after_a = std::mem::replace(&mut self.unfrozen_locals, before);
                let after_fa = std::mem::replace(&mut self.frozen_locals, before_frozen);
                let b_s = self.branch(b);
                self.unfrozen_locals.retain(|k| after_a.contains(k));
                self.frozen_locals.retain(|k| after_fa.contains(k));
                format!("(if {cond_s} then {a_s} else {b_s})")
            }
            ExprKind::Bin(op, a, b) => {
                if matches!(op, Op::Eq | Op::Ne)
                    && matches!(
                        a.ty,
                        Some(Type::Spatial(_) | Type::Param(_) | Type::Nominal(_) | Type::Applied(_))
                    )
                {
                    self.need_same_value = true;
                    let mut prefix_pure = true;
                    let a_s = self.emit_expr_after(&mut prefix_pure, a);
                    let b_s = self.emit_expr_after(&mut prefix_pure, b);
                    return format!(
                        "({}same_value({a_s}, {b_s}))",
                        if matches!(op, Op::Ne) { "not " } else { "" },
                    );
                }
                if matches!(op, Op::Add | Op::Sub | Op::Mul)
                    && e.ty.is_some_and(|t| t.is_number())
                    && self.float_proofs.get(e).is_none()
                    && self.is_float_tree_pure(a)
                    && self.is_float_tree_pure(b)
                {
                    let inner = self.emit_float_tree(e);
                    self.helpers.insert("chk_f".into());
                    return format!("chk_f({inner})");
                }
                let a_s = self.expr(a);
                let b_s = if matches!(op, Op::And | Op::Or) {
                    let saved_u = self.unfrozen_locals.clone();
                    let saved_f = self.frozen_locals.clone();
                    let saved_pre = self.vec3_pre.take();
                    let s = self.expr(b);
                    self.vec3_pre = saved_pre;
                    self.unfrozen_locals.retain(|k| saved_u.contains(k));
                    self.frozen_locals.retain(|k| saved_f.contains(k));
                    s
                } else if spatial_sroa::is_pure_for_hoist(a) {
                    self.expr(b)
                } else {
                    let saved_pre = self.vec3_pre.take();
                    let s = self.expr(b);
                    self.vec3_pre = saved_pre;
                    s
                };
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
                            format!("math.clamp({b_s}, -32, 32)")
                        } else {
                            b_s
                        };
                        return self.word_result(ty, format!("bit32.{name}({a_s}, {rhs})"));
                    }
                    Op::Add | Op::Sub | Op::Mul | Op::Div => {
                        let name = match op {
                            Op::Add => "add",
                            Op::Sub => "sub",
                            Op::Mul => "mul",
                            _ => "div",
                        };
                        return self.arithmetic(e.ty.unwrap(), name, &a_s, &b_s, e);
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
                format!("({a_s} {symbol} {b_s})")
            }
        }
    }

    fn is_inline_safe_arg(&self, e: &Expr) -> bool {
        if self.is_cheap_pure(e) {
            return true;
        }
        use ExprKind::*;
        match &e.kind {
            Not(x) | BitNot(x) | Field(x, _) => self.is_inline_safe_arg(x),
            Neg(x) => {
                self.is_inline_safe_arg(x)
                    && (e.ty != Some(Type::Int) || self.proofs.get(e).is_some())
            }
            NumericUnary(
                numeric::Unary::ToNumber
                | numeric::Unary::I32ToInt
                | numeric::Unary::U32ToInt
                | numeric::Unary::Sin
                | numeric::Unary::Cos
                | numeric::Unary::Atan
                | numeric::Unary::Rad,
                x,
            ) => self.is_inline_safe_arg(x),
            Bin(op, a, b)
                if !matches!(op, Op::Div)
                    && self.is_inline_safe_arg(a)
                    && self.is_inline_safe_arg(b) =>
            {
                if matches!(op, Op::Add | Op::Sub | Op::Mul) {
                    if e.ty == Some(Type::Int) {
                        self.proofs.get(e).is_some()
                    } else if e.ty.is_some_and(Type::is_number) {
                        self.float_proofs.get(e).is_some()
                    } else {
                        true
                    }
                } else {
                    true
                }
            }
            MathOp(op, xs) if !matches!(op, numeric::MathOp::Clamp) => {
                xs.iter().all(|x| self.is_inline_safe_arg(x))
            }
            _ => false,
        }
    }

    #[inline(never)]
    fn emit_expr_array_method(
        &mut self,
        e: &Expr,
        base: &Expr,
        op: &Name,
        args: &[Expr],
    ) -> String {
        let Some(Applied::Array(item_ty)) = Applied::of(base.ty.unwrap(), self.applied) else {
            unreachable!()
        };
        match op.text.as_str() {
            "len" => format!("(#({}))", self.raw_read(base)),
            "get" => {
                self.need_array_ops = true;
                let base_s = if !expr_has_inout(&args[0]) {
                    self.raw_read(base)
                } else {
                    self.expr(base)
                };
                let mut prefix_pure = spatial_sroa::is_pure_for_hoist(base);
                let idx_s = self.emit_expr_after(&mut prefix_pure, &args[0]);
                let mut values = vec![base_s, idx_s];
                let boxed = self.applied[applied_id(e) - 1].boxed(self.applied);
                let sent = array_uses_sentinel(item_ty, self.applied);
                if boxed {
                    values.push(format!("-{}", applied_id(e)));
                } else if sent {
                    values.push("nil".into());
                }
                if sent {
                    values.push("present_none".into());
                }
                format!(
                    "(array_ops.get({}) :: {})",
                    values.join(", "),
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            "push" => {
                self.need_array_ops = true;
                let b = if !expr_has_inout(&args[0]) {
                    self.raw_read(base)
                } else {
                    self.expr(base)
                };
                let mut prefix_pure = spatial_sroa::is_pure_for_hoist(base);
                let raw_v = self.emit_expr_after(&mut prefix_pure, &args[0]);
                let v = self.encode_array_item(item_ty, raw_v);
                format!(
                    "(array_ops.push({b}, {v}) :: {})",
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            "set" => {
                self.need_array_ops = true;
                let no_io = !expr_has_inout(&args[0]) && !expr_has_inout(&args[1]);
                let b = if no_io {
                    self.raw_read(base)
                } else {
                    self.expr(base)
                };
                let mut prefix_pure = spatial_sroa::is_pure_for_hoist(base);
                let idx = self.emit_expr_after(&mut prefix_pure, &args[0]);
                let raw_v = self.emit_expr_after(&mut prefix_pure, &args[1]);
                let v = self.encode_array_item(item_ty, raw_v);
                format!(
                    "(array_ops.set({b}, {idx}, {v}) :: {})",
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            "concat" => {
                self.need_array_ops = true;
                let no_io = !expr_has_inout(&args[0]);
                let a = if no_io {
                    self.raw_read(base)
                } else {
                    self.expr(base)
                };
                let b = if spatial_sroa::is_pure_for_hoist(base) {
                    self.raw_read(&args[0])
                } else {
                    self.without_vec3_pre(|this| this.raw_read(&args[0]))
                };
                format!(
                    "(array_ops.concat({a}, {b}) :: {})",
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            "slice" => {
                self.need_array_ops = true;
                let no_io = !args.iter().any(expr_has_inout);
                let b = if no_io {
                    self.raw_read(base)
                } else {
                    self.expr(base)
                };
                let mut prefix_pure = spatial_sroa::is_pure_for_hoist(base);
                let lo = self.emit_expr_after(&mut prefix_pure, &args[0]);
                let hi = self.emit_expr_after(&mut prefix_pure, &args[1]);
                format!(
                    "(array_ops.slice({b}, {lo}, {hi}) :: {})",
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            "sort" => {
                self.need_array_ops = true;
                let is_bool = item_ty == Type::Bool;
                format!(
                    "(array_ops.sort({}, {is_bool}) :: {})",
                    self.raw_read(base),
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            "sort_by" => {
                self.need_array_ops = true;
                let no_io = !expr_has_inout(&args[0]);
                let base_s = if no_io {
                    self.raw_read(base)
                } else {
                    self.expr(base)
                };
                let cmp = self.without_vec3_pre(|this| match &args[0].kind {
                    ExprKind::Closure(params, body) => {
                        this.emit_closure_fn(params, body, args[0].ty.unwrap())
                    }
                    ExprKind::FunctionValue(n) => format!("functions.f_{}", n.text),
                    _ => this.checked_callable(&args[0]),
                });
                let sent = if array_uses_sentinel(item_ty, self.applied) {
                    ", present_none"
                } else {
                    ""
                };
                format!(
                    "(array_ops.sortBy({base_s}, {cmp}{sent}) :: {})",
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            _ => unreachable!("checked Array method"),
        }
    }

    #[inline(never)]
    fn emit_expr_match(&mut self, e: &Expr, value: &Expr, arms: &[Arm]) -> String {
        let val_s = self.expr(value);
        let saved_direct = std::mem::replace(&mut self.direct_return, false);
        let saved_io_ret = self.direct_inout_ret.take();
        let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
        let saved_pre = self.vec3_pre.take();
        let before = self.unfrozen_locals.clone();
        let mut surviving = before.clone();
        let before_frozen = self.frozen_locals.clone();
        let mut surviving_frozen = before_frozen.clone();
        let before_vec3 = self.vec3_locals.clone();
        let mut out = format!(
            "(function(): {}\nlocal subject = {}\n",
            e.ty.unwrap().annotation(self.applied),
            val_s
        );
        for (i, a) in arms.iter().enumerate() {
            self.unfrozen_locals.clone_from(&before);
            self.frozen_locals.clone_from(&before_frozen);
            self.vec3_locals.clone_from(&before_vec3);
            let shape = Applied::of(value.ty.unwrap(), self.applied);
            let option = matches!(shape, Some(Applied::Option(_)));
            if a.variant.text == "_" {
                if i == 0 {
                    writeln!(out, "if true then").unwrap();
                } else {
                    writeln!(out, "else").unwrap();
                }
            } else {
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
            }
            for (i, n) in a.bindings.iter().enumerate() {
                if n.text == "_" {
                    continue;
                }
                self.vec3_locals.remove(&n.text);
                let payload =
                    if matches!(shape, Some(Applied::Admission(_) | Applied::Outcome(_))) {
                        match a.variant.text.as_str() {
                            "Done" => "subject.value",
                            "Panicked" => "subject.panic",
                            "Ok" => "subject.completion",
                            "Err" => "subject.work",
                            _ => unreachable!(),
                        }
                        .into()
                    } else if option && !shape.as_ref().unwrap().boxed(self.applied) {
                        "subject".into()
                    } else {
                        format!("subject.p_{i}")
                    };
                writeln!(out, "local v_{} = {payload}", n.text).unwrap();
            }
            let guard_clone = matches!(value.kind, ExprKind::Engine(engine::Operation::Clone, _))
                && a.variant.text == "Some"
                && !a.body.statements.is_empty();
            if guard_clone {
                let ret_ty = e.ty.unwrap().annotation(self.applied);
                let owner_name = &a.bindings[0].text;
                writeln!(
                    out,
                    "    return (engine.guardOwner(v_{owner_name}, function(): {ret_ty}"
                )
                .unwrap();
                out.push_str(&self.block(&a.body, "        "));
                writeln!(out, "    end) :: {ret_ty})").unwrap();
            } else {
                out.push_str(&self.block(&a.body, "    "));
            }
            surviving.retain(|k| self.unfrozen_locals.contains(k));
            surviving_frozen.retain(|k| self.frozen_locals.contains(k));
        }
        self.vec3_locals = before_vec3;
        self.unfrozen_locals = surviving;
        self.frozen_locals = surviving_frozen;
        self.vec3_pre = saved_pre;
        self.return_vec3 = saved_ret_v3;
        self.direct_return = saved_direct;
        self.direct_inout_ret = saved_io_ret;
        if arms.last().is_some_and(|a| a.variant.text == "_") {
            out.push_str("end\nend)()");
        } else {
            out.push_str("end\nerror('invalid variant')\nend)()");
        }
        out
    }

    #[inline(never)]
    fn emit_expr_default(&mut self, a: &Expr, b: &Expr) -> String {
        let ty = a.ty.unwrap();
        let ann = ty.annotation(self.applied);
        let cheap_b = self.is_cheap_pure(b);
        let eval_fb = |this: &mut Self| -> String {
            let saved_u = this.unfrozen_locals.clone();
            let saved_f = this.frozen_locals.clone();
            let saved_pre = this.vec3_pre.take();
            let s = this.expr(b);
            this.vec3_pre = saved_pre;
            this.unfrozen_locals.retain(|k| saved_u.contains(k));
            this.frozen_locals.retain(|k| saved_f.contains(k));
            s
        };
        match &a.kind {
            ExprKind::ArrayGet(base, index) if !expr_can_fail(base) && !expr_can_fail(index) => {
                let base_s = if !expr_has_inout(index) {
                    self.raw_read(base)
                } else {
                    self.expr(base)
                };
                let mut prefix_pure = spatial_sroa::is_pure_for_hoist(base);
                let idx_s = self.emit_expr_after(&mut prefix_pure, index);
                let access = format!("{}[{} + 1]", wrap_base(&base_s), wrap_term(&idx_s));
                let sent = array_uses_sentinel(ty, self.applied);
                if !sent && self.proofs.is_get_in_bounds(a) {
                    return access;
                }
                if sent {
                    self.need_arr_dec = true;
                    let fb = eval_fb(self);
                    return format!(
                        "(function(): {ann} local _a, _i = {base_s}, {idx_s}; if _i >= 0 and _i < #_a then return arr_dec(_a[_i + 1]) end; return {fb} end)()"
                    );
                } else if ty == Type::Bool {
                    match b.kind {
                        ExprKind::Bool(false) => {
                            return format!("({access} == true)");
                        }
                        ExprKind::Bool(true) => {
                            return format!("({access} ~= false)");
                        }
                        _ => {}
                    }
                }
                let fb = eval_fb(self);
                if cheap_b && ty != Type::Bool {
                    return format!("({access} or {fb})");
                } else if cheap_b {
                    self.need_arr_at_or = true;
                    return format!("(arr_at_or({base_s}, {idx_s}, {fb}) :: {ann})");
                } else {
                    return format!(
                        "(function(): {ann} local _v = {access}; if _v ~= nil then return _v end; return {fb} end)()"
                    );
                }
            }
            ExprKind::MapGet(base, key, _)
                if is_flat_map_key(key.ty) && !expr_can_fail(base) && !expr_can_fail(key) =>
            {
                let base_s = if !expr_has_inout(key) {
                    self.raw_read(base)
                } else {
                    self.expr(base)
                };
                let mut prefix_pure = spatial_sroa::is_pure_for_hoist(base);
                let key_s = self.emit_expr_after(&mut prefix_pure, key);
                let access = format!("{}[{key_s}]", wrap_base(&base_s));
                if ty == Type::Bool {
                    match b.kind {
                        ExprKind::Bool(false) => {
                            return format!("({access} == true)");
                        }
                        ExprKind::Bool(true) => {
                            return format!("({access} ~= false)");
                        }
                        _ => {}
                    }
                }
                let fb = eval_fb(self);
                let is_opt = matches!(Applied::of(ty, self.applied), Some(Applied::Option(_)));
                if cheap_b && !matches!(ty, Type::Bool | Type::Param(_)) && !is_opt {
                    return format!("(({access} or {fb}) :: {ann})");
                } else if cheap_b {
                    return format!("(map_get_scalar_or({base_s}, {key_s}, {fb}) :: {ann})");
                } else {
                    return format!(
                        "(function(): {ann} local _v = {access}; if _v == nil then return {fb} end; if _v == present_none then return nil :: any end; return _v end)()"
                    );
                }
            }
            ExprKind::Primitive(op, args) if !args.iter().any(expr_can_fail) => {
                if matches!(op, failure::Primitive::Sqrt)
                    && self.float_proofs.is_non_negative(&args[0])
                {
                    return format!("math.sqrt({})", self.expr(&args[0]));
                }
                if matches!(op, failure::Primitive::DivFloor) && self.proofs.is_div_floor_safe(a) {
                    let a_s = self.expr(&args[0]);
                    let b_s = if spatial_sroa::is_pure_for_hoist(&args[0]) {
                        self.expr(&args[1])
                    } else {
                        self.expr_no_pre(&args[1])
                    };
                    return format!("math.floor({} / {})", wrap_term(&a_s), wrap_term(&b_s));
                }
                if matches!(op, failure::Primitive::Mod) && self.proofs.is_mod_safe(a) {
                    let a_s = self.expr(&args[0]);
                    let b_s = if spatial_sroa::is_pure_for_hoist(&args[0]) {
                        self.expr(&args[1])
                    } else {
                        self.expr_no_pre(&args[1])
                    };
                    return format!("({} % {})", wrap_term(&a_s), wrap_term(&b_s));
                }
                self.helpers.insert(op.luau().into());
                let call = if let failure::Primitive::Refine(bounds) = op {
                    format!(
                        "n_refine({}, {:e}, {:e})",
                        self.expr(&args[0]),
                        bounds.lower(),
                        bounds.upper()
                    )
                } else {
                    let arg_s = self.emit_exprs_ordered(args).join(", ");
                    format!("n_{}({arg_s})", op.luau())
                };
                let fb = eval_fb(self);
                if cheap_b {
                    return format!("({call} or {fb})");
                } else {
                    return format!(
                        "(function(): {ann} local _v = {call}; if _v ~= nil then return _v end; return {fb} end)()"
                    );
                }
            }
            ExprKind::ExtractOption(base) if !expr_can_fail(base) => {
                let Type::Applied(id) = base.ty.unwrap() else {
                    unreachable!()
                };
                let boxed = self.applied[id].boxed(self.applied);
                let base_s = self.expr(base);
                if !boxed && ty == Type::Bool {
                    match b.kind {
                        ExprKind::Bool(false) => return format!("(({base_s}) == true)"),
                        ExprKind::Bool(true) => return format!("(({base_s}) ~= false)"),
                        _ => {}
                    }
                }
                let fb = eval_fb(self);
                if !boxed && cheap_b && ty != Type::Bool {
                    return format!("(({base_s}) or {fb})");
                } else {
                    let unwrap = if boxed { "_v.p_0" } else { "_v" };
                    return format!(
                        "(function(): {ann} local _v = {base_s}; if _v ~= nil then return {unwrap} end; return {fb} end)()"
                    );
                }
            }
            _ => {}
        }
        self.need_attempt = true;
        let saved_u = self.unfrozen_locals.clone();
        let saved_f = self.frozen_locals.clone();
        let a_s = self.expr_no_pre(a);
        self.unfrozen_locals.retain(|k| saved_u.contains(k));
        self.frozen_locals.retain(|k| saved_f.contains(k));
        let fb = eval_fb(self);
        format!(
            "(function() local ok, value = attempt(function() return {a_s} end); return if ok then (value :: {ann}) else {fb} end)()"
        )
    }

    #[inline(never)]
    fn emit_expr_parallel(&mut self, e: &Expr, op: parallel::Op, args: &[Expr]) -> String {
        self.need_parallel = true;
        let mut prefix_pure = true;
        let first_s = self.emit_expr_after(&mut prefix_pure, &args[0]);
        let shared_s = if op.has_shared() {
            self.emit_expr_after(&mut prefix_pure, &args[1])
        } else {
            "nil".into()
        };
        let worker = &args[args.len() - 1];
        let Some(Applied::Array(res_ty)) = Applied::of(e.ty.unwrap(), self.applied) else {
            unreachable!()
        };
        let item_ty = if op.is_map() {
            let Some(Applied::Array(it)) = Applied::of(args[0].ty.unwrap(), self.applied) else {
                unreachable!()
            };
            Some(it)
        } else {
            None
        };
        let shared_ty = if op.has_shared() {
            Some(args[1].ty.unwrap())
        } else {
            None
        };
        let in_sentinel = if item_ty.is_some_and(|it| array_uses_sentinel(it, self.applied)) {
            "present_none"
        } else {
            "nil"
        };
        let out_sentinel = if array_uses_sentinel(res_ty, self.applied) {
            "present_none"
        } else {
            "nil"
        };
        let restamp = if self.needs_restamp(res_ty) {
            format!(
                "function(_v: any): any return {} end",
                self.restamp_expr(res_ty, "_v")
            )
        } else {
            "nil".into()
        };
        let pack_item = if let Some(it) = item_ty.filter(|&it| self.needs_wire_pack(it)) {
            format!(
                "function(_v: any): any return {} end",
                self.wire_pack_expr(it, "_v")
            )
        } else {
            "nil".into()
        };
        let pack_shared = if let Some(st) = shared_ty.filter(|&st| self.needs_wire_pack(st)) {
            format!(
                "function(_v: any): any return {} end",
                self.wire_pack_expr(st, "_v")
            )
        } else {
            "nil".into()
        };
        let mut codec_fields = Vec::new();
        if let Some(it) = item_ty.filter(|&it| self.needs_restamp(it)) {
            codec_fields.push(format!(
                "inItem = function(_v: any): any return {} end",
                self.restamp_expr(it, "_v")
            ));
        }
        if let Some(st) = shared_ty.filter(|&st| self.needs_restamp(st)) {
            codec_fields.push(format!(
                "inShared = function(_v: any): any return {} end",
                self.restamp_expr(st, "_v")
            ));
        }
        if self.needs_wire_pack(res_ty) {
            codec_fields.push(format!(
                "outPack = function(_v: any): any return {} end",
                self.wire_pack_expr(res_ty, "_v")
            ));
        }
        let codec_def = if codec_fields.is_empty() {
            None
        } else {
            Some(format!("{{{}}}", codec_fields.join(", ")))
        };
        let (worker_id, worker_fn) = match &worker.kind {
            ExprKind::FunctionValue(n) => {
                let key = format!("f_{}_{}", n.text, if op.has_shared() { 2 } else { 1 });
                if self.parallel_worker_keys.insert(key.clone()) {
                    let call_args = if op.has_shared() { "_a, _s" } else { "_a" };
                    self.parallel_worker_defs.push(format!(
                        "parallel_workers[\"{key}\"] = function(_a: any, _s: any): any return functions.f_{}({call_args}) end\n",
                        n.text
                    ));
                    if let Some(cdef) = &codec_def {
                        self.parallel_worker_defs
                            .push(format!("parallel_codecs[\"{key}\"] = {cdef}\n"));
                    }
                }
                (format!("\"{key}\""), format!("parallel_workers[\"{key}\"]"))
            }
            ExprKind::Closure(params, body) => {
                let callable = Callable::of(worker.ty.unwrap(), self.applied).unwrap();
                let mut sig_parts: Vec<String> = params
                    .iter()
                    .zip(&callable.params)
                    .map(|(p, ty)| {
                        let name = if p.text == "_" {
                            "_".to_owned()
                        } else {
                            format!("v_{}", p.text)
                        };
                        format!("{name}: {}", ty.annotation(self.applied))
                    })
                    .collect();
                if !op.has_shared() {
                    sig_parts.push("_: any".into());
                }
                let sig = sig_parts.join(", ");
                let ret_ann = callable.result.annotation(self.applied);
                let has_ret = super::iteration::block_has_return(body);
                let has_try = super::iteration::block_has_try(body);
                let direct_ret =
                    has_ret && !has_try && super::iteration::direct_return_block(body);
                let saved_unfrozen = std::mem::take(&mut self.unfrozen_locals);
                let saved_frozen = std::mem::take(&mut self.frozen_locals);
                let saved_mutable = std::mem::take(&mut self.mutable);
                let saved_mutable_arrays = std::mem::take(&mut self.mutable_arrays);
                let saved_inout = std::mem::take(&mut self.inout);
                let saved_direct = std::mem::replace(&mut self.direct_return, direct_ret);
                let saved_io_ret = self.direct_inout_ret.take();
                let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
                let saved_pre = self.vec3_pre.take();
                let saved_vec3 = self.vec3_locals.clone();
                for p in params {
                    self.vec3_locals.remove(&p.text);
                }
                let saved_finite = self.finite_loop.take();
                let mut emitted = self.block(body, "    ");
                if callable.result == Type::Unit
                    && body.value.is_none()
                    && !crate::check::block_always_returns(body)
                {
                    emitted.push_str("    return true\n");
                }
                self.finite_loop = saved_finite;
                self.vec3_locals = saved_vec3;
                self.vec3_pre = saved_pre;
                self.return_vec3 = saved_ret_v3;
                self.direct_inout_ret = saved_io_ret;
                self.direct_return = saved_direct;
                self.inout = saved_inout;
                self.mutable_arrays = saved_mutable_arrays;
                self.mutable = saved_mutable;
                self.frozen_locals = saved_frozen;
                self.unfrozen_locals = saved_unfrozen;
                if has_ret && !direct_ret {
                    self.need_early_return = true;
                    emitted = format!(
                        "    return catch_return(function(): {ret_ann}\n{emitted}    end)\n"
                    );
                }
                if has_try {
                    self.need_try_result = true;
                    let Type::Applied(res_id) = callable.result else {
                        unreachable!("try inside parallel closure requires Result return type");
                    };
                    emitted = format!(
                        "    return catch_result(-{}, function(): {ret_ann}\n{emitted}    end)\n",
                        res_id + 1
                    );
                }
                let bound: HashSet<String> = params.iter().map(|p| p.text.clone()).collect();
                if !block_has_free_names(body, &bound) {
                    let key = format!(
                        "__pw_{}{}",
                        self.parallel_worker_prefix,
                        self.parallel_worker_defs.len()
                    );
                    self.parallel_worker_defs.push(format!(
                        "parallel_workers[\"{key}\"] = function({sig}): {ret_ann}\n{emitted}end\n"
                    ));
                    if let Some(cdef) = &codec_def {
                        self.parallel_worker_defs
                            .push(format!("parallel_codecs[\"{key}\"] = {cdef}\n"));
                    }
                    (format!("\"{key}\""), format!("parallel_workers[\"{key}\"]"))
                } else {
                    (
                        "nil".into(),
                        format!("function({sig}): {ret_ann}\n{emitted}end"),
                    )
                }
            }
            _ => {
                let checked = self.checked_callable(worker);
                let call_args = if op.has_shared() { "_a, _s" } else { "_a" };
                (
                    "nil".into(),
                    format!(
                        "(function(_f: any) return function(_a: any, _s: any): any return _f({call_args}) end end)({checked})"
                    ),
                )
            }
        };
        let ret_ann = e.ty.unwrap().annotation(self.applied);
        if op.is_map() {
            format!(
                "(parallel_ops.map({worker_id}, {worker_fn}, {first_s}, {shared_s}, {in_sentinel}, {out_sentinel}, {restamp}, {pack_item}, {pack_shared}) :: {ret_ann})"
            )
        } else {
            format!(
                "(parallel_ops.range({worker_id}, {worker_fn}, {first_s}, {shared_s}, {out_sentinel}, {restamp}, {pack_shared}) :: {ret_ann})"
            )
        }
    }

    fn emit_spatial_op(&mut self, op: spatial::Op, args: &[Expr]) -> String {
        if let Some(s) = self.emit_spatial_op_sroa(op, args) {
            return s;
        }
        use spatial::Op as S;
        match (op, args) {
            (S::X | S::Y | S::Z, [v]) => {
                let comp = match op {
                    S::X => 0,
                    S::Y => 1,
                    _ => 2,
                };
                if let ExprKind::Engine(engine::Operation::Spatial(inner), inner_args) = &v.kind {
                    if let [cf] = inner_args.as_slice() {
                        match inner {
                            S::Position => {
                                let idx = comp + 1;
                                return format!("({})[{idx}]", self.expr(cf));
                            }
                            S::RightVector => {
                                let idx = [4, 7, 10][comp];
                                return format!("({})[{idx}]", self.expr(cf));
                            }
                            S::UpVector => {
                                let idx = [5, 8, 11][comp];
                                return format!("({})[{idx}]", self.expr(cf));
                            }
                            S::LookVector => {
                                let idx = [6, 9, 12][comp];
                                return format!("(-({})[{idx}])", self.expr(cf));
                            }
                            _ => {}
                        }
                    }
                }
                let idx = comp + 1;
                format!("({})[{idx}]", self.expr(v))
            }
            (S::Magnitude, [v]) => {
                if let ExprKind::Engine(engine::Operation::Spatial(S::Delta), d_args) = &v.kind {
                    if let [a, b] = d_args.as_slice() {
                        self.need_spatial_helpers.insert("sp_dist");
                        let vals = self.emit_exprs_ordered(&[a.clone(), b.clone()]);
                        return format!("sp_dist({}, {})", vals[0], vals[1]);
                    }
                }
                self.need_spatial_helpers.insert("sp_mag");
                format!("sp_mag({})", self.expr(v))
            }
            (S::Dot, [_, _]) => {
                self.need_spatial_helpers.insert("sp_dot");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_dot({}, {})", vals[0], vals[1])
            }
            (S::Distance, [_, _]) => {
                self.need_spatial_helpers.insert("sp_dist");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_dist({}, {})", vals[0], vals[1])
            }
            (S::Vector, [_, _, _]) => {
                self.need_spatial_helpers.insert("sp_vec");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_vec({}, {}, {})", vals[0], vals[1], vals[2])
            }
            (S::Add, [_, _]) => {
                self.need_spatial_helpers.insert("sp_add");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_add({}, {})", vals[0], vals[1])
            }
            (S::Delta, [_, _]) => {
                self.need_spatial_helpers.insert("sp_delta");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_delta({}, {})", vals[0], vals[1])
            }
            (S::Scale, [_, _]) => {
                self.need_spatial_helpers.insert("sp_scale");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_scale({}, {})", vals[0], vals[1])
            }
            (S::Cross, [_, _]) => {
                self.need_spatial_helpers.insert("sp_cross");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_cross({}, {})", vals[0], vals[1])
            }
            (S::RightVector, [cf]) => {
                self.need_spatial_helpers.insert("sp_right");
                format!("sp_right({})", self.expr(cf))
            }
            (S::UpVector, [cf]) => {
                self.need_spatial_helpers.insert("sp_up");
                format!("sp_up({})", self.expr(cf))
            }
            (S::LookVector, [cf]) => {
                self.need_spatial_helpers.insert("sp_look");
                format!("sp_look({})", self.expr(cf))
            }
            (S::Position, [cf]) => {
                self.need_spatial_helpers.insert("sp_pos");
                format!("sp_pos({})", self.expr(cf))
            }
            (S::LerpVector, [_, _, _]) => {
                self.need_spatial_helpers.insert("sp_lerp_vec");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_lerp_vec({}, {}, {})", vals[0], vals[1], vals[2])
            }
            (S::DirectionToLocal, [_, _]) => {
                self.need_spatial_helpers.insert("sp_dir_local");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_dir_local({}, {})", vals[0], vals[1])
            }
            (S::DirectionToWorld, [_, _]) => {
                self.need_spatial_helpers.insert("sp_dir_world");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_dir_world({}, {})", vals[0], vals[1])
            }
            (S::PointToLocal, [_, _]) => {
                self.need_spatial_helpers.insert("sp_pt_local");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_pt_local({}, {})", vals[0], vals[1])
            }
            (S::PointToWorld, [_, _]) => {
                self.need_spatial_helpers.insert("sp_pt_world");
                let vals = self.emit_exprs_ordered(args);
                format!("sp_pt_world({}, {})", vals[0], vals[1])
            }
            _ => format!(
                "engine.spatial.{}({})",
                op.name(),
                self.emit_exprs_ordered(args).join(", ")
            ),
        }
    }

    fn emit_inline_call(&mut self, name: &Name, args: &[Expr]) -> Option<String> {
        if !self.release || self.inline_depth >= 2 {
            return None;
        }
        let &f = self.inline_fns.get(&name.text)?;
        if !self.inline_proofs.contains_key(&name.text) {
            return None;
        }
        if args.len() != f.params.len() || args.iter().any(expr_has_inout) {
            return None;
        }
        let body_expr = f.body.value.as_deref()?;
        let mut uses: Vec<(usize, usize)> = vec![(0, 0); f.params.len()];
        let param_idx: HashMap<&str, usize> = f
            .params
            .iter()
            .enumerate()
            .map(|(i, (p, _))| (p.text.as_str(), i))
            .collect();
        count_inline_param_uses(body_expr, &param_idx, false, &mut uses);
        let mut non_cheap_count = 0usize;
        for (i, arg) in args.iter().enumerate() {
            if self.is_cheap_pure(arg) {
                continue;
            }
            let (total, cond) = uses[i];
            if total != 1 || cond != 0 || !self.is_inline_safe_arg(arg) {
                return None;
            }
            non_cheap_count += 1;
            if non_cheap_count > 1 {
                return None;
            }
        }
        let mut subst = HashMap::with_capacity(args.len());
        let mut new_vec3 = HashMap::new();
        for (arg, (param, ty)) in args.iter().zip(&f.params) {
            let pass_scalarized = self.sroa_enabled
                && *ty == Type::Spatial(spatial::Kind::Vector)
                && match &arg.kind {
                    ExprKind::Name(n) => self.vec3_locals.contains_key(&n.text),
                    ExprKind::Engine(engine::Operation::Spatial(_), _) => true,
                    _ => false,
                };
            if pass_scalarized {
                if let Some(xyz) = self.emit_vec3_inline(arg) {
                    new_vec3.insert(param.text.clone(), xyz);
                    continue;
                }
            }
            let emitted = self.expr(arg);
            let wrapped = wrap_term(&emitted);
            subst.insert(param.text.clone(), wrapped);
        }
        let saved_subst = std::mem::replace(&mut self.param_subst, subst);
        let saved_vec3 = std::mem::replace(&mut self.vec3_locals, new_vec3);
        let saved_inout = std::mem::take(&mut self.inout);
        let saved_mutable = std::mem::take(&mut self.mutable);
        let saved_unfrozen = std::mem::take(&mut self.unfrozen_locals);
        let saved_frozen = std::mem::take(&mut self.frozen_locals);
        let fn_proofs = self.inline_proofs.remove(&name.text).unwrap();
        let prev_proofs = std::mem::replace(&mut self.proofs, fn_proofs);
        self.inline_depth += 1;
        let out = self.expr(body_expr);
        self.inline_depth -= 1;
        let fn_proofs = std::mem::replace(&mut self.proofs, prev_proofs);
        self.inline_proofs.insert(name.text.clone(), fn_proofs);
        self.param_subst = saved_subst;
        self.vec3_locals = saved_vec3;
        self.inout = saved_inout;
        self.mutable = saved_mutable;
        self.unfrozen_locals = saved_unfrozen;
        self.frozen_locals = saved_frozen;
        Some(out)
    }
}

fn count_inline_param_uses(
    e: &Expr,
    params: &HashMap<&str, usize>,
    conditional: bool,
    uses: &mut [(usize, usize)],
) {
    use ExprKind::*;
    match &e.kind {
        Name(n) => {
            if let Some(&idx) = params.get(n.text.as_str()) {
                uses[idx].0 += 1;
                if conditional {
                    uses[idx].1 += 1;
                }
            }
        }
        Not(x) | Neg(x) | BitNot(x) | Field(x, _) | NumericUnary(_, x) => {
            count_inline_param_uses(x, params, conditional, uses);
        }
        Bin(op, a, b) => {
            count_inline_param_uses(a, params, conditional, uses);
            let rhs_cond = conditional || matches!(op, Op::And | Op::Or);
            count_inline_param_uses(b, params, rhs_cond, uses);
        }
        MathOp(_, xs) | Tuple(xs) => {
            for x in xs {
                count_inline_param_uses(x, params, conditional, uses);
            }
        }
        Engine(engine::Operation::Spatial(sp), xs) if sp.binding().is_none() => {
            for x in xs {
                count_inline_param_uses(x, params, conditional, uses);
            }
        }
        Construct(_, _, fields, None) => {
            for (_, v) in fields {
                count_inline_param_uses(v, params, conditional, uses);
            }
        }
        If(c, yes, no) => {
            count_inline_param_uses(c, params, conditional, uses);
            if let Some(v) = &yes.value {
                count_inline_param_uses(v, params, true, uses);
            }
            if let Some(v) = &no.value {
                count_inline_param_uses(v, params, true, uses);
            }
        }
        _ => {}
    }
}
