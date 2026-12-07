use super::*;

fn wrap_base(s: &str) -> String {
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
            Name(n) => !self.inout.contains(&n.text),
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
                _ => {}
            }
        }
        self.expr(e)
    }

    fn is_cheap_pure(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(_)
            | ExprKind::Number(_)
            | ExprKind::Bool(_)
            | ExprKind::String(_)
            | ExprKind::Unit
            | ExprKind::RobloxEnum(..)
            | ExprKind::Asset(..) => true,
            ExprKind::Array(items) => items.is_empty(),
            ExprKind::Neg(x) => matches!(x.kind, ExprKind::Int(_) | ExprKind::Number(_)),
            ExprKind::Name(n) => {
                !self.inout.contains(&n.text)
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
                        ))
            }
            _ => false,
        }
    }

    pub(super) fn raw_read(&mut self, e: &Expr) -> String {
        if let Some(place) = Place::from_expr(e) {
            return self.raw(&place);
        }
        self.expr(e)
    }

    pub(super) fn expr(&mut self, e: &Expr) -> String {
        if let Some(place) = Place::from_expr(e) {
            let raw = self.raw(&place);
            if self.mutable.contains(&place.root.text)
                && matches!(
                    e.ty,
                    Some(Type::Spatial(_) | Type::Param(_) | Type::Nominal(_) | Type::Applied(_))
                )
            {
                self.unfrozen_locals.remove(&place.root.text);
                if matches!(Applied::of(e.ty.unwrap(), self.applied), Some(Applied::Map(..))) {
                    return format!("(map_snapshot({raw}) :: {})", e.ty.unwrap().annotation(self.applied));
                }
                if matches!(Applied::of(e.ty.unwrap(), self.applied), Some(Applied::Array(_))) {
                    if place.fields.is_empty() && self.frozen_locals.contains(&place.root.text) {
                        return raw;
                    }
                    self.snapshots = true;
                    return format!(
                        "(shallow_snapshot({raw}) :: {})",
                        e.ty.unwrap().annotation(self.applied)
                    );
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
            ExprKind::Transform(param, body) => format!("function(v_{}: any): any return {} end", param.text, self.expr(body)),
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
            ExprKind::Method(base, op, args) if matches!(Applied::of(base.ty.unwrap(), self.applied), Some(Applied::Array(_))) => {
                match op.text.as_str() {
                    "len" => format!("(#({}))", self.raw_read(base)),
                    "get" => {
                        self.need_array_ops = true;
                        let base_s = if !expr_has_inout(&args[0]) { self.raw_read(base) } else { self.expr(base) };
                        let mut values = vec![base_s, self.expr(&args[0])];
                        if self.applied[applied_id(e) - 1].boxed(self.applied) {
                            values.push(format!("-{}", applied_id(e)));
                        }
                        format!("(array_ops.get({}) :: {})", values.join(", "), e.ty.unwrap().annotation(self.applied))
                    }
                    "push" | "concat" | "slice" | "set" => {
                        self.need_array_ops = true;
                        let values = std::iter::once(base.as_ref())
                            .chain(args.iter())
                            .map(|x| self.expr(x))
                            .collect::<Vec<_>>()
                            .join(", ");
                        format!("(array_ops.{}({values}) :: {})", op.text, e.ty.unwrap().annotation(self.applied))
                    }
                    "sort" => {
                        self.need_array_ops = true;
                        let Some(Applied::Array(item)) = Applied::of(base.ty.unwrap(), self.applied) else {
                            unreachable!()
                        };
                        let is_bool = item == Type::Bool;
                        format!(
                            "(array_ops.sort({}, {is_bool}) :: {})",
                            self.expr(base),
                            e.ty.unwrap().annotation(self.applied)
                        )
                    }
                    "sort_by" => {
                        self.need_array_ops = true;
                        let cmp = self.checked_callable(&args[0]);
                        format!(
                            "(array_ops.sortBy({}, {cmp}) :: {})",
                            self.expr(base),
                            e.ty.unwrap().annotation(self.applied)
                        )
                    }
                    _ => unreachable!("checked Array method"),
                }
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
                    return format!(
                        "ui_runtime.stroke_name(ui_runtime.stroke({}, {}, {}, {}, {border}, {inner}), {})",
                        self.expr(base),
                        self.expr(&args[1]),
                        self.expr(&args[2]),
                        self.expr(&args[3]),
                        self.expr(&args[0]),
                    );
                }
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
                self.need_signal = true;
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
                if is_flat_map_key(key.ty) {
                    let base_s = if no_mut { self.raw_read(base) } else { self.expr(base) };
                    return format!(
                        "(map_get_scalar({}, {}) :: {})",
                        base_s,
                        self.expr(key),
                        e.ty.unwrap().annotation(self.applied)
                    );
                }
                let base_s = self.expr(base);
                format!(
                    "(map_get({}, {}) :: {})",
                    base_s,
                    paths.luau(&self.expr(key), key.ty.unwrap()),
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::MapOptionGet(base, key, paths) => {
                let no_mut = !expr_has_inout(key);
                if is_flat_map_key(key.ty) {
                    let base_s = if no_mut { self.raw_read(base) } else { self.expr(base) };
                    let mut call_args = vec![base_s, self.expr(key)];
                    if self.applied[applied_id(e) - 1].boxed(self.applied) {
                        call_args.push(format!("-{}", applied_id(e)));
                    }
                    return format!(
                        "(map_option_get_scalar({}) :: {})",
                        call_args.join(", "),
                        e.ty.unwrap().annotation(self.applied)
                    );
                }
                let mut call_args = vec![
                    self.expr(base),
                    paths.luau(&self.expr(key), key.ty.unwrap()),
                ];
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
                if is_flat_map_key(key.ty) {
                    let base_s = if no_mut { self.raw_read(base) } else { self.expr(base) };
                    return format!("(({})[{}] ~= nil)", base_s, self.expr(key));
                }
                format!(
                    "map_contains({}, {})",
                    self.expr(base),
                    paths.luau(&self.expr(key), key.ty.unwrap())
                )
            }
            ExprKind::ArrayGet(base, index) => {
                if !matches!(Applied::of(e.ty.unwrap(), self.applied), Some(Applied::Option(_)))
                    && !expr_has_inout(index)
                    && self.proofs.is_get_in_bounds(e)
                {
                    let base_s = self.raw_read(base);
                    let idx_s = self.expr(index);
                    return format!(
                        "({}[{} + 1] :: {})",
                        wrap_base(&base_s),
                        wrap_term(&idx_s),
                        e.ty.unwrap().annotation(self.applied)
                    );
                }
                self.need_array_at = true;
                self.need_failure_token = true;
                let base_s = if !expr_has_inout(index) { self.raw_read(base) } else { self.expr(base) };
                format!(
                    "(array_at({}, {}) :: {})",
                    base_s,
                    self.expr(index),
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
                format!(
                    "writeRobloxProp({raw}, {:?}, {:?}, {is_enum}, {}, {spatial})",
                    spec.name,
                    spec.ty.runtime_tag(),
                    self.expr(value)
                )
            }
            ExprKind::Match(value, arms) => {
                let val_s = self.expr(value);
                let before = self.unfrozen_locals.clone();
                let mut surviving = before.clone();
                let before_frozen = self.frozen_locals.clone();
                let mut surviving_frozen = before_frozen.clone();
                let mut out = format!(
                    "(function(): {}\nlocal subject = {}\n",
                    e.ty.unwrap().annotation(self.applied),
                    val_s
                );
                for (i, a) in arms.iter().enumerate() {
                    self.unfrozen_locals.clone_from(&before);
                    self.frozen_locals.clone_from(&before_frozen);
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
                        if n.text == "_" {
                            continue;
                        }
                        let payload = if matches!(shape, Some(Applied::Admission(_) | Applied::Outcome(_))) {
                            match a.variant.text.as_str() {
                                "Done" => "subject.value", "Panicked" => "subject.panic", "Ok" => "subject.completion", "Err" => "subject.work", _ => unreachable!(),
                            }.into()
                        } else if option && !shape.as_ref().unwrap().boxed(self.applied) {
                            "subject".into()
                        } else {
                            format!("subject.p_{i}")
                        };
                        if n.text == "_" {
                            writeln!(out, "local _ = {payload}").unwrap();
                        } else {
                            writeln!(out, "local v_{} = {payload}", n.text).unwrap();
                        }
                    }
                    let guard_clone = matches!(
                        value.kind,
                        ExprKind::Engine(engine::Operation::Clone, _)
                    ) && a.variant.text == "Some"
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
                self.unfrozen_locals = surviving;
                self.frozen_locals = surviving_frozen;
                out.push_str("end\nerror('invalid variant')\nend)()");
                out
            }
            ExprKind::Block(b) => self.branch(b),
            ExprKind::IfLet(n, init, a, b) => {
                self.need_attempt = true;
                format!("(function(): {} local ok, value = attempt(function() return {} end); if ok then local v_{} = value :: {}; return {} else return {} end end)()", e.ty.unwrap().annotation(self.applied),self.expr(init),n.text,init.ty.unwrap().annotation(self.applied),self.branch(a),self.branch(b))
            }
            ExprKind::OptionBlock(body) => {
                self.need_attempt = true;
                let expr = self.expr(body);
                let present = self.some(
                    e.ty.unwrap(),
                    format!("(value :: {})", body.ty.unwrap().annotation(self.applied)),
                );
                format!("(function() local ok, value = attempt(function() return {expr} end); return if ok then {present} else nil end)()")
            }
            ExprKind::Default(a, b) => {
                let ty = a.ty.unwrap();
                let ann = ty.annotation(self.applied);
                let cheap_b = self.is_cheap_pure(b);
                // Fast non-pcall lowering for single-step failable operations.
                match &a.kind {
                    ExprKind::ArrayGet(base, index)
                        if !expr_can_fail(base) && !expr_can_fail(index) =>
                    {
                        let base_s = if !expr_has_inout(index) {
                            self.raw_read(base)
                        } else {
                            self.expr(base)
                        };
                        let idx_s = self.expr(index);
                        let access = format!("{}[{} + 1]", wrap_base(&base_s), wrap_term(&idx_s));
                        let is_opt = matches!(Applied::of(ty, self.applied), Some(Applied::Option(_)));
                        if !is_opt && self.proofs.is_get_in_bounds(a) {
                            return access;
                        }
                        if is_opt {
                            let fb = self.expr(b);
                            return format!(
                                "(function(): {ann} local _a, _i = {base_s}, {idx_s}; if _i >= 0 and _i < #_a then return _a[_i + 1] end; return {fb} end)()"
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
                        let fb = self.expr(b);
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
                        if is_flat_map_key(key.ty)
                            && !expr_can_fail(base)
                            && !expr_can_fail(key) =>
                    {
                        let base_s = if !expr_has_inout(key) {
                            self.raw_read(base)
                        } else {
                            self.expr(base)
                        };
                        let key_s = self.expr(key);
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
                        let fb = self.expr(b);
                        let is_opt = matches!(Applied::of(ty, self.applied), Some(Applied::Option(_)));
                        if cheap_b && ty != Type::Bool && !is_opt {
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
                        self.helpers.insert(op.luau().into());
                        let call = if let failure::Primitive::Refine(bounds) = op {
                            format!(
                                "n_refine({}, {:e}, {:e})",
                                self.expr(&args[0]),
                                bounds.lower(),
                                bounds.upper()
                            )
                        } else {
                            let arg_s = args
                                .iter()
                                .map(|arg| self.expr(arg))
                                .collect::<Vec<_>>()
                                .join(", ");
                            format!("n_{}({arg_s})", op.luau())
                        };
                        let fb = self.expr(b);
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
                        let fb = self.expr(b);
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
                format!("(function() local ok, value = attempt(function() return {} end); return if ok then (value :: {ann}) else {} end)()",self.expr(a),self.expr(b))
            }
            ExprKind::Bracket(n, args) => {
                self.need_propagate = true;
                let callee = if self.local_fns.contains(&n.text) {
                    format!("f_{}", n.text)
                } else {
                    format!("functions.f_{}", n.text)
                };
                format!(
                    "(propagate({callee}({})) :: {})",
                    args.iter()
                        .map(|a| self.expr(a))
                        .collect::<Vec<_>>()
                        .join(", "),
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::Primitive(op, args) => {
                if matches!(op, failure::Primitive::Sqrt)
                    && self.float_proofs.is_non_negative(&args[0])
                {
                    return format!("math.sqrt({})", self.expr(&args[0]));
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
                    args.iter()
                        .map(|a| self.expr(a))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            ExprKind::JsonEncode(arg) => {
                self.need_json_codec = true;
                let schema = json_codec::luau_schema(arg.ty.unwrap(), self.applied, self.declarations);
                format!("json_codec.encode({}, {schema})", self.expr(arg))
            }
            ExprKind::JsonDecode(target_ty, _, arg) => {
                self.need_json_codec = true;
                let schema = json_codec::luau_schema(*target_ty, self.applied, self.declarations);
                format!(
                    "(json_codec.decode({}, {schema}, -{}) :: {})",
                    self.expr(arg),
                    applied_id(e),
                    e.ty.unwrap().annotation(self.applied)
                )
            }
            ExprKind::StringOp(op, args) => {
                let helper = match op {
                    strings::Op::AsBytes => return self.expr(&args[0]),
                    strings::Op::Concat | strings::Op::BytesConcat => {
                        return format!("({} .. {})", self.expr(&args[0]), self.expr(&args[1]));
                    }
                    strings::Op::ByteLen | strings::Op::BytesLen => return format!("(#({}))", self.expr(&args[0])),
                    strings::Op::BytesContains | strings::Op::StrContains => {
                        return format!("(string.find({}, {}, 1, true) ~= nil)", self.expr(&args[0]), self.expr(&args[1]));
                    }
                    strings::Op::BoolText => {
                        return format!("(if {} then 'true' else 'false')", self.expr(&args[0]));
                    }
                    strings::Op::StrJoin => {
                        return format!("table.concat({}, {})", self.expr(&args[0]), self.expr(&args[1]));
                    }
                    strings::Op::AsciiLower | strings::Op::AsciiLowerStr | strings::Op::BytesTrim | strings::Op::StrTrim => {
                        self.byte_runtime = true;
                        let method = if matches!(op, strings::Op::AsciiLower | strings::Op::AsciiLowerStr) { "lower" } else { "trim" };
                        return format!("byte_ops.{method}({})", self.expr(&args[0]));
                    }
                    // Parentheses discard gsub's second result, the number of replacements.
                    strings::Op::AsciiAlnum => {
                        return format!("(string.gsub({}, '[^A-Za-z0-9]', ''))", self.expr(&args[0]));
                    }
                    strings::Op::AsciiUpper => "ascii_upper",
                    strings::Op::TruncateBytes => "truncate_bytes",
                    strings::Op::IntText => "int_text",
                    strings::Op::StartsWith => "starts_with",
                    strings::Op::EndsWith => "ends_with",
                    strings::Op::StrSlice => "str_slice",
                    strings::Op::StrSplit => "str_split",
                    strings::Op::StrReplace => "str_replace",
                };
                self.string_runtime = true;
                let args = args.iter().map(|arg| self.expr(arg)).collect::<Vec<_>>();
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
                let vals: Vec<_> = args.iter().map(|a| self.expr(a)).collect();
                match op {
                    numeric::MathOp::Pi => "math.pi".into(),
                    numeric::MathOp::Abs => format!("math.abs({})", vals[0]),
                    numeric::MathOp::Sign => format!("math.sign({})", vals[0]),
                    numeric::MathOp::Min => format!("math.min({}, {})", vals[0], vals[1]),
                    numeric::MathOp::Max => format!("math.max({}, {})", vals[0], vals[1]),
                    numeric::MathOp::Atan2 => format!("math.atan2({}, {})", vals[0], vals[1]),
                    numeric::MathOp::Noise => format!("math.noise({}, {}, {})", vals[0], vals[1], vals[2]),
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
            ExprKind::Array(items) => format!(
                "table.freeze({{{}}} :: {})",
                items
                    .iter()
                    .map(|x| self.expr(x))
                    .collect::<Vec<_>>()
                    .join(", "),
                e.ty.unwrap().annotation(self.applied)
            ),
            ExprKind::ArrayRepeat(val, count) => format!(
                "table.freeze(table.create(math.max(0, {}), {}) :: {})",
                self.expr(count),
                self.expr(val),
                e.ty.unwrap().annotation(self.applied)
            ),
            ExprKind::RobloxEnum(kind, code) => spatial::SpatialValue::Enum(*kind, *code).luau_literal(),
            ExprKind::Asset(_, _, uri) => strings::luau_literal(uri),
            ExprKind::Scene(scene) => scene.emit(),
            ExprKind::String(s) => strings::luau_literal(s),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Name(n) => format!("v_{}", n.text),
            ExprKind::Realm(op) => self.realm_expr(op, e.ty.unwrap()),
            ExprKind::EventHandler(params, body) => {
                let mut emitted = self.block(body, "    ");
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
            ExprKind::Engine(op, args) if op.is_subscription() => {
                let (handler, params) = args.split_last().unwrap();
                let mut values: Vec<_> = params.iter().map(|arg| self.expr(arg)).collect();
                values.push(if matches!(handler.kind, ExprKind::EventHandler(..)) {self.expr(handler)} else {self.checked_callable(handler)});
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
            ExprKind::Engine(engine::Operation::Spatial(op), args) => format!("engine.spatial.{}({})",op.name(),args.iter().map(|arg|self.expr(arg)).collect::<Vec<_>>().join(", ")),
            ExprKind::Engine(engine::Operation::Narrow(class), args) => {
                format!("engine.narrow({}, {:?})", self.expr(&args[0]), class.name())
            }
            ExprKind::Engine(engine::Operation::DatastoreUpdate, args) => {
                let store = self.expr(&args[0]);
                let key = self.expr(&args[1]);
                let transform = if matches!(args[2].kind, ExprKind::Transform(..)) {
                    self.expr(&args[2])
                } else {
                    self.checked_callable(&args[2])
                };
                format!(
                    "engine.datastoreUpdate({store}, {key}, {transform}, -{}, seal)",
                    applied_id(e)
                )
            }
            ExprKind::Engine(op, args) if op.is_client() => {
                let values: Vec<_> = args.iter().map(|arg| self.expr(arg)).collect();
                format!("engine.client.{}({})", op.name(), values.join(", "))
            }
            ExprKind::Engine(op, args) => {
                let mut values: Vec<_> = args.iter().map(|arg| self.expr(arg)).collect();
                if op.returns_result() {
                    values.push(format!("-{}", applied_id(e)));
                    values.push("seal".into());
                }
                format!("engine.{}({})", op.name(), values.join(", "))
            }
            ExprKind::Call(n, args) => {
                if let Some(code) = self.emit_direct_inout_expr(n, args, e.ty.unwrap()) {
                    return code;
                }
                let callee = if self.checked_caller && self.checked_returns.contains(&n.text) {
                    format!("functions.post_{}", n.text)
                } else if self.local_fns.contains(&n.text) {
                    format!("f_{}", n.text)
                } else {
                    format!("functions.f_{}", n.text)
                };
                format!(
                    "{callee}({})",
                    args.iter()
                        .map(|arg| self.expr(arg))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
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
                    return format!(
                        "({}same_value({}, {}))",
                        if matches!(op, Op::Ne) { "not " } else { "" },
                        self.expr(a),
                        self.expr(b)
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
                let b_s = self.expr(b);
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
}
