use super::*;

fn statement_span(s: &Statement) -> Option<Span> {
    match s {
        Statement::Let(n, _, _)
        | Statement::Var(n, _, _)
        | Statement::ForArray(n, _, _)
        | Statement::ForSet(n, _, _, _)
        | Statement::ForMap(n, _, _, _)
        | Statement::ForRange(n, _, _, _)
        | Statement::ForReceiver(n, _, _)
        | Statement::ForDrained(n, _, _)
        | Statement::OpenScope(n, _, _)
        | Statement::Own(n, _)
        | Statement::MoveOwner(n, _)
        | Statement::PassOwner(n, _)
        | Statement::Spawn(n, _, _)
        | Statement::Branch(n, _, _)
        | Statement::Drain(n, _)
        | Statement::Channel(n, _, _, _)
        | Statement::SenderCopy(n, _)
        | Statement::MoveEndpoint(n, _)
        | Statement::PayloadLet(n, _)
        | Statement::DrainOwnerMap(n, _)
        | Statement::FinishQueue(n, _, _) => Some(n.span),
        Statement::Assign(p, _)
        | Statement::MapSet(p, _, _, _)
        | Statement::MapRemove(p, _, _)
        | Statement::IndexSet(p, _, _)
        | Statement::ArraySet(p, _, _) => {
            Some(p.root.span)
        }
        Statement::Discard(e) | Statement::Assert(e) | Statement::LetTuple(_, e) => Some(e.span),
        Statement::If(_, c, _, _) | Statement::WhileBounded(c, _, _) => Some(c.span),
        Statement::Defer(span, _, _) => Some(*span),
        Statement::ForOwnerMap(_, n, _, _) => Some(n.span),
        Statement::UnpackRecord(_, _, n) => Some(n.span),
        Statement::Group { arms, .. } => arms.first().map(|(b, _)| b.span),
    }
}

