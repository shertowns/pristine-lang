use super::*;

pub(super) const EXPR_CHUNK: usize = 24;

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
    let Some(rest) = s.strip_prefix(prefix) else {
        return false;
    };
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
        && (s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
            || is_single_call_or_grouped(s, "chk_i")
            || is_single_call_or_grouped(s, ""));
    if simple {
        s.to_owned()
    } else {
        format!("({s})")
    }
}

fn block_has_free_names_with<'a>(
    block: &Block,
    base: &HashSet<String>,
    extra: impl IntoIterator<Item = &'a str>,
) -> bool {
    let mut inner = base.clone();
    inner.extend(extra.into_iter().map(str::to_owned));
    block_has_free_names(block, &inner)
}

fn block_has_free_names(block: &Block, bound: &HashSet<String>) -> bool {
    let mut scope = bound.clone();
    for s in &block.statements {
        let hit = match s {
            Statement::Let(n, _, e) | Statement::Var(n, _, e) | Statement::PayloadLet(n, e) => {
                if expr_has_free_names(e, &scope) {
                    return true;
                }
                scope.insert(n.text.clone());
                false
            }
            Statement::LetTuple(ns, e) => {
                if expr_has_free_names(e, &scope) {
                    return true;
                }
                scope.extend(ns.iter().map(|n| n.text.clone()));
                false
            }
            Statement::Assign(p, _)
            | Statement::MapSet(p, ..)
            | Statement::MapRemove(p, ..)
            | Statement::ArraySet(p, ..)
            | Statement::IndexSet(p, ..) => {
                !scope.contains(&p.root.text)
                    || s.try_for_each_child(|c| {
                        check_child(
                            c,
                            |e| expr_has_free_names(e, &scope),
                            |b| block_has_free_names(b, &scope),
                        )
                    })
                    .is_break()
            }
            Statement::Discard(_)
            | Statement::Assert(_)
            | Statement::WhileBounded(..)
            | Statement::Defer(..) => s
                .try_for_each_child(|c| {
                    check_child(
                        c,
                        |e| expr_has_free_names(e, &scope),
                        |b| block_has_free_names(b, &scope),
                    )
                })
                .is_break(),
            Statement::If(binding, c, a, b) => {
                expr_has_free_names(c, &scope)
                    || block_has_free_names(b, &scope)
                    || match binding {
                        Some(n) => block_has_free_names_with(a, &scope, [n.text.as_str()]),
                        None => block_has_free_names(a, &scope),
                    }
            }
            Statement::ForArray(n, src, body) | Statement::ForSet(n, src, body, _) => {
                expr_has_free_names(src, &scope)
                    || block_has_free_names_with(body, &scope, [n.text.as_str()])
            }
            Statement::ForMap(k, v, src, body) => {
                expr_has_free_names(src, &scope)
                    || block_has_free_names_with(body, &scope, [k.text.as_str(), v.text.as_str()])
            }
            Statement::ForRange(n, lo, hi, body) => {
                expr_has_free_names(lo, &scope)
                    || expr_has_free_names(hi, &scope)
                    || block_has_free_names_with(body, &scope, [n.text.as_str()])
            }
            _ => true,
        };
        if hit {
            return true;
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
        Int(_)
        | Number(_)
        | Bool(_)
        | String(_)
        | Unit
        | FunctionValue(_)
        | EmptyMap
        | EmptySet
        | RobloxEnum(..)
        | Asset(..)
        | Scene(_)
        | LoopExit(_)
        | Return(_)
        | Not(_)
        | Neg(_)
        | BitNot(_)
        | Field(..)
        | CheckedPayload(_)
        | ExtractOption(_)
        | NumericUnary(..)
        | ConstructionBound(..)
        | Try(_)
        | Rebind(_)
        | JsonEncode(_)
        | JsonDecode(..)
        | OptionBlock(_)
        | Bin(..)
        | ArrayRepeat(..)
        | MapGet(..)
        | MapOptionGet(..)
        | MapContains(..)
        | ArrayGet(..)
        | Default(..)
        | ProfileScope(..)
        | Array(_)
        | Tuple(_)
        | Call(..)
        | Bracket(..)
        | Engine(..)
        | Variant(..)
        | Instantiate(..)
        | Primitive(..)
        | MathOp(..)
        | StringOp(..)
        | Method(..)
        | Invoke(..)
        | Construct(..)
        | Block(_)
        | If(..) => e
            .try_for_each_child(|c| {
                check_child(
                    c,
                    |x| expr_has_free_names(x, bound),
                    |b| block_has_free_names(b, bound),
                )
            })
            .is_break(),
        IfLet(n, c, a, b) => {
            expr_has_free_names(c, bound)
                || block_has_free_names(b, bound)
                || block_has_free_names_with(a, bound, [n.text.as_str()])
        }
        Match(v, arms) => {
            expr_has_free_names(v, bound)
                || arms.iter().any(|arm| {
                    block_has_free_names_with(
                        &arm.body,
                        bound,
                        arm.bindings.iter().map(|b| b.text.as_str()),
                    )
                })
        }
        Closure(ps, b) | EventHandler(ps, b) => {
            block_has_free_names_with(b, bound, ps.iter().map(|p| p.text.as_str()))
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
            Bin(Op::Add | Op::Sub | Op::Mul, a, b) if e.ty.is_some_and(|t| t.is_number()) => {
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
        self.bounded_expr(e, |this| this.float_tree_inner(e))
    }

    fn float_tree_inner(&mut self, e: &Expr) -> String {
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
                            status: if proof.is_some() {
                                "elided"
                            } else {
                                "retained"
                            },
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
                    if let (Some([ax, ay, az]), Some([bx, by, bz])) = (
                        self.emit_vec3_inline(&args[0]),
                        self.emit_vec3_inline(&args[1]),
                    ) {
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
                engine::Operation::Spatial(
                    S::Position | S::RightVector | S::UpVector | S::LookVector,
                ),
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

    fn read_base_if_no_io(&mut self, base: &Expr, args: &[Expr]) -> String {
        if !args.iter().any(expr_has_inout) {
            self.raw_read(base)
        } else {
            self.expr(base)
        }
    }

    fn emit_handler(&mut self, arg: &Expr) -> String {
        if matches!(arg.kind, ExprKind::EventHandler(..)) {
            self.expr(arg)
        } else {
            self.checked_callable(arg)
        }
    }

    fn emit_map_lookup(
        &mut self,
        base: &Expr,
        key: &Expr,
        paths: &maps::KeyPaths,
    ) -> (bool, String, String) {
        let flat = is_flat_map_key(key.ty);
        let mut prefix_pure = self.can_delay(base);
        let base_s = if flat {
            self.read_base_if_no_io(base, std::slice::from_ref(key))
        } else {
            self.expr(base)
        };
        let key_s = self.emit_expr_after(&mut prefix_pure, key);
        let key_arg = if flat {
            key_s
        } else {
            paths.luau(&key_s, key.ty.unwrap())
        };
        (flat, base_s, key_arg)
    }

    fn emit_roblox_prop(
        &mut self,
        base: &Expr,
        class: HandleClass,
        prop: bindings::properties::PropertyId,
        write_val: Option<&Expr>,
    ) -> String {
        let spec = bindings::properties::get(prop);
        let is_enum = spec.ty.is_enum();
        let spatial = if spec.ty.needs_spatial() {
            "engine.spatial"
        } else {
            "nil"
        };
        let raw = format!("engine.propRaw({}, {:?})", self.expr(base), class.name());
        if let Some(value) = write_val {
            let val_s = self.expr_no_pre(value);
            format!(
                "writeRobloxProp({raw}, {:?}, {:?}, {is_enum}, {val_s}, {spatial})",
                spec.name,
                spec.ty.runtime_tag()
            )
        } else {
            format!(
                "readRobloxProp({raw}, {:?}, {:?}, {is_enum}, {spatial})",
                spec.name,
                spec.ty.runtime_tag()
            )
        }
    }

    fn emit_safe_primitive(
        &mut self,
        e: &Expr,
        op: &failure::Primitive,
        args: &[Expr],
    ) -> Option<String> {
        if matches!(op, failure::Primitive::Sqrt) && self.float_proofs.is_non_negative(&args[0]) {
            return Some(format!("math.sqrt({})", self.expr(&args[0])));
        }
        let divide = match op {
            failure::Primitive::DivFloor if self.proofs.is_div_floor_safe(e) => true,
            failure::Primitive::Mod if self.proofs.is_mod_safe(e) => false,
            _ => return None,
        };
        // The range proof eliminates a check, never the left-to-right read
        // before a possible write-back in the divisor.
        if expr_has_inout(&args[1]) {
            let body = if divide {
                "math.floor(_lhs / _rhs)"
            } else {
                "(_lhs % _rhs)"
            };
            return Some(self.emit_bound_args(&[("_lhs", &args[0]), ("_rhs", &args[1])], body));
        }
        let vals = self.emit_exprs_ordered(args);
        let (a, b) = (wrap_term(&vals[0]), wrap_term(&vals[1]));
        Some(if divide {
            format!("math.floor({a} / {b})")
        } else {
            format!("({a} % {b})")
        })
    }

    pub(super) fn emit_primitive_call(&mut self, op: &failure::Primitive, args: &[Expr]) -> String {
        self.helpers.insert(op.luau().into());
        if let failure::Primitive::Refine(bounds) = op {
            format!(
                "n_refine({}, {:e}, {:e})",
                self.expr(&args[0]),
                bounds.lower(),
                bounds.upper()
            )
        } else {
            format!(
                "n_{}({})",
                op.luau(),
                self.emit_exprs_ordered(args).join(", ")
            )
        }
    }

    pub(super) fn emit_array_lit(&mut self, e: &Expr, items: &[Expr], freeze: bool) -> String {
        let ann = e.ty.unwrap().annotation(self.applied);
        if items.is_empty() {
            return if freeze {
                self.need_empty_array = true;
                format!("(empty_array :: {ann})")
            } else {
                "{}".into()
            };
        }
        let Some(Applied::Array(item_ty)) = Applied::of(e.ty.unwrap(), self.applied) else {
            unreachable!()
        };
        let elems = self
            .emit_exprs_ordered(items)
            .into_iter()
            .map(|s| self.encode_array_item(item_ty, s))
            .collect::<Vec<_>>()
            .join(", ");
        if freeze {
            format!("table.freeze({{{elems}}} :: {ann})")
        } else {
            format!("({{{elems}}} :: {ann})")
        }
    }

    pub(super) fn emit_array_repeat(
        &mut self,
        e: &Expr,
        val: &Expr,
        count: &Expr,
        freeze: bool,
    ) -> String {
        let Some(Applied::Array(item_ty)) = Applied::of(e.ty.unwrap(), self.applied) else {
            unreachable!()
        };
        let ann = e.ty.unwrap().annotation(self.applied);
        let body = if !self.is_cheap_pure(val) || !self.is_cheap_pure(count) {
            let item = self.encode_array_item(item_ty, "_item".into());
            self.emit_bound_args(
                &[("_item", val), ("_count", count)],
                &format!("table.create(math.max(0, _count), {item})"),
            )
        } else {
            let val_s = self.expr(val);
            let count_s = self.expr(count);
            let val_enc = self.encode_array_item(item_ty, val_s);
            format!("table.create(math.max(0, {count_s}), {val_enc})")
        };
        // table.create widens its generic element to boolean. Reassert
        // the checked element type through a table with erased elements.
        let body = if item_ty == Type::Unit {
            format!("({body} :: {{any}})")
        } else {
            body
        };
        if freeze {
            format!("table.freeze({body} :: {ann})")
        } else {
            format!("({body} :: {ann})")
        }
    }

    pub(super) fn emit_closure_fn(
        &mut self,
        params: &[Name],
        body: &Block,
        ty: Type,
        extra_param: Option<&str>,
    ) -> String {
        let callable = Callable::of(ty, self.applied).unwrap();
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
        if let Some(extra) = extra_param {
            sig_parts.push(extra.to_owned());
        }
        let sig = sig_parts.join(", ");
        let ret_ann = callable.result.annotation(self.applied);
        let has_ret = super::iteration::block_has_return(body);
        let has_try = super::iteration::block_has_try(body);
        let direct_ret = has_ret
            && !has_try
            && self.spare_locals > 0
            && super::iteration::direct_return_block(body);
        let names: Vec<&str> = params.iter().map(|p| p.text.as_str()).collect();
        let mut emitted = self.with_nested_fn(|this| {
            let saved_unfrozen = std::mem::take(&mut this.unfrozen_locals);
            let saved_frozen = std::mem::take(&mut this.frozen_locals);
            let saved_mutable = std::mem::take(&mut this.mutable);
            let saved_mutable_arrays = std::mem::take(&mut this.mutable_arrays);
            let saved_inout = std::mem::take(&mut this.inout);
            let saved_finite = this.finite_loop.take();
            this.direct_return = direct_ret;
            let emit =
                |this: &mut Self| this.with_vec3_shadow(&names, |this| this.block(body, "    "));
            let mut out = if has_ret || has_try {
                this.with_expression_scope(emit)
            } else {
                this.with_outline_inputs(params.iter().zip(callable.params.iter().copied()), emit)
            };
            if callable.result == Type::Unit
                && body.value.is_none()
                && !crate::check::block_always_returns(body)
            {
                out.push_str("    return true\n");
            }
            this.finite_loop = saved_finite;
            this.inout = saved_inout;
            this.mutable_arrays = saved_mutable_arrays;
            this.mutable = saved_mutable;
            this.frozen_locals = saved_frozen;
            this.unfrozen_locals = saved_unfrozen;
            out
        });
        if has_ret && !direct_ret {
            self.need_early_return = true;
            emitted = format!("    return catch_return(function(): {ret_ann}\n{emitted}    end)\n");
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

    fn closure_value(&mut self, params: &[Name], body: &Block, ty: Type) -> String {
        let Type::Applied(id) = ty else {
            unreachable!()
        };
        let callable = Callable::of(ty, self.applied).unwrap();
        let func = self.emit_closure_fn(params, body, ty, None);
        let spatial = self
            .has_spatial
            .then(|| module::spatial_wrap_kind(callable.result, self.applied, self.declarations))
            .flatten();
        // Even when Luau reuses the function object, each evaluation has its
        // own Pristine identity. A no-argument scalar needs no host adapter.
        if params.is_empty() && spatial.is_none() {
            return format!(
                "seal(-{}, {{invoke = {func}, identity = newproxy(false)}})",
                id + 1
            );
        }
        self.need_seal_closure = true;
        let guards = self.entry_guards(params.iter().zip(callable.params.iter().copied()), true);
        let mut signature = String::from("_body: any");
        let mut args = Vec::new();
        for (i, ty) in callable.params.iter().enumerate() {
            signature.push_str(&format!(", arg_{i}: {}", ty.annotation(self.applied)));
            args.push(format!("arg_{i}"));
        }
        let call = format!("_body({})", args.join(", "));
        let result = match spatial {
            Some(kind) => module::wrap_spatial_value(&call, kind),
            None => call,
        };
        format!("seal_closure(-{}, {func}, function({signature}): any\n{guards}    return {result}\nend)", id + 1)
    }

    #[inline(never)]
    fn emit_expr_after(&mut self, prefix_pure: &mut bool, e: &Expr) -> String {
        if *prefix_pure {
            let s = self.expr(e);
            *prefix_pure = self.can_delay(e);
            s
        } else {
            self.expr_no_pre(e)
        }
    }

    // When a runtime call rearranges operands, evaluate them once in source
    // order. Keep the bindings inside this expression, including in lazy arms.
    fn emit_bound_args(&mut self, args: &[(&str, &Expr)], body: &str) -> String {
        self.with_nested_fn(|this| {
            let mut out = String::from("(function()\n");
            for &(name, arg) in args {
                let ty = arg.ty.unwrap().annotation(this.applied);
                let value = this.expr(arg);
                emitln!(out, "  local {name}: {ty} = {value}");
            }
            write!(out, "  return {body}\nend)()").unwrap();
            out
        })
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

    pub(super) fn with_expression_scope<R>(&mut self, render: impl FnOnce(&mut Self) -> R) -> R {
        if self.expr_depth == 0 {
            return render(self);
        }
        let depth = std::mem::take(&mut self.expr_depth);
        let outer = std::mem::take(&mut self.outlined);
        let value = render(self);
        self.expr_depth = depth;
        self.outlined = outer;
        value
    }

    // Definitions can move outside the binding scope if each helper
    // receives the values it needs from the original point of use.
    fn with_outline_inputs<'b, R>(
        &mut self,
        inputs: impl IntoIterator<Item = (&'b Name, Type)>,
        render: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if self.expr_depth == 0 {
            return render(self);
        }
        let start = self.outlined.bindings.len();
        for (binding, ty) in inputs {
            if binding.text == "_" {
                continue;
            }
            let name = format!("v_{}", binding.text);
            if self.outlined.bindings.len() >= MAX_OUTLINE_INPUTS
                || self.outlined.bindings.iter().any(|(n, _)| *n == name)
            {
                self.outlined.bindings.truncate(start);
                return self.with_expression_scope(render);
            }
            self.outlined.bindings.push((name, ty));
        }
        let result = render(self);
        self.outlined.bindings.truncate(start);
        result
    }

    // Scalarized Vector3 parameters consume three Luau arguments. Charge
    // the actual signature even when the call can bypass expression emission
    // via a direct return or writeback.
    pub(super) fn call_weight(&self, name: &Name, arity: usize) -> usize {
        let vectors = self.scalar_vec3_fns.get(&name.text).map_or(0, |sig| {
            sig.param_vec3
                .iter()
                .filter(|&&is_vector| is_vector)
                .count()
        });
        (arity + 2 * vectors).div_ceil(2).max(1)
    }

    // A chain of Luau calls keeps each pending call and its earlier
    // arguments in registers. Split deep expressions into sibling local
    // functions with explicit result types. This also keeps each syntax
    // tree small enough for Luau's type checker. Only the definitions
    // move. Calls still execute after earlier arguments and in lazy arms.
    fn bounded_expr(&mut self, e: &Expr, render: impl FnOnce(&mut Self) -> String) -> String {
        const MAX_HELPERS: usize = 32;
        // Even a scalarized input takes at most three captures. Reserve
        // room for the group and the arithmetic/collection helpers.
        const MAX_CAPTURE_NODES: usize = 48;
        let depth = self.expr_depth;
        if !matches!(
            e.kind,
            ExprKind::Name(..)
                | ExprKind::Bin(..)
                | ExprKind::Call(..)
                | ExprKind::Bracket(..)
                | ExprKind::Invoke(..)
                | ExprKind::Method(..)
                | ExprKind::Engine(..)
                | ExprKind::MathOp(..)
                | ExprKind::NumericUnary(..)
                | ExprKind::Neg(..)
                | ExprKind::BitNot(..)
                | ExprKind::Not(..)
                | ExprKind::Match(..)
                | ExprKind::Block(..)
                | ExprKind::If(..)
                | ExprKind::IfLet(..)
                | ExprKind::Closure(..)
                | ExprKind::Default(..)
                | ExprKind::StringOp(..)
                | ExprKind::Array(..)
                | ExprKind::ArrayRepeat(..)
                | ExprKind::Variant(..)
                | ExprKind::Tuple(..)
                | ExprKind::Construct(..)
                | ExprKind::Field(..)
                | ExprKind::Try(..)
                | ExprKind::CheckedPayload(..)
                | ExprKind::Rebind(..)
                | ExprKind::ConstructionBound(..)
                | ExprKind::JsonEncode(..)
                | ExprKind::JsonDecode(..)
                | ExprKind::ArrayGet(..)
                | ExprKind::MapGet(..)
                | ExprKind::Primitive(..)
                | ExprKind::ExtractOption(..)
                | ExprKind::MapOptionGet(..)
                | ExprKind::MapContains(..)
        ) {
            // Never lift a reference across a binding or closure boundary.
            return self.with_expression_scope(render);
        }
        // A wide call keeps its entire argument range live. Charge one
        // level per pair, so nesting even a few wide calls forces a split.
        // A wide root also needs its own frame when the caller has many
        // live locals. Table constructors flush their fields in batches.
        let weight = match &e.kind {
            ExprKind::Name(_) => 0,
            // An expression-position match nests a function, condition
            // and return inside its surrounding operand.
            ExprKind::Match(..)
            | ExprKind::Block(..)
            | ExprKind::IfLet(..)
            | ExprKind::Closure(..) => 4,
            ExprKind::If(..) => 2,
            ExprKind::Call(name, args) => self.call_weight(name, args.len()),
            ExprKind::Bracket(_, args)
            | ExprKind::Invoke(_, args)
            | ExprKind::Method(_, _, args) => args.len().div_ceil(2).max(1),
            _ => 1,
        };
        let high_capture =
            self.spare_locals <= self.local_fns.len() + 2 * self.vec3_locals.len() + 16;
        let split = depth > 0
            && (depth + weight > EXPR_CHUNK
                || high_capture && self.outlined.nodes >= MAX_CAPTURE_NODES);
        let wide = depth == 0 && weight > EXPR_CHUNK;
        if split && self.outlined.siblings.is_none() && self.outlined.locals >= MAX_HELPERS {
            // Many deep siblings can otherwise overflow Luau's local
            // limit. Indexed siblings do not consume additional locals,
            // and a wrapper around them would capture all their inputs.
            let ty = e.ty.unwrap().annotation(self.applied);
            let body = self.with_expression_scope(|this| {
                this.with_nested_fn(|nested| nested.bounded_expr(e, render))
            });
            return format!("(function(): {ty} return {body} end)()");
        }
        self.expr_depth = if split { weight } else { depth + weight };
        let value = if split {
            // A wrapper which defines its helpers also captures the union
            // of their upvalues. Near Luau's 200-upvalue limit, build each
            // closure in the caller instead. Only calls cross this boundary,
            // so mutable reads, errors and short circuiting stay in order.
            if self.outlined.locals == 0 && high_capture {
                self.outlined.siblings = Some(self.fresh_tmp());
            }
            self.outlined.locals += 1;
            let slot = self.outlined.locals;
            let ty = e.ty.unwrap().annotation(self.applied);
            let outer_nodes = std::mem::replace(&mut self.outlined.nodes, 1);
            let expression = self.with_nested_fn(render);
            self.outlined.nodes = outer_nodes;
            let (params, args) = self.outline_parameters(&expression);
            if let Some(group) = &self.outlined.siblings {
                emitln!(
                    self.outlined.definitions,
                    "[{slot}] = function({params}): {ty} return {expression} end,"
                );
                format!("({group}[{slot}]({args}) :: {ty})")
            } else {
                let temp = self.fresh_tmp();
                emitln!(
                    self.outlined.definitions,
                    "local function {temp}({params}): {ty} return {expression} end"
                );
                format!("{temp}({args})")
            }
        } else {
            self.outlined.nodes += 1;
            if wide {
                self.with_nested_fn(render)
            } else {
                render(self)
            }
        };
        self.expr_depth = depth;
        if depth == 0 {
            self.outlined.nodes = 0;
        }
        if depth == 0 && (wide || self.outlined.locals != 0) {
            let outlines = std::mem::take(&mut self.outlined);
            let definitions = outlines.definitions;
            let ty = e.ty.unwrap().annotation(self.applied);
            if let Some(group) = outlines.siblings {
                return format!(
                    "(function({group}: {{any}}): {ty} return {value} end)({{\n{definitions}}})"
                );
            }
            format!("(function(): {ty}\n{definitions}return {value} end)()")
        } else {
            value
        }
    }

    fn outline_parameters(&self, expression: &str) -> (String, String) {
        let mut params = Vec::new();
        let mut args = Vec::new();
        if let Some(group) = &self.outlined.siblings {
            params.push(format!("{group}: {{any}}"));
            args.push(group.as_str());
        }
        if !self.outlined.bindings.is_empty() {
            let mut used = HashSet::new();
            visit_identifiers(expression, |s| {
                if !s.after_dot_or_colon {
                    used.insert(&expression[s.start..s.end]);
                }
            });
            for (name, ty) in &self.outlined.bindings {
                if used.contains(name.as_str()) {
                    params.push(format!("{name}: {}", ty.annotation(self.applied)));
                    args.push(name);
                }
            }
        }
        (params.join(", "), args.join(", "))
    }

    pub(super) fn expr(&mut self, e: &Expr) -> String {
        with_stack(|| self.bounded_expr(e, |this| this.expr_inner(e)))
    }

    fn expr_inner(&mut self, e: &Expr) -> String {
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
                if matches!(
                    Applied::of(e.ty.unwrap(), self.applied),
                    Some(Applied::Map(..))
                ) {
                    let snapshot = self.map_helper("map_snapshot");
                    return format!(
                        "({snapshot}({raw}) :: {})",
                        e.ty.unwrap().annotation(self.applied)
                    );
                }
                if matches!(
                    Applied::of(e.ty.unwrap(), self.applied),
                    Some(Applied::Array(_))
                ) {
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
                "(function(): true (v_{} :: any).drop(); return true end)()",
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
                        emitln!(out, "fields.f_{} = {v}", n.text);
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
                let input = input.as_ref().map_or_else(
                    || "nil".into(),
                    |e| self.emit_expr_after(&mut prefix_pure, e),
                );
                let limit = limit.as_ref().map_or_else(
                    || "nil".into(),
                    |v| self.emit_expr_after(&mut prefix_pure, v),
                );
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
                    let handler = self.emit_handler(&args[0]);
                    format!("task_state.connection(task_state.subscribe({endpoint}.listen, {handler}, nil))")
                }
            }
            ExprKind::RemoteSend(name, _, payload) => {
                format!("wire_senders[{:?}]({})", name.text, self.expr(payload))
            }
            ExprKind::Sleep(seconds) => {
                let msg = err_msg(
                    self.release,
                    "R0002",
                    &format!("negative sleep at {}", self.location(e.span.start)),
                );
                format!("task_state.sleep({}, '{msg}')", self.expr(seconds))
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
            // A plain literal widens to boolean in inferred table fields
            // and in the local temporaries used for record updates.
            ExprKind::Unit => "(true :: true)".into(),
            ExprKind::FunctionValue(n) => {
                let Type::Applied(id) = e.ty.unwrap() else {
                    unreachable!()
                };
                format!(
                    "seal(-{}, {{invoke = functions.entry_{}, identity = {:?}}})",
                    id + 1,
                    n.text,
                    n.text
                )
            }
            ExprKind::Rebind(base) => {
                let Type::Applied(from) = base.ty.unwrap() else {
                    unreachable!()
                };
                let check = self.callable_body("_c", from);
                // Change only the registered signature, preserving closure identity.
                format!(
                    "(function(_c: any): any {check}; return seal(-{}, table.clone(_c)) end)({})",
                    applied_id(e),
                    self.expr(base)
                )
            }
            ExprKind::InoutTransform(name) => {
                format!("shared.inout_transform(functions.f_{})", name.text)
            }
            ExprKind::Atom(_, value) => {
                format!("shared.atom(-{}, {})", applied_id(e), self.expr(value))
            }
            ExprKind::EmptySet if composite_set(&self.applied[applied_id(e) - 1]).is_some() => {
                format!("{}(-{})", self.map_helper("map_new"), applied_id(e))
            }
            ExprKind::EmptySet => format!("seal(-{}, {{}})", applied_id(e)),
            ExprKind::Transform(param, body) => self.with_vec3_boundary(|this| {
                this.with_vec3_shadow(&[&param.text], |this| {
                    format!(
                        "function(v_{}: any): any return {} end",
                        param.text,
                        this.expr(body)
                    )
                })
            }),
            ExprKind::Method(base, op, args)
                if op.text == "transact"
                    && matches!(
                        Applied::of(base.ty.unwrap(), self.applied),
                        Some(Applied::Atom(_))
                    ) =>
            {
                let ExprKind::InoutTransform(name) = &args[0].kind else {
                    unreachable!()
                };
                let mut prefix_pure = true;
                let base_s = self.emit_expr_after(&mut prefix_pure, base);
                let request = args
                    .get(1)
                    .map(|arg| format!(", {}", self.emit_expr_after(&mut prefix_pure, arg)))
                    .unwrap_or_default();
                format!(
                    "shared.transact({base_s}, functions.f_{}{request})",
                    name.text
                )
            }
            ExprKind::Method(base, op, args)
                if matches!(
                    Applied::of(base.ty.unwrap(), self.applied),
                    Some(Applied::Atom(_) | Applied::Set(_))
                ) =>
            {
                let mut prefix_pure = true;
                let mut vals = Vec::with_capacity(1 + args.len());
                vals.push(self.emit_expr_after(&mut prefix_pure, base));
                for x in args {
                    vals.push(self.emit_expr_after(&mut prefix_pure, x));
                }
                let values = vals.join(", ");
                let runtime = if let Type::Applied(id) = base.ty.unwrap() {
                    if composite_set(&self.applied[id]).is_some() {
                        "value_set"
                    } else {
                        "shared"
                    }
                } else {
                    unreachable!()
                };
                format!("{runtime}.{}({values})", op.text)
            }
            ExprKind::Method(base, op, args)
                if matches!(
                    Applied::of(base.ty.unwrap(), self.applied),
                    Some(Applied::Array(_))
                ) =>
            {
                self.emit_expr_array_method(e, base, op, args)
            }
            ExprKind::Method(base, op, _)
                if op.text == "len"
                    && matches!(
                        Applied::of(base.ty.unwrap(), self.applied),
                        Some(Applied::Map(..))
                    ) =>
            {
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
                        spatial::Kind::BorderStrokePosition
                            .enum_code("Inner")
                            .unwrap(),
                    )
                    .luau_literal();
                    return self.emit_bound_args(
                        &[
                            ("_view", base),
                            ("_label", &args[0]),
                            ("_color", &args[1]),
                            ("_width", &args[2]),
                            ("_transparency", &args[3]),
                        ],
                        &format!("ui_runtime.stroke_name(ui_runtime.stroke(_view, _color, _width, _transparency, {border}, {inner}), _label)"),
                    );
                }
                let mut prefix_pure = true;
                let mut values = vec![self.emit_expr_after(&mut prefix_pure, base)];
                for arg in args {
                    values.push(if matches!(arg.kind, ExprKind::EventHandler(..)) {
                        self.emit_expr_after(&mut prefix_pure, arg)
                    } else if arg.ty.is_some_and(|ty| {
                        matches!(Applied::of(ty, self.applied), Some(Applied::Callable(_)))
                    }) {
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
                if matches!(op.text.as_str(), "mount" | "mount_state") {
                    format!("task_state.connection({call})")
                } else {
                    call
                }
            }
            ExprKind::Invoke(base, args) | ExprKind::Method(base, _, args) => {
                let target = self.checked_callable(base);
                let mut prefix_pure = self.can_delay(base);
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
                let name = &name.text;
                match op {
                    SignalOp::Connect => {
                        let handler = self.emit_handler(&args[0]);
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
                    self.location(e.span.start),
                    p.root.text
                ));
                format!("{{get = function(): {ty} return {get} end, set = function(value: {ty}) {set} end}}")
            }
            ExprKind::ExtractOption(base) => {
                self.need_succeed = true;
                let Type::Applied(id) = base.ty.unwrap() else {
                    unreachable!()
                };
                let value = self.expr(base);
                // In a nested attempt Luau may infer the generic result of
                // succeed as unknown, even when the input is a number?.
                let field = if self.applied[id].boxed(self.applied) {
                    ".p_0"
                } else {
                    ""
                };
                let ann = e.ty.unwrap().annotation(self.applied);
                format!("(succeed({value}){field} :: {ann})")
            }
            ExprKind::EmptyMap => format!("{}(-{})", self.map_helper("map_new"), applied_id(e)),
            ExprKind::MapGet(base, key, paths) => {
                let (flat, base_s, key_arg) = self.emit_map_lookup(base, key, paths);
                self.need_failure_token = true;
                let fname = self.map_helper(if flat { "map_get_scalar" } else { "map_get" });
                format!(
                    "({fname}({base_s}, {key_arg}) :: {})",
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::MapOptionGet(base, key, paths) => {
                let (flat, base_s, key_arg) = self.emit_map_lookup(base, key, paths);
                let fname = self.map_helper(if flat {
                    "map_option_get_scalar"
                } else {
                    "map_option_get"
                });
                let mut call_args = vec![base_s, key_arg];
                if self.applied[applied_id(e) - 1].boxed(self.applied) {
                    call_args.push(format!("-{}", applied_id(e)));
                }
                format!(
                    "({fname}({}) :: {})",
                    call_args.join(", "),
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::MapContains(base, key, paths) => {
                let (flat, base_s, key_arg) = self.emit_map_lookup(base, key, paths);
                if flat {
                    format!("(({base_s})[{key_arg}] ~= nil)")
                } else {
                    format!("{}({base_s}, {key_arg})", self.map_helper("map_contains"))
                }
            }
            ExprKind::ArrayGet(base, index) => {
                let item_ty = e.ty.unwrap();
                let sent = array_uses_sentinel(item_ty, self.applied);
                let mut prefix_pure = self.can_delay(base);
                if !expr_has_inout(index) && self.proofs.is_get_in_bounds(e) {
                    let base_s = self.raw_read(base);
                    let idx_s = self.emit_expr_after(&mut prefix_pure, index);
                    let raw = format!("{}[{} + 1]", wrap_base(&base_s), wrap_term(&idx_s));
                    let val = self.decode_array_item(item_ty, raw);
                    return format!("({val} :: {})", item_ty.annotation(self.applied));
                }
                self.need_array_at = true;
                self.need_failure_token = true;
                let base_s = self.read_base_if_no_io(base, std::slice::from_ref(index));
                let idx_s = self.emit_expr_after(&mut prefix_pure, index);
                let raw = format!("array_at({base_s}, {idx_s})");
                let val = if sent {
                    self.decode_array_item(item_ty, raw)
                } else {
                    raw
                };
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
                    // A unit arm contributes the singleton type 'true' to
                    // the payload union. In that context Luau also infers
                    // boolean and string literals as singletons, which are
                    // too narrow for the other arm's invariant table field.
                    let payload = match self.applied[id] {
                        Applied::Result(Type::Unit, other) if n.text == "Err" => {
                            format!("(({payload}) :: {})", other.annotation(self.applied))
                        }
                        Applied::Result(other, Type::Unit) if n.text == "Ok" => {
                            format!("(({payload}) :: {})", other.annotation(self.applied))
                        }
                        _ => payload,
                    };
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
                let msg = if self.release {
                    "R0002".to_owned()
                } else {
                    format!(
                        "R0002 constructor field {field} outside refinement interval at {}",
                        self.location(e.span.start)
                    )
                };
                format!(
                    "(function(x: number): number assert(x >= {:e} and x <= {:e}, \"{msg}\"); return x end)({arg_s})",
                    bounds.lower(),
                    bounds.upper()
                )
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
                    if args.is_empty() {
                        // An identity update is a value read. This also
                        // takes a snapshot of a mutable builder.
                        return self.expr(base);
                    }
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
                    let prior = self.emit_expr_after(&mut prefix_pure, base);
                    format!("(function() local edits = {{{}}}; local value = table.clone({prior}); {assignments}; return {finish} end)()", fields.join(", "))
                } else if need_seal {
                    format!("seal({id}, {{{}}})", fields.join(", "))
                } else {
                    format!("{{{}}}", fields.join(", "))
                }
            }
            ExprKind::Construct(..) => unreachable!(),
            ExprKind::Field(base, n) => format!("({}).f_{}", self.expr(base), n.text),
            ExprKind::RobloxPropertyRead(base, class, prop) => {
                self.emit_roblox_prop(base, *class, *prop, None)
            }
            ExprKind::RobloxPropertyWrite(base, class, prop, value) => {
                self.emit_roblox_prop(base, *class, *prop, Some(value))
            }
            ExprKind::Match(value, arms) => self.emit_expr_match(e, value, arms),
            ExprKind::Block(b) => self.branch(b),
            ExprKind::IfLet(n, init, a, b) => {
                self.need_attempt = true;
                let (init_s, a_s, b_s) = self.with_nested_fn(|this| {
                    let init_s = this.with_retain_freeze(|this| this.expr(init));
                    let (a_s, b_s) = this.with_branch_freeze(
                        |this| {
                            this.with_outline_inputs([(n, init.ty.unwrap())], |this| {
                                this.with_vec3_shadow(&[&n.text], |this| this.branch(a))
                            })
                        },
                        |this| this.branch(b),
                    );
                    (init_s, a_s, b_s)
                });
                let hint = self.singleton_hint(init.ty.unwrap());
                format!(
                    "(function(): {} local ok, value = attempt(function() return {init_s} end); if ok then local v_{}{hint} = value :: {}; return {a_s} else return {b_s} end end)()",
                    e.ty.unwrap().annotation(self.applied),
                    n.text,
                    init.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::OptionBlock(body) => {
                self.need_attempt = true;
                let expr =
                    self.with_nested_fn(|this| this.with_retain_freeze(|this| this.expr(body)));
                let present = self.some(
                    e.ty.unwrap(),
                    format!("(value :: {})", body.ty.unwrap().annotation(self.applied)),
                );
                let hint = self.singleton_hint(e.ty.unwrap());
                format!("(function(){hint} local ok, value = attempt(function() return {expr} end); return if ok then {present} else nil end)()")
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
                if let Some(s) = self.emit_safe_primitive(e, op, args) {
                    return s;
                }
                self.need_succeed = true;
                let call = self.emit_primitive_call(op, args);
                format!(
                    "(succeed({call}) :: {})",
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::JsonEncode(arg) => {
                let arg_ty = arg.ty.unwrap();
                let arg_s = self.expr(arg);
                if self.release {
                    let id = intern_json_type(&mut self.json_enc_order, arg_ty);
                    format!("_je.r{id}({arg_s})")
                } else {
                    self.need_json_codec = true;
                    let schema = self
                        .json_schemas
                        .intern(arg_ty, self.applied, self.declarations);
                    format!("json_codec.encode({arg_s}, {schema})")
                }
            }
            ExprKind::JsonDecode(target_ty, _, arg) => {
                self.need_json_codec = true;
                let arg_s = self.expr(arg);
                let ann = e.ty.unwrap().annotation(self.applied);
                if self.release {
                    let id = intern_json_type(&mut self.json_dec_order, *target_ty);
                    format!("(_jd.r{id}({arg_s}, -{}) :: {ann})", applied_id(e))
                } else {
                    let schema =
                        self.json_schemas
                            .intern(*target_ty, self.applied, self.declarations);
                    format!(
                        "(json_codec.decode({arg_s}, {schema}, -{}) :: {ann})",
                        applied_id(e)
                    )
                }
            }
            ExprKind::StringOp(op, args) => {
                let helper = match op {
                    strings::Op::AsBytes => return self.expr(&args[0]),
                    strings::Op::Concat | strings::Op::BytesConcat => {
                        return self.emit_concat_chain(e);
                    }
                    strings::Op::ByteLen | strings::Op::BytesLen => {
                        return format!("(#({}))", self.expr(&args[0]))
                    }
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
                        return format!(
                            "(string.gsub({}, '[^A-Za-z0-9]', ''))",
                            self.expr(&args[0])
                        );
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
                    numeric::Unary::U32ToInt
                    | numeric::Unary::I32ToInt
                    | numeric::Unary::ToNumber => value,
                    numeric::Unary::LowI32 => {
                        self.helpers.insert("low_i32".into());
                        format!("numeric.low_i32({value})")
                    }
                }
            }
            ExprKind::MathOp(op, args) => {
                let vals = self.emit_exprs_ordered(args);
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
                    numeric::MathOp::Clamp => {
                        format!("math.min(math.max({}, {}), {})", vals[0], vals[1], vals[2])
                    }
                }
            }
            ExprKind::Number(n) => format!("{n:e}"),
            ExprKind::Int(n) => n.to_string(),
            ExprKind::Instantiate(..) => unreachable!(),
            ExprKind::Array(items) => self.emit_array_lit(e, items, true),
            ExprKind::ArrayRepeat(val, count) => self.emit_array_repeat(e, val, count, true),
            ExprKind::RobloxEnum(kind, code) => {
                spatial::SpatialValue::Enum(*kind, *code).luau_literal()
            }
            ExprKind::Asset(_, _, uri) => strings::luau_literal(uri),
            ExprKind::Scene(scene) => scene.emit(),
            ExprKind::String(s) => strings::luau_literal(s),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Name(n) => format!("v_{}", n.text),
            ExprKind::Realm(op) => self.realm_expr(op, e.ty.unwrap()),
            ExprKind::EventHandler(params, body) => {
                let names: Vec<&str> = params.iter().map(|p| p.text.as_str()).collect();
                let mut emitted = self.with_vec3_boundary(|this| {
                    this.with_vec3_shadow(&names, |this| this.block(body, "    "))
                });
                if body.value.is_none() {
                    emitted.push_str("    return true\n");
                }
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
            ExprKind::Closure(params, body) => self.closure_value(params, body, e.ty.unwrap()),
            ExprKind::Engine(op, args) if op.is_subscription() => {
                let (handler, params) = args.split_last().unwrap();
                let mut values = self.emit_exprs_ordered(params);
                values.push(self.without_vec3_pre(|this| this.emit_handler(handler)));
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
                let call = format!("{callee}({})", self.emit_exprs_ordered(args).join(", "));
                // A polymorphic result instantiated with unit is inferred
                // as boolean by Luau, even with a true-typed argument.
                let ty = e.ty.unwrap();
                if self.singleton_hint(ty).is_empty() {
                    call
                } else {
                    format!("({call} :: {})", ty.annotation(self.applied))
                }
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
                let (a_s, b_s) =
                    self.with_branch_freeze(|this| this.branch(a), |this| this.branch(b));
                format!("(if {cond_s} then {a_s} else {b_s})")
            }
            ExprKind::Bin(op, a, b) => {
                if matches!(op, Op::Eq | Op::Ne)
                    && matches!(
                        a.ty,
                        Some(
                            Type::Spatial(_) | Type::Param(_) | Type::Nominal(_) | Type::Applied(_)
                        )
                    )
                {
                    self.need_same_value = true;
                    let mut prefix_pure = true;
                    let a_s = self.emit_expr_after(&mut prefix_pure, a);
                    let b_s = self.emit_expr_after(&mut prefix_pure, b);
                    let bounds = if self.has_callables {
                        ", callable_bounds"
                    } else {
                        ""
                    };
                    return format!(
                        "({}same_value({a_s}, {b_s}{bounds}))",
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
                // Luau can keep a local operand in its original register until the
                // arithmetic/comparison instruction. A write-back in the right
                // operand would then replace the left value before it is read.
                // Keep both bindings inside this expression, including in lazy arms.
                if !matches!(op, Op::And | Op::Or) && expr_has_inout(b) {
                    let body = self.binary_op(e, *op, "_lhs", "_rhs");
                    return self.emit_bound_args(&[("_lhs", a), ("_rhs", b)], &body);
                }
                let a_s = self.expr(a);
                let b_s = if matches!(op, Op::And | Op::Or) {
                    self.with_retain_freeze(|this| this.expr_no_pre(b))
                } else if self.can_delay(a) {
                    self.expr(b)
                } else {
                    self.expr_no_pre(b)
                };
                self.binary_op(e, *op, &a_s, &b_s)
            }
        }
    }

    fn binary_op(&mut self, e: &Expr, op: Op, a_s: &str, b_s: &str) -> String {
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
                let clamped;
                let rhs = if matches!(op, WordOp::Shl | WordOp::Shr) {
                    clamped = format!("math.clamp({b_s}, -32, 32)");
                    &clamped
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
                return self.arithmetic(e.ty.unwrap(), name, a_s, b_s, e);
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
        if op.text == "len" {
            return format!("(#({}))", self.raw_read(base));
        }
        self.need_array_ops = true;
        let ann = e.ty.unwrap().annotation(self.applied);
        let base_s = self.read_base_if_no_io(base, args);
        let mut prefix_pure = self.can_delay(base);
        let call = match op.text.as_str() {
            "get" => {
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
                format!("array_ops.get({})", values.join(", "))
            }
            "push" => {
                let raw_v = self.emit_expr_after(&mut prefix_pure, &args[0]);
                let v = self.encode_array_item(item_ty, raw_v);
                format!("array_ops.push({base_s}, {v})")
            }
            "set" => {
                let idx = self.emit_expr_after(&mut prefix_pure, &args[0]);
                let raw_v = self.emit_expr_after(&mut prefix_pure, &args[1]);
                let v = self.encode_array_item(item_ty, raw_v);
                format!("array_ops.set({base_s}, {idx}, {v})")
            }
            "concat" => {
                let b = if prefix_pure {
                    self.raw_read(&args[0])
                } else {
                    self.without_vec3_pre(|this| this.raw_read(&args[0]))
                };
                format!("array_ops.concat({base_s}, {b})")
            }
            "slice" => {
                let lo = self.emit_expr_after(&mut prefix_pure, &args[0]);
                let hi = self.emit_expr_after(&mut prefix_pure, &args[1]);
                format!("array_ops.slice({base_s}, {lo}, {hi})")
            }
            "sort" => format!("array_ops.sort({base_s}, {})", item_ty == Type::Bool),
            "sort_by" => {
                let cmp = self.without_vec3_pre(|this| match &args[0].kind {
                    ExprKind::Closure(params, body) => this.with_expression_scope(|this| {
                        this.emit_closure_fn(params, body, args[0].ty.unwrap(), None)
                    }),
                    ExprKind::FunctionValue(n) => format!("functions.f_{}", n.text),
                    _ => this.checked_callable(&args[0]),
                });
                let sent = if array_uses_sentinel(item_ty, self.applied) {
                    ", present_none"
                } else {
                    ""
                };
                format!("array_ops.sortBy({base_s}, {cmp}{sent})")
            }
            _ => unreachable!("checked Array method"),
        };
        format!("({call} :: {ann})")
    }

    #[inline(never)]
    fn emit_expr_match(&mut self, e: &Expr, value: &Expr, arms: &[Arm]) -> String {
        let val_s = self.expr(value);
        let ret_ty = e.ty.unwrap().annotation(self.applied);
        let shape = Applied::of(value.ty.unwrap(), self.applied);
        let option = matches!(shape, Some(Applied::Option(_)));
        let hint = self.singleton_hint(value.ty.unwrap());
        let mut out = format!("(function(): {ret_ty}\nlocal subject{hint} = {val_s}\n");
        self.with_nested_fn(|this| {
            let before = this.unfrozen_locals.clone();
            let mut surviving = before.clone();
            let before_frozen = this.frozen_locals.clone();
            let mut surviving_frozen = before_frozen.clone();
            let before_vec3 = this.vec3_locals.clone();
            for (i, a) in arms.iter().enumerate() {
                this.unfrozen_locals.clone_from(&before);
                this.frozen_locals.clone_from(&before_frozen);
                this.vec3_locals.clone_from(&before_vec3);
                if a.variant.text == "_" {
                    emitln!(out, "{}", if i == 0 { "if true then" } else { "else" });
                } else {
                    let condition = stmt::match_arm_condition(option, "subject", &a.variant.text);
                    emitln!(
                        out,
                        "{} {condition} then",
                        if i == 0 { "if" } else { "elseif" }
                    );
                }
                for (bi, n) in a.bindings.iter().enumerate() {
                    if n.text == "_" {
                        continue;
                    }
                    this.vec3_locals.remove(&n.text);
                    let payload = stmt::match_binding_payload(
                        shape.as_ref(),
                        this.applied,
                        "subject",
                        &a.variant.text,
                        bi,
                    );
                    let hint = this.binding_hint(value.ty.unwrap(), a, bi);
                    emitln!(out, "local v_{}{hint} = {payload}", n.text);
                }
                let guard_clone =
                    matches!(value.kind, ExprKind::Engine(engine::Operation::Clone, _))
                        && a.variant.text == "Some"
                        && !a.body.statements.is_empty();
                if guard_clone {
                    let owner_name = &a.bindings[0].text;
                    emitln!(
                        out,
                        "    return (engine.guardOwner(v_{owner_name}, function(): {ret_ty}"
                    );
                    out.push_str(
                        &this.with_expression_scope(|this| this.block(&a.body, "        ")),
                    );
                    emitln!(out, "    end) :: {ret_ty})");
                } else {
                    this.emit_expression_arm(&mut out, a, value.ty.unwrap());
                }
                surviving.retain(|k| this.unfrozen_locals.contains(k));
                surviving_frozen.retain(|k| this.frozen_locals.contains(k));
            }
            this.vec3_locals = before_vec3;
            this.unfrozen_locals = surviving;
            this.frozen_locals = surviving_frozen;
        });
        if arms.last().is_some_and(|a| a.variant.text == "_") {
            out.push_str("end\nend)()");
        } else {
            out.push_str("end\nerror('invalid variant')\nend)()");
        }
        out
    }

    fn emit_expression_arm(&mut self, out: &mut String, arm: &Arm, subject: Type) {
        let inputs = arm
            .bindings
            .iter()
            .enumerate()
            .filter(|(_, n)| n.text != "_")
            .map(|(i, n)| Some((n, self.binding_type(subject, arm, i)?)))
            .collect::<Option<Vec<_>>>();
        let render = |this: &mut Self| this.block(&arm.body, "    ");
        let body = match inputs {
            Some(inputs) => self.with_outline_inputs(inputs, render),
            None => self.with_expression_scope(render),
        };
        out.push_str(&body);
    }

    #[inline(never)]
    fn emit_expr_default(&mut self, a: &Expr, b: &Expr) -> String {
        let ty = a.ty.unwrap();
        let ann = ty.annotation(self.applied);
        let optional_hint = if ty == Type::Unit { ": true?" } else { "" };
        let cheap_b = self.is_cheap_pure(b);
        let eval_fb = |this: &mut Self| this.with_retain_freeze(|this| this.expr_no_pre(b));
        let bool_short = |expr_s: &str| -> Option<String> {
            (ty == Type::Bool).then(|| match b.kind {
                ExprKind::Bool(false) => Some(format!("({expr_s} == true)")),
                ExprKind::Bool(true) => Some(format!("({expr_s} ~= false)")),
                _ => None,
            })?
        };
        match &a.kind {
            ExprKind::ArrayGet(base, index) if !expr_can_fail(base) && !expr_can_fail(index) => {
                let base_s = self.read_base_if_no_io(base, std::slice::from_ref(index));
                let mut prefix_pure = self.can_delay(base);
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
                }
                if let Some(s) = bool_short(&access) {
                    return s;
                }
                let fb = eval_fb(self);
                if cheap_b && ty != Type::Bool {
                    return format!("({access} or {fb})");
                } else if cheap_b {
                    self.need_arr_at_or = true;
                    return format!("(arr_at_or({base_s}, {idx_s}, {fb}) :: {ann})");
                }
                return format!(
                    "(function(): {ann} local _v{optional_hint} = {access}; if _v ~= nil then return _v end; return {fb} end)()"
                );
            }
            ExprKind::MapGet(base, key, _)
                if is_flat_map_key(key.ty) && !expr_can_fail(base) && !expr_can_fail(key) =>
            {
                let base_s = self.read_base_if_no_io(base, std::slice::from_ref(key));
                let mut prefix_pure = self.can_delay(base);
                let key_s = self.emit_expr_after(&mut prefix_pure, key);
                let access = format!("{}[{key_s}]", wrap_base(&base_s));
                if let Some(s) = bool_short(&access) {
                    return s;
                }
                let fb = eval_fb(self);
                let is_opt = matches!(Applied::of(ty, self.applied), Some(Applied::Option(_)));
                if cheap_b && !matches!(ty, Type::Bool | Type::Param(_)) && !is_opt {
                    return format!("(({access} or {fb}) :: {ann})");
                } else if cheap_b {
                    let get = self.map_helper("map_get_scalar_or");
                    return format!("({get}({base_s}, {key_s}, {fb}) :: {ann})");
                }
                return format!(
                    "(function(): {ann} local _v = {access}; if _v == nil then return {fb} end; if _v == present_none then return nil :: any end; return _v end)()"
                );
            }
            ExprKind::Primitive(op, args) if !args.iter().any(expr_can_fail) => {
                if let Some(s) = self.emit_safe_primitive(a, op, args) {
                    return s;
                }
                let call = self.emit_primitive_call(op, args);
                let fb = eval_fb(self);
                if cheap_b {
                    return format!("({call} or {fb})");
                }
                return format!(
                    "(function(): {ann} local _v = {call}; if _v ~= nil then return _v end; return {fb} end)()"
                );
            }
            ExprKind::ExtractOption(base) if !expr_can_fail(base) => {
                let Type::Applied(id) = base.ty.unwrap() else {
                    unreachable!()
                };
                let boxed = self.applied[id].boxed(self.applied);
                let base_s = self.expr(base);
                if !boxed {
                    if let Some(s) = bool_short(&format!("({base_s})")) {
                        return s;
                    }
                }
                let fb = eval_fb(self);
                if !boxed && cheap_b && ty != Type::Bool {
                    return format!("(({base_s}) or {fb})");
                }
                let unwrap = if boxed { "_v.p_0" } else { "_v" };
                return format!(
                    "(function(): {ann} local _v{optional_hint} = {base_s}; if _v ~= nil then return {unwrap} end; return {fb} end)()"
                );
            }
            _ => {}
        }
        self.need_attempt = true;
        let a_s = self.with_retain_freeze(|this| this.expr_no_pre(a));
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
        let item_ty = op.is_map().then(|| {
            let Some(Applied::Array(it)) = Applied::of(args[0].ty.unwrap(), self.applied) else {
                unreachable!()
            };
            it
        });
        let shared_ty = op.has_shared().then(|| args[1].ty.unwrap());
        let sentinel = |ty: Option<Type>| {
            if ty.is_some_and(|t| array_uses_sentinel(t, self.applied)) {
                "present_none"
            } else {
                "nil"
            }
        };
        let in_sentinel = sentinel(item_ty);
        let out_sentinel = sentinel(Some(res_ty));
        let wire_fn = |this: &mut Self, ty: Option<Type>, dir: WireDir| -> Option<String> {
            ty.filter(|&t| this.needs_wire(t, dir)).map(|t| {
                format!(
                    "function(_v: any): any return {} end",
                    this.wire_expr(t, "_v", dir)
                )
            })
        };
        let restamp = wire_fn(self, Some(res_ty), WireDir::Restamp).unwrap_or_else(|| "nil".into());
        let pack_item = wire_fn(self, item_ty, WireDir::Pack).unwrap_or_else(|| "nil".into());
        let pack_shared = wire_fn(self, shared_ty, WireDir::Pack).unwrap_or_else(|| "nil".into());
        let mut codec_fields = Vec::new();
        for (field, ty, dir) in [
            ("inItem", item_ty, WireDir::Restamp),
            ("inShared", shared_ty, WireDir::Restamp),
            ("outPack", Some(res_ty), WireDir::Pack),
        ] {
            if let Some(f) = wire_fn(self, ty, dir) {
                codec_fields.push(format!("{field} = {f}"));
            }
        }
        let codec_def =
            (!codec_fields.is_empty()).then(|| format!("{{{}}}", codec_fields.join(", ")));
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
                // A worker can be placed in a different module. No helper
                // from the caller may become a free name in that module.
                let func = self.with_expression_scope(|this| {
                    this.emit_closure_fn(
                        params,
                        body,
                        worker.ty.unwrap(),
                        (!op.has_shared()).then_some("_: any"),
                    )
                });
                let bound: HashSet<String> = params.iter().map(|p| p.text.clone()).collect();
                if !block_has_free_names(body, &bound) {
                    let key = format!(
                        "__pw_{}{}",
                        self.parallel_worker_prefix,
                        self.parallel_worker_defs.len()
                    );
                    self.parallel_worker_defs
                        .push(format!("parallel_workers[\"{key}\"] = {func}\n"));
                    if let Some(cdef) = &codec_def {
                        self.parallel_worker_defs
                            .push(format!("parallel_codecs[\"{key}\"] = {cdef}\n"));
                    }
                    (format!("\"{key}\""), format!("parallel_workers[\"{key}\"]"))
                } else {
                    ("nil".into(), func)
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
                        if matches!(
                            inner,
                            S::Position | S::RightVector | S::UpVector | S::LookVector
                        ) {
                            let base = format!("({})", self.expr(cf));
                            return spatial_sroa::cframe_axis_components(*inner, &base).unwrap()
                                [comp]
                                .clone();
                        }
                    }
                }
                format!("({})[{}]", self.expr(v), comp + 1)
            }
            (S::Magnitude, [v]) => {
                if let ExprKind::Engine(engine::Operation::Spatial(S::Delta), d_args) = &v.kind {
                    if d_args.len() == 2 {
                        self.need_spatial_helpers.insert("sp_dist");
                        let vals = self.emit_exprs_ordered(d_args);
                        return format!("sp_dist({}, {})", vals[0], vals[1]);
                    }
                }
                self.need_spatial_helpers.insert("sp_mag");
                format!("sp_mag({})", self.expr(v))
            }
            _ => {
                let helper = match (op, args.len()) {
                    (S::Dot, 2) => Some("sp_dot"),
                    (S::Distance, 2) => Some("sp_dist"),
                    (S::Vector, 3) => Some("sp_vec"),
                    (S::Add, 2) => Some("sp_add"),
                    (S::Delta, 2) => Some("sp_delta"),
                    (S::Scale, 2) => Some("sp_scale"),
                    (S::Cross, 2) => Some("sp_cross"),
                    (S::RightVector, 1) => Some("sp_right"),
                    (S::UpVector, 1) => Some("sp_up"),
                    (S::LookVector, 1) => Some("sp_look"),
                    (S::Position, 1) => Some("sp_pos"),
                    (S::LerpVector, 3) => Some("sp_lerp_vec"),
                    (S::DirectionToLocal, 2) => Some("sp_dir_local"),
                    (S::DirectionToWorld, 2) => Some("sp_dir_world"),
                    (S::PointToLocal, 2) => Some("sp_pt_local"),
                    (S::PointToWorld, 2) => Some("sp_pt_world"),
                    _ => None,
                };
                let vals = self.emit_exprs_ordered(args).join(", ");
                if let Some(h) = helper {
                    self.need_spatial_helpers.insert(h);
                    format!("{h}({vals})")
                } else {
                    format!("engine.spatial.{}({vals})", op.name())
                }
            }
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
        let out = self.with_inline_scope(&name.text, subst, new_vec3, |this| this.expr(body_expr));
        Some(out)
    }
}

fn intern_json_type(order: &mut Vec<Type>, ty: Type) -> usize {
    if let Some(pos) = order.iter().position(|t| *t == ty) {
        pos
    } else {
        let next = order.len();
        order.push(ty);
        next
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