impl Emitter<'_> {
    pub(super) fn block(&mut self, b: &Block, indent: &str) -> String {
        self.scoped_block(b, indent, BlockMode::Ordinary)
    }

    pub(super) fn work(&mut self, task: &Block, moved: &[Name], indent: &str) -> String {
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

    pub(super) fn scoped_block(&mut self, b: &Block, indent: &str, mode: BlockMode) -> String {
        let mut out = String::new();
        let mut owners = Vec::new();
        let mut marks = self.stmt_marks.take();
        for s in &b.statements {
            let stmt_start = out.len();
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
                    let key_ty = match Applied::of(source.ty.unwrap(), self.applied) {
                        Some(Applied::Map(k, _)) => k,
                        _ => unreachable!(),
                    };
                    let source = self.expr(source);
                    let mut escaped = HashSet::new();
                    block_escapes_or_rebinds(body, &mut escaped);
                    self.hoist_loop_freezes(&mut out, indent, &escaped, body);
                    self.unfrozen_locals.retain(|k| !escaped.contains(k));
                    if let Type::Nominal(id) = key_ty {
                        writeln!(out, "{indent}for raw_k, stored in {source} do").unwrap();
                        writeln!(out, "{indent}    local v_{}: {} = seal({id}, {{tag = raw_k}})", key.text, key_ty.annotation(self.applied)).unwrap();
                    } else {
                        writeln!(out, "{indent}for v_{}, stored in {source} do", key.text).unwrap();
                    }
                    writeln!(out, "{indent}    local v_{} = if stored == present_none then nil else stored", item.text).unwrap();
                    out.push_str(&self.iteration(body, indent));
                }
                Statement::ForArray(n, source, body) => {
                    let Some(Applied::Array(item_ty)) = Applied::of(source.ty.unwrap(), self.applied) else {
                        unreachable!()
                    };
                    let source_s = self.expr(source);
                    let mut escaped = HashSet::new();
                    block_escapes_or_rebinds(body, &mut escaped);
                    self.hoist_loop_freezes(&mut out, indent, &escaped, body);
                    self.unfrozen_locals.retain(|k| !escaped.contains(k));
                    let iter_src = if !self.has_extern_calls {
                        source_s
                    } else {
                        self.need_array_snapshot = true;
                        let levels = self.array_levels(source.ty.unwrap());
                        self.copies.push(format!("{}: snapshot mutable native arrays before iteration",self.location(source.span.start)));
                        format!("array_snapshot({source_s}, {levels})")
                    };
                    if array_uses_sentinel(item_ty, self.applied) {
                        self.need_arr_sentinel = true;
                        writeln!(out, "{indent}for _, _raw_{} in {iter_src} do", n.text).unwrap();
                        writeln!(
                            out,
                            "{indent}    local v_{}: {} = arr_dec(_raw_{})",
                            n.text,
                            item_ty.annotation(self.applied),
                            n.text
                        )
                        .unwrap();
                    } else {
                        writeln!(out, "{indent}for _, v_{} in {iter_src} do", n.text).unwrap();
                    }
                    out.push_str(&self.iteration(body, indent));
                }
                Statement::ForSet(n, source, body, paths) => {
                    let item_ty = match Applied::of(source.ty.unwrap(), self.applied) {
                        Some(Applied::Set(item)) => item,
                        _ => unreachable!(),
                    };
                    let source = self.expr(source);
                    let mut escaped = HashSet::new();
                    block_escapes_or_rebinds(body, &mut escaped);
                    self.hoist_loop_freezes(&mut out, indent, &escaped, body);
                    self.unfrozen_locals.retain(|k| !escaped.contains(k));
                    if paths.is_some() {
                        writeln!(out, "{indent}for _, v_{} in value_set.items({source}) do", n.text).unwrap();
                    } else {
                        let order = match item_ty {
                            Type::Int | Type::I32 | Type::U32 | Type::String => "\"scalar\"",
                            Type::Bool => "\"bool\"",
                            _ => "\"none\"",
                        };
                        writeln!(out, "{indent}for _, v_{} in shared.items({source}, {order}) do", n.text).unwrap();
                    }
                    out.push_str(&self.iteration(body, indent));
                }
                Statement::ForRange(n, first, end, body) => {
                    let first = self.expr(first);
                    let end = self.expr(end);
                    let mut escaped = HashSet::new();
                    block_escapes_or_rebinds(body, &mut escaped);
                    self.hoist_loop_freezes(&mut out, indent, &escaped, body);
                    self.unfrozen_locals.retain(|k| !escaped.contains(k));
                    let end_term = if end.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                        || (end.starts_with("chk_i(") && end.ends_with(')'))
                    {
                        end
                    } else {
                        format!("({end})")
                    };
                    writeln!(out, "{indent}for v_{} = {first}, {end_term} - 1 do", n.text).unwrap();
                    out.push_str(&self.iteration(body, indent));
                }
                Statement::WhileBounded(cond, bound, body) => {
                    let bound_s = self.expr(bound);
                    let mut escaped = HashSet::new();
                    expr_escapes(cond, &mut escaped);
                    block_escapes_or_rebinds(body, &mut escaped);
                    self.hoist_loop_freezes(&mut out, indent, &escaped, body);
                    self.unfrozen_locals.retain(|k| !escaped.contains(k));
                    let end_term = if bound_s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                        || (bound_s.starts_with("chk_i(") && bound_s.ends_with(')'))
                    {
                        bound_s
                    } else {
                        format!("({bound_s})")
                    };
                    let cond_s = self.expr(cond);
                    writeln!(out, "{indent}for _w = 0, {end_term} - 1 do").unwrap();
                    writeln!(out, "{indent}  if not ({cond_s}) then break end").unwrap();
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
                    if self.release {
                        writeln!(out, "{indent}v_{}.spawn({work}, \"R0002\")", n.text).unwrap();
                    } else {
                        writeln!(out, "{indent}v_{}.spawn({work}, \"R0002: TaskScope sealed at {}\")", n.text, self.location(n.span.start)).unwrap();
                    }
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
                Statement::Defer(_, cleanup, true) => {
                    let body = self.block(cleanup, &format!("{indent}    "));
                    writeln!(out, "{indent}task_ctx.defer(function()\n{body}{indent}end)").unwrap();
                }
                Statement::Defer(_, cleanup, false) => {
                    let prefix = if b.value.is_some() { "return " } else { "" };
                    let body = self.block(cleanup, &format!("{indent}    "));
                    writeln!(out, "{indent}{prefix}task_state.owned(function(guard: any)").unwrap();
                    writeln!(out, "{indent}guard.own(function()\n{body}{indent}end)").unwrap();
                    owners.push(Some("-1".into()));
                }
                Statement::Let(n, _, e) if e.ty == Some(Type::Owner(OwnerKind::Connection)) => {
                    let prefix = if b.value.is_some() { "return " } else { "" };
                    writeln!(out,"{indent}{prefix}task_state.withPayload({}, function(v_{}: any)",self.expr(e),n.text).unwrap();
                    owners.push(None);
                }
                Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                    let is_var = matches!(s, Statement::Var(..));
                    let is_arr = matches!(
                        e.ty.and_then(|t| Applied::of(t, self.applied)),
                        Some(Applied::Array(_))
                    );
                    if self.emit_direct_inout_let(&mut out, indent, n, e, is_var, is_arr) {
                        continue;
                    }
                    self.frozen_locals.remove(&n.text);
                    let value = if is_var {
                        self.mutable.insert(n.text.clone());
                        if is_arr {
                            self.mutable_arrays.insert(n.text.clone());
                        } else {
                            self.mutable_arrays.remove(&n.text);
                        }
                        let v = self.owned_expr(e);
                        if matches!(e.kind, ExprKind::Array(_) | ExprKind::ArrayRepeat(..)) {
                            self.unfrozen_locals.insert(n.text.clone());
                        } else {
                            self.unfrozen_locals.remove(&n.text);
                        }
                        v
                    } else {
                        self.unfrozen_locals.remove(&n.text);
                        self.mutable_arrays.remove(&n.text);
                        self.expr(e)
                    };
                    if !self.release
                        || !self.emit_inline_checked_let(
                            &mut out,
                            indent,
                            &n.text,
                            &e.ty.unwrap().annotation(self.applied),
                            &value,
                        )
                    {
                        writeln!(
                            out,
                            "{indent}local v_{}: {} = {value}",
                            n.text,
                            e.ty.unwrap().annotation(self.applied)
                        )
                        .unwrap();
                    }
                }
                Statement::LetTuple(names, e) => {
                    let Type::Applied(id) = e.ty.unwrap() else {
                        unreachable!()
                    };
                    let Applied::Tuple(items) = &self.applied[id] else {
                        unreachable!()
                    };
                    let tmp = format!("_tup_{}", e.span.start);
                    writeln!(out, "{indent}local {tmp} = {}", self.expr(e)).unwrap();
                    for (i, (n, item_ty)) in names.iter().zip(items).enumerate() {
                        if n.text != "_" {
                            writeln!(
                                out,
                                "{indent}local v_{}: {} = {tmp}.f_{i}",
                                n.text,
                                item_ty.annotation(self.applied)
                            )
                            .unwrap();
                        }
                    }
                }
                Statement::MapSet(place, key, value, paths) => {
                    let root = self.raw(place);
                    if place.fields.is_empty() && is_flat_map_key(key.ty) {
                        let key_s = self.expr(key);
                        let value_s = self.expr(value);
                        if !self.inout.contains(&place.root.text) && !expr_has_inout(key) && !expr_has_inout(value) {
                            writeln!(out, "{indent}v_{} = map_set_local({root}, {key_s}, {value_s})", place.root.text).unwrap();
                        } else {
                            let store = self.store(place, &format!("map_set_local({root}, key, assigned)"));
                            writeln!(out, "{indent}do local key = {key_s}; local assigned = {value_s}; {store} end").unwrap();
                        }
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
                Statement::MapRemove(place, key, paths) => {
                    let root = self.raw(place);
                    if place.fields.is_empty() && is_flat_map_key(key.ty) {
                        let key_s = self.expr(key);
                        if !self.inout.contains(&place.root.text) && !expr_has_inout(key) {
                            writeln!(out, "{indent}v_{} = map_remove_local({root}, {key_s})", place.root.text).unwrap();
                        } else {
                            let store = self.store(place, &format!("map_remove_local({root}, key)"));
                            writeln!(out, "{indent}do local key = {key_s}; {store} end").unwrap();
                        }
                        continue;
                    }
                    let path = paths.luau(&self.expr(key), key.ty.unwrap());
                    let store = self.store(place, &format!("map_remove({root}, path)"));
                    writeln!(out, "{indent}do local path = {path}; {store} end").unwrap();
                }
                Statement::IndexSet(..) => unreachable!("index writes are lowered during checking"),
                Statement::ArraySet(place, index, value) => {
                    self.frozen_locals.remove(&place.root.text);
                    let root = self.raw(place);
                    let idx = self.expr(index);
                    let val_raw = self.expr(value);
                    let val = self.encode_array_item(value.ty.unwrap(), val_raw);
                    if place.fields.is_empty()
                        && !self.inout.contains(&place.root.text)
                        && !expr_has_inout(index)
                        && !expr_has_inout(value)
                    {
                        if self.unfrozen_locals.contains(&place.root.text) {
                            if self.proofs.is_set_in_bounds(s) {
                                writeln!(
                                    out,
                                    "{indent}{root}[{} + 1] = {val}",
                                    expr::wrap_term(&idx)
                                )
                                .unwrap();
                            } else if self.release {
                                if !idx.is_empty()
                                    && idx.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                                {
                                    writeln!(
                                        out,
                                        "{indent}if {root}[{idx} + 1] == nil then error(\"R0001\", 0) end; {root}[{idx} + 1] = {val}"
                                    )
                                    .unwrap();
                                } else {
                                    writeln!(
                                        out,
                                        "{indent}do local _i = ({idx}) + 1; if {root}[_i] == nil then error(\"R0001\", 0) end; {root}[_i] = {val} end"
                                    )
                                    .unwrap();
                                }
                            } else {
                                self.need_arr_set_raw = true;
                                writeln!(out, "{indent}arr_set_raw({root}, {idx}, {val})").unwrap();
                            }
                        } else {
                            self.need_arr_set_local = true;
                            writeln!(out, "{indent}v_{} = arr_set_local({root}, {idx}, {val})", place.root.text).unwrap();
                        }
                    } else {
                        self.need_arr_set_local = true;
                        let store = self.store(place, &format!("arr_set_local({root}, idx, assigned)"));
                        writeln!(
                            out,
                            "{indent}do local idx = {idx}; local assigned = {val}; {store} end"
                        )
                        .unwrap();
                    }
                }
                Statement::If(binding, c, a, b) => {
                    self.write_if(
                        &mut out,
                        indent,
                        IfBranch { binding: binding.as_ref(), cond: c, yes: a, no: b },
                        mode,
                    );
                }
                Statement::Assign(n, e) => {
                    self.frozen_locals.remove(&n.root.text);
                    if self.emit_direct_inout_assign(&mut out, indent, n, e) {
                        continue;
                    }
                    // Self-push `place = place.push(val)` mutates in-place when uniquely owned.
                    if let ExprKind::Method(base, op, args) = &e.kind {
                        if op.text == "push"
                            && matches!(Applied::of(base.ty.unwrap(), self.applied), Some(Applied::Array(_)))
                            && Place::from_expr(base).as_ref().is_some_and(|p| same_place(p, n))
                            && !expr_has_inout(&args[0])
                        {
                            let Some(Applied::Array(item_ty)) = Applied::of(base.ty.unwrap(), self.applied) else {
                                unreachable!()
                            };
                            let val_raw = self.expr(&args[0]);
                            let val = self.encode_array_item(item_ty, val_raw);
                            let root = self.raw(n);
                            if n.fields.is_empty() && !self.inout.contains(&n.root.text) {
                                if self.unfrozen_locals.contains(&n.root.text) {
                                    writeln!(out, "{indent}table.insert({root}, {val})").unwrap();
                                } else {
                                    self.need_arr_push_local = true;
                                    writeln!(out, "{indent}v_{} = arr_push_local({root}, {val})", n.root.text).unwrap();
                                }
                            } else {
                                self.need_arr_push_local = true;
                                let store = self.store(n, &format!("arr_push_local({root}, assigned)"));
                                writeln!(out, "{indent}do local assigned = {val}; {store} end").unwrap();
                            }
                            continue;
                        }
                    }
                    let rhs = self.owned_expr(e);
                    if n.fields.is_empty() && !self.inout.contains(&n.root.text) {
                        if matches!(e.kind, ExprKind::Array(_) | ExprKind::ArrayRepeat(..)) {
                            self.unfrozen_locals.insert(n.root.text.clone());
                        } else {
                            self.unfrozen_locals.remove(&n.root.text);
                        }
                        if !self.release
                            || !self.emit_inline_checked_assign(&mut out, indent, &n.root.text, &rhs)
                        {
                            writeln!(out, "{indent}v_{} = {rhs}", n.root.text).unwrap();
                        }
                    } else if n.fields.is_empty() && !expr_has_inout(e) {
                        self.unfrozen_locals.remove(&n.root.text);
                        writeln!(out, "{indent}v_{}.set({rhs})", n.root.text).unwrap();
                    } else {
                        self.unfrozen_locals.remove(&n.root.text);
                        writeln!(
                            out,
                            "{indent}do local assigned = {rhs}; {} end",
                            self.store(n, "assigned")
                        )
                        .unwrap();
                    }
                }
                Statement::Discard(e) => {
                    self.discard(&mut out, indent, e, mode);
                }
                Statement::Assert(e) => {
                    let cond = self.expr(e);
                    if self.release {
                        writeln!(out, "{indent}assert({cond}, \"R0002\")").unwrap();
                    } else {
                        writeln!(
                            out,
                            "{indent}assert({cond}, \"R0002: assertion failed at {}\")",
                            self.location(e.span.start)
                        )
                        .unwrap();
                    }
                }
            }
            if let Some(m) = &mut marks {
                if let Some(span) = statement_span(s) {
                    if out.len() > stmt_start {
                        m.push((stmt_start, out.len(), span));
                    }
                }
            }
        }
        if let Some(e) = &b.value {
            let tail_start = out.len();
            match mode {
                BlockMode::NativeLoop | BlockMode::Discard => {
                    self.discard(&mut out, indent, e, mode);
                }
                BlockMode::CaptureRet => {
                    writeln!(
                        out,
                        "{indent}local __ret: {} = {}",
                        e.ty.unwrap().annotation(self.applied),
                        self.expr(e)
                    )
                    .unwrap();
                }
                BlockMode::Ordinary | BlockMode::Task => {
                    if self.direct_return {
                        if let ExprKind::Return(arg) = &e.kind {
                            self.emit_direct_return(&mut out, indent, arg.as_deref());
                        } else {
                            writeln!(out, "{indent}return {}", self.expr(e)).unwrap();
                        }
                    } else {
                        writeln!(out, "{indent}return {}", self.expr(e)).unwrap();
                    }
                }
            }
            if let Some(m) = &mut marks {
                if out.len() > tail_start {
                    m.push((tail_start, out.len(), e.span));
                }
            }
        }
        if marks.is_some() {
            self.stmt_marks = marks;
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

    pub(super) fn emit_direct_return(&mut self, out: &mut String, indent: &str, arg: Option<&Expr>) {
        if let Some((returns_unit, ios)) = self.direct_inout_ret.clone() {
            let mut vals = Vec::new();
            if !returns_unit {
                vals.push(match arg {
                    Some(a) => self.expr(a),
                    None => "true".into(),
                });
            }
            for io in ios {
                vals.push(format!("v_{io}"));
            }
            writeln!(out, "{indent}do return {} end", vals.join(", ")).unwrap();
        } else {
            let val = match arg {
                Some(a) => self.expr(a),
                None => "true".into(),
            };
            writeln!(out, "{indent}do return {val} end").unwrap();
        }
    }

    pub(super) fn discard(&mut self, out: &mut String, indent: &str, e: &Expr, mode: BlockMode) {
        if self.direct_return {
            if let ExprKind::Return(arg) = &e.kind {
                self.emit_direct_return(out, indent, arg.as_deref());
                return;
            }
        }
        if mode == BlockMode::NativeLoop {
            match &e.kind {
                ExprKind::LoopExit(stop) => {
                    let keyword = if *stop { "break" } else { "continue" };
                    writeln!(out, "{indent}do {keyword} end").unwrap();
                    return;
                }
                ExprKind::If(c, yes, no) => {
                    self.write_if(
                        out,
                        indent,
                        IfBranch { binding: None, cond: c, yes, no },
                        mode,
                    );
                    return;
                }
                ExprKind::IfLet(n, c, yes, no) => {
                    self.write_if(
                        out,
                        indent,
                        IfBranch { binding: Some(n), cond: c, yes, no },
                        mode,
                    );
                    return;
                }
                _ => {}
            }
        }
        if self.emit_direct_inout_discard(out, indent, e) {
            return;
        }
        if let ExprKind::Match(value, arms) = &e.kind {
            if !matches!(value.kind, ExprKind::Engine(engine::Operation::Clone, _))
                && arms.iter().all(|a| {
                    iteration::plain_block(&a.body, mode == BlockMode::NativeLoop || self.direct_return)
                })
            {
                self.write_match(out, indent, value, arms, mode);
                return;
            }
        }
        writeln!(out, "{indent}do local _ = {} end", self.expr(e)).unwrap();
    }

    pub(super) fn write_match(&mut self, out: &mut String, indent: &str, value: &Expr, arms: &[Arm], mode: BlockMode) {
        let arm_mode = if mode == BlockMode::NativeLoop {
            BlockMode::NativeLoop
        } else {
            BlockMode::Discard
        };
        let shape = Applied::of(value.ty.unwrap(), self.applied);
        let option = matches!(shape, Some(Applied::Option(_)));
        writeln!(out, "{indent}do").unwrap();
        writeln!(out, "{indent}    local subject = {}", self.expr(value)).unwrap();
        let before = self.unfrozen_locals.clone();
        let mut surviving = before.clone();
        let before_frozen = self.frozen_locals.clone();
        let mut surviving_frozen = before_frozen.clone();
        for (i, a) in arms.iter().enumerate() {
            self.unfrozen_locals.clone_from(&before);
            self.frozen_locals.clone_from(&before_frozen);
            if a.variant.text == "_" {
                if i == 0 {
                    writeln!(out, "{indent}    if true then").unwrap();
                } else {
                    writeln!(out, "{indent}    else").unwrap();
                }
            } else {
                let condition = match (option, a.variant.text.as_str()) {
                    (true, "Some") => "subject ~= nil".into(),
                    (true, _) => "subject == nil".into(),
                    _ => format!("subject.tag == '{}'", a.variant.text),
                };
                writeln!(
                    out,
                    "{indent}    {} {condition} then",
                    if i == 0 { "if" } else { "elseif" }
                )
                .unwrap();
            }
            for (bi, n) in a.bindings.iter().enumerate() {
                if n.text == "_" {
                    continue;
                }
                let payload = if matches!(shape, Some(Applied::Admission(_) | Applied::Outcome(_))) {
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
                    format!("subject.p_{bi}")
                };
                writeln!(out, "{indent}  local v_{} = {payload}", n.text).unwrap();
            }
            out.push_str(&self.scoped_block(&a.body, &format!("{indent}  "), arm_mode));
            surviving.retain(|k| self.unfrozen_locals.contains(k));
            surviving_frozen.retain(|k| self.frozen_locals.contains(k));
        }
        self.unfrozen_locals = surviving;
        self.frozen_locals = surviving_frozen;
        writeln!(out, "{indent}  end\n{indent}end").unwrap();
    }

    pub(super) fn write_if(&mut self, out: &mut String, indent: &str, branch: IfBranch<'_>, mode: BlockMode) {
        let IfBranch { binding, cond: c, yes: a, no: b } = branch;
        let branch_mode = if mode == BlockMode::NativeLoop {
            mode
        } else {
            BlockMode::Ordinary
        };
        let empty_else = b.statements.is_empty() && b.value.is_none();
        if let Some(n) = binding {
            self.need_attempt = true;
            writeln!(out, "{indent}do").unwrap();
            writeln!(
                out,
                "{indent}  local ok, value = attempt(function() return {} end)",
                self.expr(c)
            )
            .unwrap();
            let before = self.unfrozen_locals.clone();
            let before_frozen = self.frozen_locals.clone();
            writeln!(out, "{indent}  if ok then").unwrap();
            writeln!(
                out,
                "{indent}    local v_{} = value :: {}",
                n.text,
                c.ty.unwrap().annotation(self.applied)
            )
            .unwrap();
            out.push_str(&self.scoped_block(a, &format!("{indent}    "), branch_mode));
            let after_a = std::mem::replace(&mut self.unfrozen_locals, before);
            let after_fa = std::mem::replace(&mut self.frozen_locals, before_frozen);
            if !empty_else {
                writeln!(out, "{indent}  else").unwrap();
                out.push_str(&self.scoped_block(b, &format!("{indent}    "), branch_mode));
            }
            self.unfrozen_locals.retain(|k| after_a.contains(k));
            self.frozen_locals.retain(|k| after_fa.contains(k));
            writeln!(out, "{indent}  end\n{indent}end").unwrap();
        } else {
            if self.emit_direct_inout_if(out, indent, c, a, b, branch_mode, empty_else) {
                return;
            }
            let condition = self.expr(c);
            let before = self.unfrozen_locals.clone();
            let before_frozen = self.frozen_locals.clone();
            writeln!(out, "{indent}if {condition} then").unwrap();
            out.push_str(&self.scoped_block(a, &format!("{indent}  "), branch_mode));
            let after_a = std::mem::replace(&mut self.unfrozen_locals, before);
            let after_fa = std::mem::replace(&mut self.frozen_locals, before_frozen);
            if !empty_else {
                writeln!(out, "{indent}else").unwrap();
                out.push_str(&self.scoped_block(b, &format!("{indent}  "), branch_mode));
            }
            self.unfrozen_locals.retain(|k| after_a.contains(k));
            self.frozen_locals.retain(|k| after_fa.contains(k));
            writeln!(out, "{indent}end").unwrap();
        }
    }

    pub(super) fn iteration(&mut self, body: &Block, indent: &str) -> String {
        let parent = self.finite_loop.replace(false);
        let mode = if iteration::plain_body(body) {
            BlockMode::NativeLoop
        } else {
            BlockMode::Ordinary
        };
        let code = self.scoped_block(body, &format!("{indent}  "), mode);
        let exits = std::mem::replace(&mut self.finite_loop, parent) == Some(true);
        if exits {
            self.loop_runtime = true;
            format!("{indent}  if finite_iteration(function()\n{code}{indent}  end) then break end\n{indent}end\n")
        } else {
            format!("{code}{indent}end\n")
        }
    }

    pub(super) fn branch(&mut self, b: &Block) -> String {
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
    pub(super) fn owned_expr(&mut self, e: &Expr) -> String {
        if let ExprKind::Construct(Type::Nominal(id), None, fields, None) = &e.kind {
            self.mutation_runtime = true;
            let fields = fields
                .iter()
                .map(|(f, v)| format!("f_{} = {}", f.as_ref().unwrap().text, self.owned_expr(v)))
                .collect::<Vec<_>>()
                .join(", ");
            return format!("owned({id}, {{{fields}}})");
        }
        if let ExprKind::Array(items) = &e.kind {
            if items.is_empty() {
                return "{}".into();
            }
            let Some(Applied::Array(item_ty)) = Applied::of(e.ty.unwrap(), self.applied) else {
                unreachable!()
            };
            let elems = items
                .iter()
                .map(|x| {
                    let s = self.expr(x);
                    self.encode_array_item(item_ty, s)
                })
                .collect::<Vec<_>>()
                .join(", ");
            return format!("({{{elems}}} :: {})", e.ty.unwrap().annotation(self.applied));
        }
        if let ExprKind::ArrayRepeat(val, count) = &e.kind {
            let Some(Applied::Array(item_ty)) = Applied::of(e.ty.unwrap(), self.applied) else {
                unreachable!()
            };
            let count_s = self.expr(count);
            let val_s = self.expr(val);
            let val_enc = self.encode_array_item(item_ty, val_s);
            return format!(
                "(table.create(math.max(0, {count_s}), {val_enc}) :: {})",
                e.ty.unwrap().annotation(self.applied)
            );
        }
        self.expr(e)
    }

    #[inline(never)]
    fn emit_inline_checked_let(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
        ann: &str,
        value: &str,
    ) -> bool {
        if expr::is_single_call_or_grouped(value, "chk_f") {
            let inner = &value[6..value.len() - 1];
            writeln!(
                out,
                "{indent}local v_{name}: {ann} = {inner}; if v_{name} - v_{name} ~= 0 then error(\"R0001\", 0) end"
            )
            .unwrap();
            return true;
        }
        if expr::is_single_call_or_grouped(value, "chk_i") {
            let inner = &value[6..value.len() - 1];
            self.helpers.insert("MAX_INT".into());
            writeln!(
                out,
                "{indent}local v_{name}: {ann} = ({inner}) + 0; if v_{name} < -MAX_INT or v_{name} > MAX_INT then error(\"R0001\", 0) end"
            )
            .unwrap();
            return true;
        }
        if value.starts_with("math.max(0e0, chk_f(")
            && value.ends_with("))")
            && expr::is_single_call_or_grouped(&value[14..value.len() - 1], "chk_f")
        {
            let inner = &value[20..value.len() - 2];
            writeln!(
                out,
                "{indent}local v_{name}: {ann} = {inner}; if v_{name} - v_{name} ~= 0 then error(\"R0001\", 0) end; if v_{name} <= 0e0 then v_{name} = 0e0 end"
            )
            .unwrap();
            return true;
        }
        false
    }

    #[inline(never)]
    fn emit_inline_checked_assign(
        &mut self,
        out: &mut String,
        indent: &str,
        name: &str,
        rhs: &str,
    ) -> bool {
        if expr::is_single_call_or_grouped(rhs, "chk_f") {
            let inner = &rhs[6..rhs.len() - 1];
            writeln!(
                out,
                "{indent}do local _v = {inner}; if _v - _v ~= 0 then error(\"R0001\", 0) end; v_{name} = _v end"
            )
            .unwrap();
            return true;
        }
        if expr::is_single_call_or_grouped(rhs, "chk_i") {
            let inner = &rhs[6..rhs.len() - 1];
            self.helpers.insert("MAX_INT".into());
            writeln!(
                out,
                "{indent}do local _v = ({inner}) + 0; if _v < -MAX_INT or _v > MAX_INT then error(\"R0001\", 0) end; v_{name} = _v end"
            )
            .unwrap();
            return true;
        }
        false
    }

    #[inline(never)]
    fn emit_direct_inout_discard(&mut self, out: &mut String, indent: &str, e: &Expr) -> bool {
        let ExprKind::Call(cname, cargs) = &e.kind else {
            return false;
        };
        let Some((callee, returns_unit, arg_vals, io_places)) =
            self.prepare_direct_inout(cname, cargs)
        else {
            return false;
        };
        let all_simple = io_places
            .iter()
            .all(|p| p.fields.is_empty() && !self.inout.contains(&p.root.text));
        if returns_unit && all_simple {
            let lhs = io_places
                .iter()
                .map(|p| format!("v_{}", p.root.text))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(out, "{indent}{lhs} = {callee}({})", arg_vals.join(", ")).unwrap();
        } else {
            let mut tmps = Vec::new();
            if !returns_unit {
                tmps.push("_r".to_owned());
            }
            tmps.extend((0..io_places.len()).map(|i| format!("_io_{i}")));
            let stores: Vec<_> = io_places
                .iter()
                .enumerate()
                .map(|(i, p)| self.store(p, &format!("_io_{i}")))
                .collect();
            writeln!(
                out,
                "{indent}do local {} = {callee}({}); {} end",
                tmps.join(", "),
                arg_vals.join(", "),
                stores.join("; ")
            )
            .unwrap();
        }
        true
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn emit_direct_inout_if(
        &mut self,
        out: &mut String,
        indent: &str,
        c: &Expr,
        a: &Block,
        b: &Block,
        branch_mode: BlockMode,
        empty_else: bool,
    ) -> bool {
        let (neg, direct_call) = match &c.kind {
            ExprKind::Not(inner) => match &inner.kind {
                ExprKind::Call(cname, cargs)
                    if self.direct_inout_fns.contains_key(&cname.text) =>
                {
                    (true, Some((cname, cargs)))
                }
                _ => (false, None),
            },
            ExprKind::Call(cname, cargs) if self.direct_inout_fns.contains_key(&cname.text) => {
                (false, Some((cname, cargs)))
            }
            _ => (false, None),
        };
        let Some((cname, cargs)) = direct_call else {
            return false;
        };
        let Some((callee, returns_unit, arg_vals, io_places)) =
            self.prepare_direct_inout(cname, cargs)
        else {
            return false;
        };
        let all_simple = io_places
            .iter()
            .all(|p| p.fields.is_empty() && !self.inout.contains(&p.root.text));
        writeln!(out, "{indent}do").unwrap();
        if !returns_unit && all_simple {
            let io_lhs = io_places
                .iter()
                .map(|p| format!("v_{}", p.root.text))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(out, "{indent}  local _c: boolean").unwrap();
            writeln!(
                out,
                "{indent}  _c, {io_lhs} = {callee}({})",
                arg_vals.join(", ")
            )
            .unwrap();
        } else {
            let mut tmps = Vec::new();
            if !returns_unit {
                tmps.push("_c".to_owned());
            }
            tmps.extend((0..io_places.len()).map(|i| format!("_io_{i}")));
            let stores: Vec<_> = io_places
                .iter()
                .enumerate()
                .map(|(i, p)| self.store(p, &format!("_io_{i}")))
                .collect();
            writeln!(
                out,
                "{indent}  local {} = {callee}({})",
                tmps.join(", "),
                arg_vals.join(", ")
            )
            .unwrap();
            writeln!(out, "{indent}  {}", stores.join("; ")).unwrap();
        }
        let cond_s = if neg { "(not _c)" } else { "_c" };
        let before = self.unfrozen_locals.clone();
        let before_frozen = self.frozen_locals.clone();
        writeln!(out, "{indent}  if {cond_s} then").unwrap();
        out.push_str(&self.scoped_block(a, &format!("{indent}    "), branch_mode));
        let after_a = std::mem::replace(&mut self.unfrozen_locals, before);
        let after_fa = std::mem::replace(&mut self.frozen_locals, before_frozen);
        if !empty_else {
            writeln!(out, "{indent}  else").unwrap();
            out.push_str(&self.scoped_block(b, &format!("{indent}    "), branch_mode));
        }
        self.unfrozen_locals.retain(|k| after_a.contains(k));
        self.frozen_locals.retain(|k| after_fa.contains(k));
        writeln!(out, "{indent}  end\n{indent}end").unwrap();
        true
    }

    #[inline(never)]
    pub(super) fn emit_direct_inout_expr(&mut self, n: &Name, args: &[Expr], ty: Type) -> Option<String> {
        let (callee, returns_unit, arg_vals, io_places) = self.prepare_direct_inout(n, args)?;
        let ann = ty.annotation(self.applied);
        let mut tmps = Vec::new();
        if !returns_unit {
            tmps.push("_r".to_owned());
        }
        tmps.extend((0..io_places.len()).map(|i| format!("_io_{i}")));
        let stores: Vec<_> = io_places
            .iter()
            .enumerate()
            .map(|(i, p)| self.store(p, &format!("_io_{i}")))
            .collect();
        let ret = if returns_unit { "true" } else { "_r" };
        Some(format!(
            "(function(): {ann} local {} = {callee}({}); {}; return {ret} end)()",
            tmps.join(", "),
            arg_vals.join(", "),
            stores.join("; ")
        ))
    }

    #[inline(never)]
    fn emit_direct_inout_let(
        &mut self,
        out: &mut String,
        indent: &str,
        n: &Name,
        e: &Expr,
        is_var: bool,
        is_arr: bool,
    ) -> bool {
        let ExprKind::Call(cname, cargs) = &e.kind else {
            return false;
        };
        let Some((callee, returns_unit, arg_vals, io_places)) =
            self.prepare_direct_inout(cname, cargs)
        else {
            return false;
        };
        if is_var {
            self.mutable.insert(n.text.clone());
            if is_arr {
                self.mutable_arrays.insert(n.text.clone());
            } else {
                self.mutable_arrays.remove(&n.text);
            }
        } else {
            self.mutable_arrays.remove(&n.text);
        }
        self.unfrozen_locals.remove(&n.text);
        self.frozen_locals.remove(&n.text);
        let ann = e.ty.unwrap().annotation(self.applied);
        let all_simple = io_places.iter().all(|p| {
            p.fields.is_empty() && !self.inout.contains(&p.root.text) && p.root.text != n.text
        });
        if !returns_unit && all_simple {
            let io_lhs = io_places
                .iter()
                .map(|p| format!("v_{}", p.root.text))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(out, "{indent}local v_{}: {ann}", n.text).unwrap();
            writeln!(
                out,
                "{indent}v_{}, {io_lhs} = {callee}({})",
                n.text,
                arg_vals.join(", ")
            )
            .unwrap();
        } else if returns_unit {
            let tmps: Vec<_> = (0..io_places.len()).map(|i| format!("_io_{i}")).collect();
            let stores: Vec<_> = io_places
                .iter()
                .enumerate()
                .map(|(i, p)| self.store(p, &format!("_io_{i}")))
                .collect();
            writeln!(
                out,
                "{indent}do local {} = {callee}({}); {} end",
                tmps.join(", "),
                arg_vals.join(", "),
                stores.join("; ")
            )
            .unwrap();
            writeln!(out, "{indent}local v_{}: {ann} = true", n.text).unwrap();
        } else {
            let mut tmps = vec!["_r".to_owned()];
            tmps.extend((0..io_places.len()).map(|i| format!("_io_{i}")));
            let stores: Vec<_> = io_places
                .iter()
                .enumerate()
                .map(|(i, p)| self.store(p, &format!("_io_{i}")))
                .collect();
            writeln!(out, "{indent}local v_{}: {ann}", n.text).unwrap();
            writeln!(
                out,
                "{indent}do local {} = {callee}({}); {}; v_{} = _r end",
                tmps.join(", "),
                arg_vals.join(", "),
                stores.join("; "),
                n.text
            )
            .unwrap();
        }
        true
    }

    #[inline(never)]
    fn emit_direct_inout_assign(
        &mut self,
        out: &mut String,
        indent: &str,
        n: &Place,
        e: &Expr,
    ) -> bool {
        let ExprKind::Call(cname, cargs) = &e.kind else {
            return false;
        };
        let Some((callee, returns_unit, arg_vals, io_places)) =
            self.prepare_direct_inout(cname, cargs)
        else {
            return false;
        };
        self.unfrozen_locals.remove(&n.root.text);
        let dst_simple = n.fields.is_empty() && !self.inout.contains(&n.root.text);
        let all_simple = dst_simple
            && io_places.iter().all(|p| {
                p.fields.is_empty()
                    && !self.inout.contains(&p.root.text)
                    && p.root.text != n.root.text
            });
        if !returns_unit && all_simple {
            let io_lhs = io_places
                .iter()
                .map(|p| format!("v_{}", p.root.text))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(
                out,
                "{indent}v_{}, {io_lhs} = {callee}({})",
                n.root.text,
                arg_vals.join(", ")
            )
            .unwrap();
        } else {
            let mut tmps = Vec::new();
            if !returns_unit {
                tmps.push("_r".to_owned());
            }
            tmps.extend((0..io_places.len()).map(|i| format!("_io_{i}")));
            let mut stores: Vec<_> = io_places
                .iter()
                .enumerate()
                .map(|(i, p)| self.store(p, &format!("_io_{i}")))
                .collect();
            stores.push(self.store(n, if returns_unit { "true" } else { "_r" }));
            writeln!(
                out,
                "{indent}do local {} = {callee}({}); {} end",
                tmps.join(", "),
                arg_vals.join(", "),
                stores.join("; ")
            )
            .unwrap();
        }
        true
    }

    pub(super) fn prepare_direct_inout<'b>(
        &mut self,
        name: &Name,
        args: &'b [Expr],
    ) -> Option<(String, bool, Vec<String>, Vec<&'b Place>)> {
        if self.checked_caller && self.checked_returns.contains(&name.text) {
            return None;
        }
        let (returns_unit, inout_flags) = self.direct_inout_fns.get(&name.text)?.clone();
        let mut arg_vals = Vec::with_capacity(args.len());
        let mut io_places = Vec::new();
        for (arg, is_io) in args.iter().zip(inout_flags) {
            if is_io {
                let ExprKind::Inout(place) = &arg.kind else {
                    unreachable!("inout parameter expects Inout argument");
                };
                arg_vals.push(self.raw(place));
                io_places.push(place);
            } else {
                arg_vals.push(self.expr(arg));
            }
        }
        for place in &io_places {
            self.unfrozen_locals.remove(&place.root.text);
            self.frozen_locals.remove(&place.root.text);
        }
        Some((format!("f_{}", name.text), returns_unit, arg_vals, io_places))
    }

    fn hoist_loop_freezes(
        &mut self,
        out: &mut String,
        indent: &str,
        escaped: &HashSet<String>,
        body: &Block,
    ) {
        if self.mutable_arrays.is_empty() || escaped.is_empty() {
            return;
        }
        let mut mutated = HashSet::new();
        block_mutates_places(body, &mut mutated);
        let mut to_freeze: Vec<String> = self
            .mutable_arrays
            .iter()
            .filter(|name| {
                !self.inout.contains(*name)
                    && !self.frozen_locals.contains(*name)
                    && escaped.contains(*name)
                    && !mutated.contains(*name)
            })
            .cloned()
            .collect();
        to_freeze.sort();
        for name in to_freeze {
            writeln!(
                out,
                "{indent}if not table.isfrozen(v_{name}) then table.freeze(v_{name}) end"
            )
            .unwrap();
            self.unfrozen_locals.remove(&name);
            self.frozen_locals.insert(name);
        }
    }
}

fn block_mutates_places(b: &Block, out: &mut HashSet<String>) {
    for s in &b.statements {
        match s {
            Statement::Assign(p, e) => {
                out.insert(p.root.text.clone());
                expr_mutates_places(e, out);
            }
            Statement::ArraySet(p, i, v) | Statement::IndexSet(p, i, v) => {
                out.insert(p.root.text.clone());
                expr_mutates_places(i, out);
                expr_mutates_places(v, out);
            }
            Statement::MapSet(p, k, v, _) => {
                out.insert(p.root.text.clone());
                expr_mutates_places(k, out);
                expr_mutates_places(v, out);
            }
            Statement::MapRemove(p, k, _) => {
                out.insert(p.root.text.clone());
                expr_mutates_places(k, out);
            }
            Statement::Var(n, _, e) | Statement::Let(n, _, e) => {
                out.insert(n.text.clone());
                expr_mutates_places(e, out);
            }
            Statement::LetTuple(names, e) => {
                for n in names {
                    out.insert(n.text.clone());
                }
                expr_mutates_places(e, out);
            }
            Statement::Discard(e) | Statement::Assert(e) | Statement::PayloadLet(_, e) => {
                expr_mutates_places(e, out);
            }
            Statement::If(_, c, a, b) => {
                expr_mutates_places(c, out);
                block_mutates_places(a, out);
                block_mutates_places(b, out);
            }
            Statement::ForArray(_, s, body)
            | Statement::ForSet(_, s, body, _)
            | Statement::ForMap(_, _, s, body) => {
                expr_mutates_places(s, out);
                block_mutates_places(body, out);
            }
            Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                expr_mutates_places(a, out);
                expr_mutates_places(b, out);
                block_mutates_places(body, out);
            }
            Statement::ForReceiver(_, _, body)
            | Statement::ForDrained(_, _, body)
            | Statement::ForOwnerMap(_, _, _, body)
            | Statement::Defer(_, body, _)
            | Statement::Spawn(_, body, _)
            | Statement::Branch(_, body, _) => block_mutates_places(body, out),
            Statement::Group { arms, .. } => {
                for (arm, _) in arms {
                    block_mutates_places(arm, out);
                }
            }
            Statement::OpenScope(_, _, Some((_, args))) => {
                for a in args {
                    expr_mutates_places(a, out);
                }
            }
            _ => {}
        }
    }
    if let Some(e) = &b.value {
        expr_mutates_places(e, out);
    }
}

fn expr_mutates_places(e: &Expr, out: &mut HashSet<String>) {
    use ExprKind::*;
    match &e.kind {
        Inout(p) => {
            out.insert(p.root.text.clone());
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
        | Rebind(x)
        | Atom(_, x)
        | Sleep(x)
        | JsonEncode(x)
        | JsonDecode(_, _, x)
        | RobloxPropertyRead(x, ..)
        | RemoteSend(_, _, x)
        | OptionBlock(x)
        | Transform(_, x) => expr_mutates_places(x, out),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b)
        | RobloxPropertyWrite(a, _, _, b)
        | ProfileScope(a, b) => {
            expr_mutates_places(a, out);
            expr_mutates_places(b, out);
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
            for a in xs {
                expr_mutates_places(a, out);
            }
        }
        Method(base, _, args) | Invoke(base, args) => {
            expr_mutates_places(base, out);
            for a in args {
                expr_mutates_places(a, out);
            }
        }
        Construct(_, _, fields, base) => {
            for (_, v) in fields {
                expr_mutates_places(v, out);
            }
            if let Some(b) = base {
                expr_mutates_places(b, out);
            }
        }
        PackRecord(_, fields) => {
            for (_, v) in fields {
                expr_mutates_places(v, out);
            }
        }
        OwnerMapContains(_, k, _) => expr_mutates_places(k, out),
        OwnerMapOp(_, _, k, _, input, limit) => {
            expr_mutates_places(k, out);
            if let Some(v) = input {
                expr_mutates_places(v, out);
            }
            if let Some(v) = limit {
                expr_mutates_places(v, out);
            }
        }
        If(c, a, b) | IfLet(_, c, a, b) => {
            expr_mutates_places(c, out);
            block_mutates_places(a, out);
            block_mutates_places(b, out);
        }
        Block(b) | EventHandler(_, b) | Closure(_, b) => block_mutates_places(b, out),
        Match(v, arms) => {
            expr_mutates_places(v, out);
            for arm in arms {
                block_mutates_places(&arm.body, out);
            }
        }
        _ => {}
    }
}
