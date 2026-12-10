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

#[derive(Clone, Copy)]
pub(super) enum ValueTarget<'a> {
    Return,
    Assign(&'a str),
}

pub(super) struct PreparedDirectInout<'b> {
    pub callee: String,
    pub returns_unit: bool,
    pub pre: String,
    pub arg_vals: Vec<String>,
    pub io_places: Vec<&'b Place>,
}

impl Emitter<'_> {
    fn fresh_tmp(&mut self) -> String {
        let id = self.tmp_counter;
        self.tmp_counter += 1;
        format!("_t{id}")
    }

    pub(super) fn block(&mut self, b: &Block, indent: &str) -> String {
        self.scoped_block(b, indent, BlockMode::Ordinary)
    }

    pub(super) fn work(&mut self, task: &Block, moved: &[Name], indent: &str) -> String {
        let saved_unfrozen = std::mem::take(&mut self.unfrozen_locals);
        let saved_frozen = std::mem::take(&mut self.frozen_locals);
        let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
        let saved_pre = self.vec3_pre.take();
        let mut body = self.scoped_block(task, &format!("{indent}    "), BlockMode::Task);
        self.vec3_pre = saved_pre;
        self.return_vec3 = saved_ret_v3;
        self.unfrozen_locals = saved_unfrozen;
        self.frozen_locals = saved_frozen;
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
        self.scoped_block_to(b, indent, mode, None)
    }

    fn scoped_block_to(
        &mut self,
        b: &Block,
        indent: &str,
        mode: BlockMode,
        target: Option<ValueTarget<'_>>,
    ) -> String {
        let mut out = String::new();
        let mut owners = Vec::new();
        let mut block_declared: HashSet<String> = HashSet::new();
        let saved_vec3 = self.vec3_locals.clone();
        let mut deferred_mutated: HashSet<String> = HashSet::new();
        let mut deferred_escaped: HashSet<String> = HashSet::new();
        let mut marks = self.stmt_marks.take();
        let tail_returns = b.value.is_some()
            && matches!(mode, BlockMode::Ordinary | BlockMode::Task)
            && !matches!(target, Some(ValueTarget::Assign(_)));
        let stmt_mode = if matches!(target, Some(ValueTarget::Assign(_)))
            && mode != BlockMode::NativeLoop
        {
            BlockMode::Discard
        } else {
            mode
        };
        for s in &b.statements {
            let stmt_start = out.len();
            match s {
                Statement::Channel(tx, rx, item, one) => {
                    let prefix = if tail_returns { "return " } else { "" };
                    writeln!(out,"{indent}{prefix}task_state.withChannel({one}, function(v_{}: any, v_{}: any)",tx.text,rx.text).unwrap();
                    self.vec3_locals.remove(&tx.text);
                    self.vec3_locals.remove(&rx.text);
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
                        self.vec3_locals.remove(&binding.text);
                        writeln!(
                            out,
                            "{indent}local v_{} = task_state.recordFields(v_{}).f_{}",
                            binding.text, source.text, field.text
                        )
                        .unwrap();
                    }
                }
                Statement::ForOwnerMap(key, item, map, body) => {
                    let mut mutated = HashSet::new();
                    block_mutates_places(body, &mut mutated);
                    let mut escaped = HashSet::new();
                    self.block_escapes_or_rebinds(body, &mut escaped);
                    self.unfrozen_locals.retain(|k| !escaped.contains(k) && !mutated.contains(k));
                    self.frozen_locals.retain(|k| !mutated.contains(k));
                    let before_unfrozen = self.unfrozen_locals.clone();
                    let before_frozen = self.frozen_locals.clone();
                    let before_vec3 = self.vec3_locals.clone();
                    let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
                    let saved_pre = self.vec3_pre.take();
                    writeln!(
                        out,
                        "{indent}task_state.withPayload(v_{}.drain(), function(queue: any)",
                        map.text
                    )
                    .unwrap();
                    writeln!(out, "{indent}for index = 1, queue.n do").unwrap();
                    if let Some(key) = key {
                        self.vec3_locals.remove(&key.text);
                        writeln!(out, "{indent}local v_{} = queue.keys[index]", key.text).unwrap();
                    }
                    self.vec3_locals.remove(&item.text);
                    writeln!(out, "{indent}local v_{} = queue[index]", item.text).unwrap();
                    // A unit-valued tail belongs to the iteration, not the loop closure.
                    writeln!(out, "{indent}local function iteration()").unwrap();
                    out.push_str(&self.block(body, &format!("{indent}    ")));
                    self.vec3_pre = saved_pre;
                    self.return_vec3 = saved_ret_v3;
                    self.vec3_locals = before_vec3;
                    self.unfrozen_locals.retain(|k| before_unfrozen.contains(k));
                    self.frozen_locals.retain(|k| before_frozen.contains(k));
                    writeln!(
                        out,
                        "{indent}end\n{indent}iteration()\n{indent}end\n{indent}end)"
                    )
                    .unwrap();
                }
                Statement::DrainOwnerMap(n, src) => {
                    let prefix = if tail_returns { "return " } else { "" };
                    writeln!(
                        out,
                        "{indent}{prefix}task_state.withPayload(v_{}.drain(), function(v_{}: any)",
                        src.text, n.text
                    )
                    .unwrap();
                    self.vec3_locals.remove(&n.text);
                    owners.push(None);
                }
                Statement::MoveEndpoint(n, src) => {
                    let prefix = if tail_returns { "return " } else { "" };
                    writeln!(
                        out,
                        "{indent}{prefix}task_state.withEndpoint(v_{}, function(v_{}: any)",
                        src.text, n.text
                    )
                    .unwrap();
                    self.vec3_locals.remove(&n.text);
                    owners.push(None);
                }
                Statement::SenderCopy(n, src) => {
                    self.vec3_locals.remove(&n.text);
                    writeln!(out, "{indent}local v_{} = v_{}", n.text, src.text).unwrap()
                }
                Statement::PayloadLet(n, e) => {
                    let prefix = if tail_returns { "return " } else { "" };
                    let val = self.expr(e);
                    writeln!(
                        out,
                        "{indent}{prefix}task_state.withPayload({val}, function(v_{}: any)",
                        n.text
                    )
                    .unwrap();
                    self.vec3_locals.remove(&n.text);
                    owners.push(None);
                }
                Statement::FinishQueue(n, src, resource) => {
                    self.vec3_locals.remove(&n.text);
                    if *resource {
                        let prefix = if tail_returns { "return " } else { "" };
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
                    self.block_escapes_or_rebinds(body, &mut escaped);
                    self.hoist_loop_freezes(&mut out, indent, &escaped, body, None);
                    self.unfrozen_locals.retain(|k| !escaped.contains(k));
                    let before_vec3 = self.vec3_locals.clone();
                    self.vec3_locals.remove(&key.text);
                    self.vec3_locals.remove(&item.text);
                    if let Type::Nominal(id) = key_ty {
                        writeln!(out, "{indent}for raw_k, stored in {source} do").unwrap();
                        writeln!(out, "{indent}    local v_{}: {} = seal({id}, {{tag = raw_k}})", key.text, key_ty.annotation(self.applied)).unwrap();
                    } else {
                        writeln!(out, "{indent}for v_{}, stored in {source} do", key.text).unwrap();
                    }
                    writeln!(out, "{indent}    local v_{} = if stored == present_none then nil else stored", item.text).unwrap();
                    out.push_str(&self.iteration(body, indent));
                    self.vec3_locals = before_vec3;
                }
                Statement::ForArray(n, source, body) => {
                    let Some(Applied::Array(item_ty)) = Applied::of(source.ty.unwrap(), self.applied) else {
                        unreachable!()
                    };
                    let mut mutated_in_body = HashSet::new();
                    block_mutates_places(body, &mut mutated_in_body);
                    let body_has_extern =
                        block_has_extern(body, &self.extern_fns, self.applied, self.declarations);
                    let source_s = if !body_has_extern
                        && Place::from_expr(source).as_ref().is_some_and(|p| {
                            !self.inout.contains(&p.root.text)
                                && !mutated_in_body.contains(&p.root.text)
                        })
                    {
                        self.raw_read(source)
                    } else {
                        self.expr(source)
                    };
                    let mut escaped = HashSet::new();
                    self.block_escapes_or_rebinds(body, &mut escaped);
                    self.hoist_loop_freezes(&mut out, indent, &escaped, body, None);
                    self.unfrozen_locals.retain(|k| !escaped.contains(k));
                    let before_vec3 = self.vec3_locals.clone();
                    self.vec3_locals.remove(&n.text);
                    let iter_src = if !body_has_extern {
                        source_s
                    } else {
                        let levels = self.array_levels(source.ty.unwrap());
                        self.copies.push(format!("{}: snapshot mutable native arrays before iteration", self.location(source.span.start)));
                        if levels <= 1 {
                            self.need_array_snapshot_1 = true;
                            format!("array_snapshot_1({source_s})")
                        } else {
                            self.need_array_snapshot = true;
                            format!("array_snapshot({source_s}, {levels})")
                        }
                    };
                    if array_uses_sentinel(item_ty, self.applied) {
                        self.need_arr_dec = true;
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
                    self.vec3_locals = before_vec3;
                }
                Statement::ForSet(n, source, body, paths) => {
                    let item_ty = match Applied::of(source.ty.unwrap(), self.applied) {
                        Some(Applied::Set(item)) => item,
                        _ => unreachable!(),
                    };
                    let source = self.expr(source);
                    let mut escaped = HashSet::new();
                    self.block_escapes_or_rebinds(body, &mut escaped);
                    self.hoist_loop_freezes(&mut out, indent, &escaped, body, None);
                    self.unfrozen_locals.retain(|k| !escaped.contains(k));
                    let before_vec3 = self.vec3_locals.clone();
                    self.vec3_locals.remove(&n.text);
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
                    self.vec3_locals = before_vec3;
                }
                Statement::ForRange(n, first, end, body) => {
                    let first = self.expr(first);
                    let end = self.expr(end);
                    let mut escaped = HashSet::new();
                    self.block_escapes_or_rebinds(body, &mut escaped);
                    self.hoist_loop_freezes(&mut out, indent, &escaped, body, None);
                    self.unfrozen_locals.retain(|k| !escaped.contains(k));
                    let before_vec3 = self.vec3_locals.clone();
                    self.vec3_locals.remove(&n.text);
                    let end_term = if end.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                        || (end.starts_with("chk_i(") && end.ends_with(')'))
                    {
                        end
                    } else {
                        format!("({end})")
                    };
                    writeln!(out, "{indent}for v_{} = {first}, {end_term} - 1 do", n.text).unwrap();
                    out.push_str(&self.iteration(body, indent));
                    self.vec3_locals = before_vec3;
                }
                Statement::WhileBounded(cond, bound, body) => {
                    let bound_s = self.expr(bound);
                    let mut escaped = HashSet::new();
                    self.expr_escapes(cond, &mut escaped);
                    self.block_escapes_or_rebinds(body, &mut escaped);
                    let mut cond_mutated = HashSet::new();
                    expr_mutates_places(cond, &mut cond_mutated);
                    self.frozen_locals.retain(|k| !cond_mutated.contains(k));
                    self.hoist_loop_freezes(&mut out, indent, &escaped, body, Some(&cond_mutated));
                    self.unfrozen_locals
                        .retain(|k| !escaped.contains(k) && !cond_mutated.contains(k));
                    let end_term = if bound_s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                        || (bound_s.starts_with("chk_i(") && bound_s.ends_with(')'))
                    {
                        bound_s
                    } else {
                        format!("({bound_s})")
                    };
                    let before_cond_u = self.unfrozen_locals.clone();
                    let before_cond_f = self.frozen_locals.clone();
                    let saved_pre = self.vec3_pre.take();
                    let cond_s = self.expr(cond);
                    self.vec3_pre = saved_pre;
                    writeln!(out, "{indent}for _w = 0, {end_term} - 1 do").unwrap();
                    writeln!(out, "{indent}  if not ({cond_s}) then break end").unwrap();
                    out.push_str(&self.iteration(body, indent));
                    self.unfrozen_locals.retain(|k| before_cond_u.contains(k));
                    self.frozen_locals.retain(|k| before_cond_f.contains(k));
                }
                Statement::ForReceiver(n, src, body) => {
                    let mut mutated = HashSet::new();
                    block_mutates_places(body, &mut mutated);
                    let mut escaped = HashSet::new();
                    self.block_escapes_or_rebinds(body, &mut escaped);
                    self.unfrozen_locals
                        .retain(|k| !escaped.contains(k) && !mutated.contains(k));
                    self.frozen_locals.retain(|k| !mutated.contains(k));
                    let before_unfrozen = self.unfrozen_locals.clone();
                    let before_frozen = self.frozen_locals.clone();
                    let before_vec3 = self.vec3_locals.clone();
                    let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
                    let saved_pre = self.vec3_pre.take();
                    self.vec3_locals.remove(&n.text);
                    writeln!(out, "{indent}task_state.forReceiver(v_{}, function(v_{}: any)", src.text, n.text).unwrap();
                    let parent = self.finite_loop.take();
                    out.push_str(&self.block(body, &format!("{indent}    ")));
                    self.finite_loop = parent;
                    self.vec3_pre = saved_pre;
                    self.return_vec3 = saved_ret_v3;
                    self.vec3_locals = before_vec3;
                    self.unfrozen_locals.retain(|k| before_unfrozen.contains(k));
                    self.frozen_locals.retain(|k| before_frozen.contains(k));
                    if body.value.is_none() {
                        writeln!(out, "{indent}    return true").unwrap();
                    }
                    writeln!(out, "{indent}end)").unwrap();
                }
                Statement::ForDrained(n, src, body) => {
                    let mut mutated = HashSet::new();
                    block_mutates_places(body, &mut mutated);
                    let mut escaped = HashSet::new();
                    self.block_escapes_or_rebinds(body, &mut escaped);
                    self.unfrozen_locals
                        .retain(|k| !escaped.contains(k) && !mutated.contains(k));
                    self.frozen_locals.retain(|k| !mutated.contains(k));
                    let before_unfrozen = self.unfrozen_locals.clone();
                    let before_frozen = self.frozen_locals.clone();
                    let before_vec3 = self.vec3_locals.clone();
                    self.vec3_locals.remove(&n.text);
                    writeln!(out, "{indent}for index = 1, v_{}.n do", src.text).unwrap();
                    writeln!(
                        out,
                        "{indent}    local v_{} = v_{}[index]",
                        n.text, src.text
                    )
                    .unwrap();
                    out.push_str(&self.block(body, &format!("{indent}    ")));
                    self.vec3_locals = before_vec3;
                    self.unfrozen_locals.retain(|k| before_unfrozen.contains(k));
                    self.frozen_locals.retain(|k| before_frozen.contains(k));
                    writeln!(out, "{indent}    v_{}[index] = nil", src.text).unwrap();
                    writeln!(out, "{indent}end").unwrap();
                }
                Statement::MoveOwner(new, old) => {
                    self.vec3_locals.remove(&new.text);
                    writeln!(out, "{indent}local v_{} = v_{}", new.text, old.text).unwrap();
                }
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
                    let prefix = if tail_returns { "return " } else { "" };
                    writeln!(
                        out,
                        "{indent}{prefix}task_state.owned(function(v_{}: any){}",
                        n.text, if !tail_returns { ": ()" } else { "" }
                    )
                    .unwrap();
                    self.vec3_locals.remove(&n.text);
                    if let Some((op, _)) = cleanup {
                        writeln!(out, "{indent}v_{}.token('{}', function() functions.f_{}({}) end)", n.text, op.text, op.text, captures.join(", ")).unwrap();
                    }
                    owners.push(Some(kind.abi_tag()));
                }
                Statement::Group { race, arms, bindings, .. } => {
                    let works = arms.iter().map(|(body,moved)| self.work(body,moved,indent)).collect::<Vec<_>>().join(", ");
                    let prefix = if tail_returns { "return " } else { "" };
                    writeln!(out,"{indent}{prefix}task_state.withPayload(task_state.group({race}, {{{works}}}), function(results: any)").unwrap();
                    for (i, n) in bindings.iter().enumerate() {
                        self.vec3_locals.remove(&n.text);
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
                    block_mutates_places(cleanup, &mut deferred_mutated);
                    self.block_escapes_or_rebinds(cleanup, &mut deferred_escaped);
                    let saved_u = std::mem::take(&mut self.unfrozen_locals);
                    let saved_f = std::mem::take(&mut self.frozen_locals);
                    let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
                    let saved_pre = self.vec3_pre.take();
                    let body = self.block(cleanup, &format!("{indent}    "));
                    self.vec3_pre = saved_pre;
                    self.return_vec3 = saved_ret_v3;
                    self.unfrozen_locals = saved_u;
                    self.frozen_locals = saved_f;
                    self.frozen_locals.retain(|k| !deferred_mutated.contains(k));
                    self.unfrozen_locals
                        .retain(|k| !deferred_escaped.contains(k) && !deferred_mutated.contains(k));
                    writeln!(out, "{indent}task_ctx.defer(function()\n{body}{indent}end)").unwrap();
                }
                Statement::Defer(_, cleanup, false) => {
                    block_mutates_places(cleanup, &mut deferred_mutated);
                    self.block_escapes_or_rebinds(cleanup, &mut deferred_escaped);
                    let prefix = if tail_returns { "return " } else { "" };
                    let saved_u = std::mem::take(&mut self.unfrozen_locals);
                    let saved_f = std::mem::take(&mut self.frozen_locals);
                    let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
                    let saved_pre = self.vec3_pre.take();
                    let body = self.block(cleanup, &format!("{indent}    "));
                    self.vec3_pre = saved_pre;
                    self.return_vec3 = saved_ret_v3;
                    self.unfrozen_locals = saved_u;
                    self.frozen_locals = saved_f;
                    writeln!(out, "{indent}{prefix}task_state.owned(function(guard: any)").unwrap();
                    writeln!(out, "{indent}guard.own(function()\n{body}{indent}end)").unwrap();
                    owners.push(Some("-1".into()));
                }
                Statement::Let(n, _, e) if e.ty == Some(Type::Owner(OwnerKind::Connection)) => {
                    let prefix = if tail_returns { "return " } else { "" };
                    writeln!(out,"{indent}{prefix}task_state.withPayload({}, function(v_{}: any)",self.expr(e),n.text).unwrap();
                    self.vec3_locals.remove(&n.text);
                    owners.push(None);
                }
                Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                    block_declared.insert(n.text.clone());
                    let is_var = matches!(s, Statement::Var(..));
                    let is_arr = matches!(
                        e.ty.and_then(|t| Applied::of(t, self.applied)),
                        Some(Applied::Array(_))
                    );
                    if self.emit_direct_inout_let(&mut out, indent, n, e, is_var, is_arr) {
                        self.vec3_locals.remove(&n.text);
                        continue;
                    }
                    if self.emit_vec3_let(&mut out, indent, n, e, is_var) {
                        continue;
                    }
                    if self.is_liftable_value(e, false) {
                        let ann = e.ty.unwrap().annotation(self.applied);
                        if expr_mentions_name(e, &n.text) {
                            let tmp = self.fresh_tmp();
                            writeln!(out, "{indent}local {tmp}: {ann}").unwrap();
                            self.emit_value_to(&mut out, indent, e, stmt_mode, ValueTarget::Assign(&tmp));
                            self.vec3_locals.remove(&n.text);
                            self.frozen_locals.remove(&n.text);
                            self.unfrozen_locals.remove(&n.text);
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
                            writeln!(out, "{indent}local v_{}: {ann} = {tmp}", n.text).unwrap();
                        } else {
                            let dst = format!("v_{}", n.text);
                            writeln!(out, "{indent}local {dst}: {ann}").unwrap();
                            self.emit_value_to(&mut out, indent, e, stmt_mode, ValueTarget::Assign(&dst));
                            self.vec3_locals.remove(&n.text);
                            self.frozen_locals.remove(&n.text);
                            self.unfrozen_locals.remove(&n.text);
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
                        }
                        continue;
                    }
                    self.frozen_locals.remove(&n.text);
                    let (pre, value) = self.with_vec3_pre(indent, |this| {
                        if is_var {
                            let v = this.owned_expr(e);
                            this.mutable.insert(n.text.clone());
                            if is_arr {
                                this.mutable_arrays.insert(n.text.clone());
                            } else {
                                this.mutable_arrays.remove(&n.text);
                            }
                            if matches!(e.kind, ExprKind::Array(_) | ExprKind::ArrayRepeat(..)) {
                                this.unfrozen_locals.insert(n.text.clone());
                            } else {
                                this.unfrozen_locals.remove(&n.text);
                            }
                            v
                        } else {
                            let v = this.expr(e);
                            this.unfrozen_locals.remove(&n.text);
                            this.mutable_arrays.remove(&n.text);
                            v
                        }
                    });
                    self.vec3_locals.remove(&n.text);
                    let ann = e.ty.unwrap().annotation(self.applied);
                    if pre.is_empty() {
                        if !self.release
                            || !self.emit_inline_checked_let(&mut out, indent, &n.text, &ann, &value)
                        {
                            writeln!(out, "{indent}local v_{}: {ann} = {value}", n.text).unwrap();
                        }
                    } else {
                        let inner = format!("{indent}  ");
                        writeln!(out, "{indent}local v_{}: {ann}", n.text).unwrap();
                        writeln!(out, "{indent}do").unwrap();
                        for line in pre.lines() {
                            writeln!(out, "  {line}").unwrap();
                        }
                        if !self.release
                            || !self.emit_inline_checked_assign(&mut out, &inner, &n.text, &value)
                        {
                            writeln!(out, "{inner}v_{} = {value}", n.text).unwrap();
                        }
                        writeln!(out, "{indent}end").unwrap();
                    }
                }
                Statement::LetTuple(names, e) => {
                    let Type::Applied(id) = e.ty.unwrap() else {
                        unreachable!()
                    };
                    let Applied::Tuple(items) = &self.applied[id] else {
                        unreachable!()
                    };
                    let tmp = self.fresh_tmp();
                    if self.is_liftable_value(e, false) {
                        writeln!(
                            out,
                            "{indent}local {tmp}: {}",
                            e.ty.unwrap().annotation(self.applied)
                        )
                        .unwrap();
                        self.emit_value_to(&mut out, indent, e, stmt_mode, ValueTarget::Assign(&tmp));
                    } else {
                        let (pre, val) = self.with_vec3_pre(indent, |this| this.expr(e));
                        if pre.is_empty() {
                            writeln!(out, "{indent}local {tmp} = {val}").unwrap();
                        } else {
                            writeln!(
                                out,
                                "{indent}local {tmp}: {}",
                                e.ty.unwrap().annotation(self.applied)
                            )
                            .unwrap();
                            writeln!(out, "{indent}do").unwrap();
                            for line in pre.lines() {
                                writeln!(out, "  {line}").unwrap();
                            }
                            writeln!(out, "{indent}  {tmp} = {val}").unwrap();
                            writeln!(out, "{indent}end").unwrap();
                        }
                    }
                    for (i, (n, item_ty)) in names.iter().zip(items).enumerate() {
                        if n.text != "_" {
                            block_declared.insert(n.text.clone());
                            self.vec3_locals.remove(&n.text);
                            self.mutable.remove(&n.text);
                            self.mutable_arrays.remove(&n.text);
                            self.unfrozen_locals.remove(&n.text);
                            self.frozen_locals.remove(&n.text);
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
                        self.frozen_locals.remove(&place.root.text);
                        self.unfrozen_locals.remove(&place.root.text);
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
                    self.frozen_locals.remove(&place.root.text);
                    self.unfrozen_locals.remove(&place.root.text);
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
                        self.frozen_locals.remove(&place.root.text);
                        self.unfrozen_locals.remove(&place.root.text);
                        if !self.inout.contains(&place.root.text) && !expr_has_inout(key) {
                            writeln!(out, "{indent}v_{} = map_remove_local({root}, {key_s})", place.root.text).unwrap();
                        } else {
                            let store = self.store(place, &format!("map_remove_local({root}, key)"));
                            writeln!(out, "{indent}do local key = {key_s}; {store} end").unwrap();
                        }
                        continue;
                    }
                    let path = paths.luau(&self.expr(key), key.ty.unwrap());
                    self.frozen_locals.remove(&place.root.text);
                    self.unfrozen_locals.remove(&place.root.text);
                    let store = self.store(place, &format!("map_remove({root}, path)"));
                    writeln!(out, "{indent}do local path = {path}; {store} end").unwrap();
                }
                Statement::IndexSet(..) => unreachable!("index writes are lowered during checking"),
                Statement::ArraySet(place, index, value) => {
                    let lift_val = self.is_liftable_value(value, false);
                    let (idx, val_raw, wrapped) = if lift_val {
                        let idx_tmp = self.fresh_tmp();
                        let val_tmp = self.fresh_tmp();
                        let inner_indent = format!("{indent}  ");
                        writeln!(out, "{indent}do").unwrap();
                        let idx_s = self.expr(index);
                        writeln!(out, "{inner_indent}local {idx_tmp} = {idx_s}").unwrap();
                        writeln!(
                            out,
                            "{inner_indent}local {val_tmp}: {}",
                            value.ty.unwrap().annotation(self.applied)
                        )
                        .unwrap();
                        self.emit_value_to(
                            &mut out,
                            &inner_indent,
                            value,
                            stmt_mode,
                            ValueTarget::Assign(&val_tmp),
                        );
                        (idx_tmp, val_tmp, true)
                    } else {
                        let idx_s = self.expr(index);
                        let val_s = self.expr(value);
                        (idx_s, val_s, false)
                    };
                    self.frozen_locals.remove(&place.root.text);
                    let root = self.raw(place);
                    let val = self.encode_array_item(value.ty.unwrap(), val_raw);
                    let w_indent = if wrapped {
                        format!("{indent}  ")
                    } else {
                        indent.to_owned()
                    };
                    if place.fields.is_empty()
                        && !self.inout.contains(&place.root.text)
                        && !expr_has_inout(index)
                        && !expr_has_inout(value)
                    {
                        if self.unfrozen_locals.contains(&place.root.text) {
                            if self.proofs.is_set_in_bounds(s) {
                                writeln!(
                                    out,
                                    "{w_indent}{root}[{} + 1] = {val}",
                                    expr::wrap_term(&idx)
                                )
                                .unwrap();
                            } else if self.release {
                                if !self.is_cheap_pure(value) {
                                    writeln!(
                                        out,
                                        "{w_indent}do local _i = ({idx}) + 1; local _v = {val}; if {root}[_i] == nil then error(\"R0001\", 0) end; {root}[_i] = _v end"
                                    )
                                    .unwrap();
                                } else if !idx.is_empty()
                                    && idx.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                                {
                                    writeln!(
                                        out,
                                        "{w_indent}if {root}[{idx} + 1] == nil then error(\"R0001\", 0) end; {root}[{idx} + 1] = {val}"
                                    )
                                    .unwrap();
                                } else {
                                    writeln!(
                                        out,
                                        "{w_indent}do local _i = ({idx}) + 1; if {root}[_i] == nil then error(\"R0001\", 0) end; {root}[_i] = {val} end"
                                    )
                                    .unwrap();
                                }
                            } else {
                                self.need_arr_set_raw = true;
                                writeln!(out, "{w_indent}arr_set_raw({root}, {idx}, {val})")
                                    .unwrap();
                            }
                        } else {
                            self.need_arr_set_local = true;
                            writeln!(
                                out,
                                "{w_indent}v_{} = arr_set_local({root}, {idx}, {val})",
                                place.root.text
                            )
                            .unwrap();
                        }
                    } else {
                        self.need_arr_set_local = true;
                        let store =
                            self.store(place, &format!("arr_set_local({root}, idx, assigned)"));
                        writeln!(
                            out,
                            "{w_indent}do local idx = {idx}; local assigned = {val}; {store} end"
                        )
                        .unwrap();
                    }
                    if wrapped {
                        writeln!(out, "{indent}end").unwrap();
                    }
                }
                Statement::If(binding, c, a, b) => {
                    self.write_if(
                        &mut out,
                        indent,
                        IfBranch { binding: binding.as_ref(), cond: c, yes: a, no: b },
                        stmt_mode,
                    );
                }
                Statement::Assign(n, e) => {
                    if self.emit_direct_inout_assign(&mut out, indent, n, e) {
                        self.frozen_locals.remove(&n.root.text);
                        continue;
                    }
                    if self.emit_vec3_assign(&mut out, indent, n, e, stmt_mode) {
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
                            let lift_arg = self.is_liftable_value(&args[0], false);
                            let (val_raw, wrapped) = if lift_arg {
                                let tmp = self.fresh_tmp();
                                let inner_indent = format!("{indent}  ");
                                writeln!(out, "{indent}do").unwrap();
                                writeln!(
                                    out,
                                    "{inner_indent}local {tmp}: {}",
                                    args[0].ty.unwrap().annotation(self.applied)
                                )
                                .unwrap();
                                self.emit_value_to(
                                    &mut out,
                                    &inner_indent,
                                    &args[0],
                                    stmt_mode,
                                    ValueTarget::Assign(&tmp),
                                );
                                (tmp, true)
                            } else {
                                (self.expr(&args[0]), false)
                            };
                            self.frozen_locals.remove(&n.root.text);
                            let val = self.encode_array_item(item_ty, val_raw);
                            let root = self.raw(n);
                            let w_indent = if wrapped {
                                format!("{indent}  ")
                            } else {
                                indent.to_owned()
                            };
                            if n.fields.is_empty() && !self.inout.contains(&n.root.text) {
                                if self.unfrozen_locals.contains(&n.root.text) {
                                    writeln!(out, "{w_indent}table.insert({root}, {val})").unwrap();
                                } else {
                                    self.need_arr_push_local = true;
                                    writeln!(out, "{w_indent}v_{} = arr_push_local({root}, {val})", n.root.text).unwrap();
                                }
                            } else {
                                self.need_arr_push_local = true;
                                let store = self.store(n, &format!("arr_push_local({root}, assigned)"));
                                writeln!(out, "{w_indent}do local assigned = {val}; {store} end").unwrap();
                            }
                            if wrapped {
                                writeln!(out, "{indent}end").unwrap();
                            }
                            continue;
                        }
                    }
                    if self.is_liftable_value(e, false) {
                        if n.fields.is_empty()
                            && !self.inout.contains(&n.root.text)
                            && !expr_binds_name(e, &n.root.text)
                        {
                            let dst = format!("v_{}", n.root.text);
                            self.emit_value_to(
                                &mut out,
                                indent,
                                e,
                                stmt_mode,
                                ValueTarget::Assign(&dst),
                            );
                        } else {
                            let tmp = self.fresh_tmp();
                            let inner_indent = format!("{indent}  ");
                            writeln!(out, "{indent}do").unwrap();
                            writeln!(
                                out,
                                "{inner_indent}local {tmp}: {}",
                                e.ty.unwrap().annotation(self.applied)
                            )
                            .unwrap();
                            self.emit_value_to(
                                &mut out,
                                &inner_indent,
                                e,
                                stmt_mode,
                                ValueTarget::Assign(&tmp),
                            );
                            if n.fields.is_empty() && !self.inout.contains(&n.root.text) {
                                writeln!(out, "{inner_indent}v_{} = {tmp}", n.root.text).unwrap();
                            } else {
                                let store = self.store(n, &tmp);
                                writeln!(out, "{inner_indent}{store}").unwrap();
                            }
                            writeln!(out, "{indent}end").unwrap();
                        }
                        self.frozen_locals.remove(&n.root.text);
                        self.unfrozen_locals.remove(&n.root.text);
                        continue;
                    }
                    let inner_pre_indent = format!("{indent}  ");
                    let (pre, rhs) = self.with_vec3_pre(&inner_pre_indent, |this| this.owned_expr(e));
                    let assign_indent = if pre.is_empty() {
                        indent
                    } else {
                        writeln!(out, "{indent}do").unwrap();
                        out.push_str(&pre);
                        inner_pre_indent.as_str()
                    };
                    self.frozen_locals.remove(&n.root.text);
                    if n.fields.is_empty() && !self.inout.contains(&n.root.text) {
                        if matches!(e.kind, ExprKind::Array(_) | ExprKind::ArrayRepeat(..)) {
                            self.unfrozen_locals.insert(n.root.text.clone());
                        } else {
                            self.unfrozen_locals.remove(&n.root.text);
                        }
                        if !self.release
                            || !self.emit_inline_checked_assign(&mut out, assign_indent, &n.root.text, &rhs)
                        {
                            writeln!(out, "{assign_indent}v_{} = {rhs}", n.root.text).unwrap();
                        }
                    } else if n.fields.is_empty() && !expr_has_inout(e) {
                        self.unfrozen_locals.remove(&n.root.text);
                        writeln!(out, "{assign_indent}v_{}.set({rhs})", n.root.text).unwrap();
                    } else {
                        self.unfrozen_locals.remove(&n.root.text);
                        writeln!(
                            out,
                            "{assign_indent}do local assigned = {rhs}; {} end",
                            self.store(n, "assigned")
                        )
                        .unwrap();
                    }
                    if !pre.is_empty() {
                        writeln!(out, "{indent}end").unwrap();
                    }
                }
                Statement::Discard(e) => {
                    self.discard(&mut out, indent, e, stmt_mode);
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
            if let Some(t) = target {
                self.emit_value_to(&mut out, indent, e, mode, t);
            } else {
                match mode {
                    BlockMode::NativeLoop | BlockMode::Discard => {
                        self.discard(&mut out, indent, e, mode);
                    }
                    BlockMode::CaptureRet => {
                        if self.is_liftable_value(e, false) {
                            writeln!(
                                out,
                                "{indent}local __ret: {}",
                                e.ty.unwrap().annotation(self.applied)
                            )
                            .unwrap();
                            self.emit_value_to(
                                &mut out,
                                indent,
                                e,
                                mode,
                                ValueTarget::Assign("__ret"),
                            );
                        } else {
                            writeln!(
                                out,
                                "{indent}local __ret: {} = {}",
                                e.ty.unwrap().annotation(self.applied),
                                self.expr(e)
                            )
                            .unwrap();
                        }
                    }
                    BlockMode::Ordinary | BlockMode::Task => {
                        self.emit_value_to(&mut out, indent, e, mode, ValueTarget::Return);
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
            if kind.is_none() && !tail_returns {
                writeln!(out, "{indent}return true").unwrap();
            }
            match kind { Some(tag) => writeln!(out,"{indent}end, {context}, {tag})"), None => writeln!(out,"{indent}end)") }.unwrap();
        }
        for name in &block_declared {
            self.mutable.remove(name);
            self.mutable_arrays.remove(name);
            self.unfrozen_locals.remove(name);
            self.frozen_locals.remove(name);
        }
        if !deferred_mutated.is_empty() || !deferred_escaped.is_empty() {
            self.frozen_locals.retain(|k| !deferred_mutated.contains(k));
            self.unfrozen_locals
                .retain(|k| !deferred_escaped.contains(k) && !deferred_mutated.contains(k));
        }
        self.vec3_locals = saved_vec3;
        out
    }

    pub(super) fn is_liftable_value(&self, e: &Expr, allow_owners: bool) -> bool {
        match &e.kind {
            ExprKind::Return(_) => self.direct_return,
            ExprKind::If(_, yes, no) => {
                (allow_owners || (!block_has_owners(yes) && !block_has_owners(no)))
                    && (!yes.statements.is_empty()
                        || !no.statements.is_empty()
                        || yes
                            .value
                            .as_deref()
                            .is_some_and(|v| self.is_liftable_value(v, allow_owners))
                        || no
                            .value
                            .as_deref()
                            .is_some_and(|v| self.is_liftable_value(v, allow_owners)))
            }
            ExprKind::IfLet(_, _, yes, no) => {
                allow_owners || (!block_has_owners(yes) && !block_has_owners(no))
            }
            ExprKind::Match(value, arms) => {
                !matches!(value.kind, ExprKind::Engine(engine::Operation::Clone, _))
                    && (allow_owners || arms.iter().all(|a| !block_has_owners(&a.body)))
            }
            ExprKind::Block(b) => {
                (allow_owners || !block_has_owners(b))
                    && (!b.statements.is_empty()
                        || b.value
                            .as_deref()
                            .is_some_and(|v| self.is_liftable_value(v, allow_owners)))
            }
            ExprKind::Construct(Type::Nominal(_), None, _, Some(_)) => true,
            ExprKind::Default(a, b) => {
                let ty = a.ty.unwrap();
                let cheap_b = self.is_cheap_pure(b);
                match &a.kind {
                    ExprKind::ArrayGet(base, index)
                        if !expr_can_fail(base) && !expr_can_fail(index) =>
                    {
                        let sent = array_uses_sentinel(ty, self.applied);
                        if !sent && self.proofs.is_get_in_bounds(a) {
                            return false;
                        }
                        if sent {
                            return true;
                        }
                        if ty == Type::Bool && matches!(b.kind, ExprKind::Bool(_)) {
                            return false;
                        }
                        !cheap_b
                    }
                    ExprKind::MapGet(base, key, _)
                        if is_flat_map_key(key.ty)
                            && !expr_can_fail(base)
                            && !expr_can_fail(key) =>
                    {
                        if ty == Type::Bool && matches!(b.kind, ExprKind::Bool(_)) {
                            return false;
                        }
                        !cheap_b
                    }
                    ExprKind::Primitive(op, args) if !args.iter().any(expr_can_fail) => {
                        if (matches!(op, failure::Primitive::Sqrt)
                            && self.float_proofs.is_non_negative(&args[0]))
                            || (matches!(op, failure::Primitive::DivFloor)
                                && self.proofs.is_div_floor_safe(a))
                            || (matches!(op, failure::Primitive::Mod) && self.proofs.is_mod_safe(a))
                        {
                            return false;
                        }
                        !cheap_b
                    }
                    ExprKind::ExtractOption(base) if !expr_can_fail(base) => {
                        let Type::Applied(id) = base.ty.unwrap() else {
                            unreachable!()
                        };
                        let boxed = self.applied[id].boxed(self.applied);
                        if !boxed && ty == Type::Bool && matches!(b.kind, ExprKind::Bool(_)) {
                            return false;
                        }
                        boxed || !cheap_b || ty == Type::Bool
                    }
                    _ => true,
                }
            }
            ExprKind::Call(cname, cargs) => {
                !(self.checked_caller && self.checked_returns.contains(&cname.text))
                    && self.direct_inout_fns.contains_key(&cname.text)
                    && !(self.dual_inout_fns.contains(&cname.text)
                        && cargs.iter().any(|a| {
                            matches!(&a.kind, ExprKind::Inout(p) if self.inout.contains(&p.root.text))
                        }))
            }
            _ => false,
        }
    }

    fn emit_leaf_to(
        &mut self,
        out: &mut String,
        indent: &str,
        val: &str,
        target: ValueTarget<'_>,
    ) {
        match target {
            ValueTarget::Return => {
                if self.return_vec3 {
                    writeln!(
                        out,
                        "{indent}do local _rv = {val}; return _rv[1], _rv[2], _rv[3] end"
                    )
                    .unwrap();
                } else {
                    writeln!(out, "{indent}return {val}").unwrap();
                }
            }
            ValueTarget::Assign(dst) => {
                if !self.release || !self.emit_inline_checked_lhs(out, indent, dst, val) {
                    writeln!(out, "{indent}{dst} = {val}").unwrap();
                }
            }
        }
    }

    pub(super) fn emit_value_to(
        &mut self,
        out: &mut String,
        indent: &str,
        e: &Expr,
        mode: BlockMode,
        target: ValueTarget<'_>,
    ) {
        let allow_owners = matches!(target, ValueTarget::Return);
        if self.direct_return {
            if let ExprKind::Return(arg) = &e.kind {
                self.emit_direct_return(out, indent, arg.as_deref());
                return;
            }
        }
        if mode == BlockMode::NativeLoop {
            if let ExprKind::LoopExit(stop) = &e.kind {
                let keyword = if *stop { "break" } else { "continue" };
                writeln!(out, "{indent}do {keyword} end").unwrap();
                return;
            }
        }
        if !self.is_liftable_value(e, allow_owners) {
            if self.return_vec3 && matches!(target, ValueTarget::Return) {
                self.emit_vec3_return(out, indent, e, false);
                return;
            }
            let (pre, val) = self.with_vec3_pre(indent, |this| this.expr(e));
            if pre.is_empty() {
                self.emit_leaf_to(out, indent, &val, target);
            } else {
                writeln!(out, "{indent}do").unwrap();
                for line in pre.lines() {
                    writeln!(out, "  {line}").unwrap();
                }
                self.emit_leaf_to(out, &format!("{indent}  "), &val, target);
                writeln!(out, "{indent}end").unwrap();
            }
            return;
        }
        let inner = format!("{indent}  ");
        match &e.kind {
            ExprKind::If(c, yes, no) => {
                let cond_s = self.expr(c);
                let before_u = self.unfrozen_locals.clone();
                let before_f = self.frozen_locals.clone();
                writeln!(out, "{indent}if {cond_s} then").unwrap();
                out.push_str(&self.scoped_block_to(yes, &inner, mode, Some(target)));
                let after_u = std::mem::replace(&mut self.unfrozen_locals, before_u);
                let after_f = std::mem::replace(&mut self.frozen_locals, before_f);
                writeln!(out, "{indent}else").unwrap();
                out.push_str(&self.scoped_block_to(no, &inner, mode, Some(target)));
                self.unfrozen_locals.retain(|k| after_u.contains(k));
                self.frozen_locals.retain(|k| after_f.contains(k));
                writeln!(out, "{indent}end").unwrap();
            }
            ExprKind::IfLet(n, init, yes, no) => {
                self.need_attempt = true;
                writeln!(out, "{indent}do").unwrap();
                let saved_direct = std::mem::replace(&mut self.direct_return, false);
                let saved_io_ret = self.direct_inout_ret.take();
                let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
                let saved_pre = self.vec3_pre.take();
                let before_init_u = self.unfrozen_locals.clone();
                let before_init_f = self.frozen_locals.clone();
                let init_s = self.expr(init);
                self.unfrozen_locals.retain(|k| before_init_u.contains(k));
                self.frozen_locals.retain(|k| before_init_f.contains(k));
                self.vec3_pre = saved_pre;
                self.return_vec3 = saved_ret_v3;
                self.direct_return = saved_direct;
                self.direct_inout_ret = saved_io_ret;
                writeln!(
                    out,
                    "{inner}local ok, value = attempt(function() return {init_s} end)"
                )
                .unwrap();
                let before_u = self.unfrozen_locals.clone();
                let before_f = self.frozen_locals.clone();
                let before_vec3 = self.vec3_locals.clone();
                let branch_indent = format!("{inner}  ");
                writeln!(out, "{inner}if ok then").unwrap();
                self.vec3_locals.remove(&n.text);
                writeln!(
                    out,
                    "{branch_indent}local v_{} = value :: {}",
                    n.text,
                    init.ty.unwrap().annotation(self.applied)
                )
                .unwrap();
                out.push_str(&self.scoped_block_to(yes, &branch_indent, mode, Some(target)));
                self.vec3_locals = before_vec3;
                let after_u = std::mem::replace(&mut self.unfrozen_locals, before_u);
                let after_f = std::mem::replace(&mut self.frozen_locals, before_f);
                writeln!(out, "{inner}else").unwrap();
                out.push_str(&self.scoped_block_to(no, &branch_indent, mode, Some(target)));
                self.unfrozen_locals.retain(|k| after_u.contains(k));
                self.frozen_locals.retain(|k| after_f.contains(k));
                writeln!(out, "{inner}end").unwrap();
                writeln!(out, "{indent}end").unwrap();
            }
            ExprKind::Match(value, arms) => {
                let shape = Applied::of(value.ty.unwrap(), self.applied);
                let option = matches!(shape, Some(Applied::Option(_)));
                let branch_indent = format!("{inner}  ");
                let subj = self.fresh_tmp();
                writeln!(out, "{indent}do").unwrap();
                if self.is_liftable_value(value, false) {
                    writeln!(
                        out,
                        "{inner}local {subj}: {}",
                        value.ty.unwrap().annotation(self.applied)
                    )
                    .unwrap();
                    let scrut_mode = if mode == BlockMode::NativeLoop {
                        BlockMode::NativeLoop
                    } else {
                        BlockMode::Discard
                    };
                    self.emit_value_to(
                        out,
                        &inner,
                        value,
                        scrut_mode,
                        ValueTarget::Assign(&subj),
                    );
                } else {
                    let val_s = self.expr(value);
                    writeln!(out, "{inner}local {subj} = {val_s}").unwrap();
                }
                let before_u = self.unfrozen_locals.clone();
                let mut surviving_u = before_u.clone();
                let before_f = self.frozen_locals.clone();
                let mut surviving_f = before_f.clone();
                for (i, a) in arms.iter().enumerate() {
                    self.unfrozen_locals.clone_from(&before_u);
                    self.frozen_locals.clone_from(&before_f);
                    if a.variant.text == "_" {
                        if i == 0 {
                            writeln!(out, "{inner}if true then").unwrap();
                        } else {
                            writeln!(out, "{inner}else").unwrap();
                        }
                    } else {
                        let condition = match (option, a.variant.text.as_str()) {
                            (true, "Some") => format!("{subj} ~= nil"),
                            (true, _) => format!("{subj} == nil"),
                            _ => format!("{subj}.tag == '{}'", a.variant.text),
                        };
                        writeln!(
                            out,
                            "{inner}{} {condition} then",
                            if i == 0 { "if" } else { "elseif" }
                        )
                        .unwrap();
                    }
                    let before_vec3 = self.vec3_locals.clone();
                    for (bi, n) in a.bindings.iter().enumerate() {
                        if n.text == "_" {
                            continue;
                        }
                        self.vec3_locals.remove(&n.text);
                        let payload =
                            if matches!(shape, Some(Applied::Admission(_) | Applied::Outcome(_))) {
                                match a.variant.text.as_str() {
                                    "Done" => format!("{subj}.value"),
                                    "Panicked" => format!("{subj}.panic"),
                                    "Ok" => format!("{subj}.completion"),
                                    "Err" => format!("{subj}.work"),
                                    _ => unreachable!(),
                                }
                            } else if option && !shape.as_ref().unwrap().boxed(self.applied) {
                                subj.clone()
                            } else {
                                format!("{subj}.p_{bi}")
                            };
                        writeln!(out, "{branch_indent}local v_{} = {payload}", n.text).unwrap();
                    }
                    out.push_str(&self.scoped_block_to(&a.body, &branch_indent, mode, Some(target)));
                    self.vec3_locals = before_vec3;
                    surviving_u.retain(|k| self.unfrozen_locals.contains(k));
                    surviving_f.retain(|k| self.frozen_locals.contains(k));
                }
                self.unfrozen_locals = surviving_u;
                self.frozen_locals = surviving_f;
                if !arms.last().is_some_and(|a| a.variant.text == "_") {
                    writeln!(out, "{inner}else").unwrap();
                    writeln!(out, "{branch_indent}error('invalid variant')").unwrap();
                }
                writeln!(out, "{inner}end").unwrap();
                writeln!(out, "{indent}end").unwrap();
            }
            ExprKind::Block(b) => {
                writeln!(out, "{indent}do").unwrap();
                out.push_str(&self.scoped_block_to(b, &inner, mode, Some(target)));
                writeln!(out, "{indent}end").unwrap();
            }
            ExprKind::Construct(Type::Nominal(id), None, args, Some(base)) => {
                self.copies.push(format!(
                    "{}: record update clones base",
                    self.location(e.span.start)
                ));
                writeln!(out, "{indent}do").unwrap();
                for (i, (_, arg)) in args.iter().enumerate() {
                    let arg_s = self.expr(arg);
                    writeln!(out, "{inner}local _e{i} = {arg_s}").unwrap();
                }
                let base_s = self.expr(base);
                writeln!(out, "{inner}local _v = table.clone({base_s})").unwrap();
                for (i, (field, _)) in args.iter().enumerate() {
                    let name = &field.as_ref().unwrap().text;
                    writeln!(out, "{inner}_v.f_{name} = _e{i}").unwrap();
                }
                let finish = if self.needs_seal(Type::Nominal(*id)) {
                    format!("seal({id}, _v)")
                } else {
                    "_v".into()
                };
                self.emit_leaf_to(out, &inner, &finish, target);
                writeln!(out, "{indent}end").unwrap();
            }
            ExprKind::Default(a, b) => {
                let ty = a.ty.unwrap();
                let ann = ty.annotation(self.applied);
                let branch_indent = format!("{inner}  ");
                let emit_fb = |this: &mut Self, out: &mut String| {
                    let saved_u = this.unfrozen_locals.clone();
                    let saved_f = this.frozen_locals.clone();
                    this.emit_value_to(out, &branch_indent, b, mode, target);
                    this.unfrozen_locals.retain(|k| saved_u.contains(k));
                    this.frozen_locals.retain(|k| saved_f.contains(k));
                };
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
                        let sent = array_uses_sentinel(ty, self.applied);
                        writeln!(out, "{indent}do").unwrap();
                        if sent {
                            self.need_arr_dec = true;
                            let ta = self.fresh_tmp();
                            let ti = self.fresh_tmp();
                            writeln!(out, "{inner}local {ta}, {ti} = {base_s}, {idx_s}").unwrap();
                            writeln!(out, "{inner}if {ti} >= 0 and {ti} < #{ta} then").unwrap();
                            self.emit_leaf_to(
                                out,
                                &branch_indent,
                                &format!("arr_dec({ta}[{ti} + 1])"),
                                target,
                            );
                            writeln!(out, "{inner}else").unwrap();
                            emit_fb(self, out);
                            writeln!(out, "{inner}end").unwrap();
                        } else {
                            let tv = self.fresh_tmp();
                            let access = format!(
                                "{}[{} + 1]",
                                expr::wrap_base(&base_s),
                                expr::wrap_term(&idx_s)
                            );
                            writeln!(out, "{inner}local {tv} = {access}").unwrap();
                            writeln!(out, "{inner}if {tv} ~= nil then").unwrap();
                            self.emit_leaf_to(out, &branch_indent, &tv, target);
                            writeln!(out, "{inner}else").unwrap();
                            emit_fb(self, out);
                            writeln!(out, "{inner}end").unwrap();
                        }
                        writeln!(out, "{indent}end").unwrap();
                        return;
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
                        let access = format!("{}[{key_s}]", expr::wrap_base(&base_s));
                        let is_opt =
                            matches!(Applied::of(ty, self.applied), Some(Applied::Option(_)));
                        let tv = self.fresh_tmp();
                        writeln!(out, "{indent}do").unwrap();
                        writeln!(out, "{inner}local {tv} = {access}").unwrap();
                        writeln!(out, "{inner}if {tv} == nil then").unwrap();
                        emit_fb(self, out);
                        if is_opt {
                            writeln!(out, "{inner}elseif {tv} == present_none then").unwrap();
                            self.emit_leaf_to(out, &branch_indent, "nil :: any", target);
                        }
                        writeln!(out, "{inner}else").unwrap();
                        self.emit_leaf_to(out, &branch_indent, &format!("({tv} :: {ann})"), target);
                        writeln!(out, "{inner}end").unwrap();
                        writeln!(out, "{indent}end").unwrap();
                        return;
                    }
                    ExprKind::Primitive(op, args) if !args.iter().any(expr_can_fail) => {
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
                        let tv = self.fresh_tmp();
                        writeln!(out, "{indent}do").unwrap();
                        writeln!(out, "{inner}local {tv} = {call}").unwrap();
                        writeln!(out, "{inner}if {tv} ~= nil then").unwrap();
                        self.emit_leaf_to(out, &branch_indent, &tv, target);
                        writeln!(out, "{inner}else").unwrap();
                        emit_fb(self, out);
                        writeln!(out, "{inner}end").unwrap();
                        writeln!(out, "{indent}end").unwrap();
                        return;
                    }
                    ExprKind::ExtractOption(base) if !expr_can_fail(base) => {
                        let Type::Applied(id) = base.ty.unwrap() else {
                            unreachable!()
                        };
                        let boxed = self.applied[id].boxed(self.applied);
                        let base_s = self.expr(base);
                        let tv = self.fresh_tmp();
                        let unwrap = if boxed {
                            format!("{tv}.p_0")
                        } else {
                            tv.clone()
                        };
                        writeln!(out, "{indent}do").unwrap();
                        writeln!(out, "{inner}local {tv} = {base_s}").unwrap();
                        writeln!(out, "{inner}if {tv} ~= nil then").unwrap();
                        self.emit_leaf_to(out, &branch_indent, &unwrap, target);
                        writeln!(out, "{inner}else").unwrap();
                        emit_fb(self, out);
                        writeln!(out, "{inner}end").unwrap();
                        writeln!(out, "{indent}end").unwrap();
                        return;
                    }
                    _ => {}
                }
                self.need_attempt = true;
                writeln!(out, "{indent}do").unwrap();
                let saved_direct = std::mem::replace(&mut self.direct_return, false);
                let saved_io_ret = self.direct_inout_ret.take();
                let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
                let saved_pre = self.vec3_pre.take();
                let saved_u = self.unfrozen_locals.clone();
                let saved_f = self.frozen_locals.clone();
                let a_s = self.expr(a);
                self.unfrozen_locals.retain(|k| saved_u.contains(k));
                self.frozen_locals.retain(|k| saved_f.contains(k));
                self.vec3_pre = saved_pre;
                self.return_vec3 = saved_ret_v3;
                self.direct_return = saved_direct;
                self.direct_inout_ret = saved_io_ret;
                writeln!(
                    out,
                    "{inner}local ok, value = attempt(function() return {a_s} end)"
                )
                .unwrap();
                writeln!(out, "{inner}if ok then").unwrap();
                self.emit_leaf_to(out, &branch_indent, &format!("(value :: {ann})"), target);
                writeln!(out, "{inner}else").unwrap();
                emit_fb(self, out);
                writeln!(out, "{inner}end").unwrap();
                writeln!(out, "{indent}end").unwrap();
            }
            ExprKind::Call(cname, cargs) => {
                if let Some(PreparedDirectInout { callee, returns_unit, pre, arg_vals, io_places }) =
                    self.prepare_direct_inout(&inner, cname, cargs)
                {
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
                    writeln!(out, "{indent}do").unwrap();
                    out.push_str(&pre);
                    writeln!(
                        out,
                        "{inner}local {} = {callee}({})",
                        tmps.join(", "),
                        arg_vals.join(", ")
                    )
                    .unwrap();
                    if !stores.is_empty() {
                        writeln!(out, "{inner}{}", stores.join("; ")).unwrap();
                    }
                    self.emit_leaf_to(out, &inner, ret, target);
                    writeln!(out, "{indent}end").unwrap();
                } else {
                    let (pre, val) = self.with_vec3_pre(indent, |this| this.expr(e));
                    if pre.is_empty() {
                        self.emit_leaf_to(out, indent, &val, target);
                    } else {
                        writeln!(out, "{indent}do").unwrap();
                        for line in pre.lines() {
                            writeln!(out, "  {line}").unwrap();
                        }
                        self.emit_leaf_to(out, &format!("{indent}  "), &val, target);
                        writeln!(out, "{indent}end").unwrap();
                    }
                }
            }
            _ => {
                let val = self.expr(e);
                self.emit_leaf_to(out, indent, &val, target);
            }
        }
    }

    pub(super) fn emit_direct_return(&mut self, out: &mut String, indent: &str, arg: Option<&Expr>) {
        if self.return_vec3 {
            if let Some(a) = arg {
                self.emit_vec3_return(out, indent, a, true);
                return;
            }
        }
        if let Some((returns_unit, ios)) = self.direct_inout_ret.clone() {
            let (pre, mut vals) = self.with_vec3_pre(indent, |this| {
                let mut vals = Vec::new();
                if !returns_unit {
                    vals.push(match arg {
                        Some(a) => this.expr(a),
                        None => "true".into(),
                    });
                }
                vals
            });
            for io in ios {
                vals.push(format!("v_{io}"));
            }
            if pre.is_empty() {
                writeln!(out, "{indent}do return {} end", vals.join(", ")).unwrap();
            } else {
                writeln!(out, "{indent}do").unwrap();
                for line in pre.lines() {
                    writeln!(out, "  {line}").unwrap();
                }
                writeln!(out, "{indent}  return {}", vals.join(", ")).unwrap();
                writeln!(out, "{indent}end").unwrap();
            }
        } else {
            let (pre, val) = self.with_vec3_pre(indent, |this| match arg {
                Some(a) => this.expr(a),
                None => "true".into(),
            });
            if pre.is_empty() {
                writeln!(out, "{indent}do return {val} end").unwrap();
            } else {
                writeln!(out, "{indent}do").unwrap();
                for line in pre.lines() {
                    writeln!(out, "  {line}").unwrap();
                }
                writeln!(out, "{indent}  return {val}").unwrap();
                writeln!(out, "{indent}end").unwrap();
            }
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
            if let ExprKind::LoopExit(stop) = &e.kind {
                let keyword = if *stop { "break" } else { "continue" };
                writeln!(out, "{indent}do {keyword} end").unwrap();
                return;
            }
        }
        match &e.kind {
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
            ExprKind::Block(b) => {
                let inner_mode = if mode == BlockMode::NativeLoop {
                    BlockMode::NativeLoop
                } else {
                    BlockMode::Discard
                };
                writeln!(out, "{indent}do").unwrap();
                out.push_str(&self.scoped_block(b, &format!("{indent}  "), inner_mode));
                writeln!(out, "{indent}end").unwrap();
                return;
            }
            _ => {}
        }
        if self.emit_direct_inout_discard(out, indent, e) {
            return;
        }
        if let ExprKind::Match(value, arms) = &e.kind {
            if !matches!(value.kind, ExprKind::Engine(engine::Operation::Clone, _))
                && (mode != BlockMode::NativeLoop
                    || arms.iter().all(|a| iteration::plain_block(&a.body, true)))
            {
                self.write_match(out, indent, value, arms, mode);
                return;
            }
        }
        let inner_pre = format!("{indent}  ");
        let (pre, val) = self.with_vec3_pre(&inner_pre, |this| this.expr(e));
        if pre.is_empty() {
            writeln!(out, "{indent}do local _ = {val} end").unwrap();
        } else {
            writeln!(out, "{indent}do\n{pre}{inner_pre}local _ = {val}\n{indent}end").unwrap();
        }
    }

    pub(super) fn write_match(&mut self, out: &mut String, indent: &str, value: &Expr, arms: &[Arm], mode: BlockMode) {
        let arm_mode = if mode == BlockMode::NativeLoop {
            BlockMode::NativeLoop
        } else {
            BlockMode::Discard
        };
        let shape = Applied::of(value.ty.unwrap(), self.applied);
        let option = matches!(shape, Some(Applied::Option(_)));
        let subj = self.fresh_tmp();
        writeln!(out, "{indent}do").unwrap();
        if self.is_liftable_value(value, false) {
            let inner = format!("{indent}    ");
            writeln!(
                out,
                "{inner}local {subj}: {}",
                value.ty.unwrap().annotation(self.applied)
            )
            .unwrap();
            self.emit_value_to(out, &inner, value, arm_mode, ValueTarget::Assign(&subj));
        } else {
            writeln!(out, "{indent}    local {subj} = {}", self.expr(value)).unwrap();
        }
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
                    (true, "Some") => format!("{subj} ~= nil"),
                    (true, _) => format!("{subj} == nil"),
                    _ => format!("{subj}.tag == '{}'", a.variant.text),
                };
                writeln!(
                    out,
                    "{indent}    {} {condition} then",
                    if i == 0 { "if" } else { "elseif" }
                )
                .unwrap();
            }
            let before_vec3 = self.vec3_locals.clone();
            for (bi, n) in a.bindings.iter().enumerate() {
                if n.text == "_" {
                    continue;
                }
                self.vec3_locals.remove(&n.text);
                let payload = if matches!(shape, Some(Applied::Admission(_) | Applied::Outcome(_))) {
                    match a.variant.text.as_str() {
                        "Done" => format!("{subj}.value"),
                        "Panicked" => format!("{subj}.panic"),
                        "Ok" => format!("{subj}.completion"),
                        "Err" => format!("{subj}.work"),
                        _ => unreachable!(),
                    }
                } else if option && !shape.as_ref().unwrap().boxed(self.applied) {
                    subj.clone()
                } else {
                    format!("{subj}.p_{bi}")
                };
                writeln!(out, "{indent}  local v_{} = {payload}", n.text).unwrap();
            }
            out.push_str(&self.scoped_block(&a.body, &format!("{indent}  "), arm_mode));
            self.vec3_locals = before_vec3;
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
            BlockMode::Discard
        };
        let empty_else = b.statements.is_empty() && b.value.is_none();
        if let Some(n) = binding {
            self.need_attempt = true;
            let before_c_u = self.unfrozen_locals.clone();
            let before_c_f = self.frozen_locals.clone();
            let c_emitted = self.expr(c);
            self.unfrozen_locals.retain(|k| before_c_u.contains(k));
            self.frozen_locals.retain(|k| before_c_f.contains(k));
            writeln!(out, "{indent}do").unwrap();
            writeln!(
                out,
                "{indent}  local ok, value = attempt(function() return {c_emitted} end)",
            )
            .unwrap();
            let before = self.unfrozen_locals.clone();
            let before_frozen = self.frozen_locals.clone();
            let before_vec3 = self.vec3_locals.clone();
            writeln!(out, "{indent}  if ok then").unwrap();
            self.vec3_locals.remove(&n.text);
            writeln!(
                out,
                "{indent}    local v_{} = value :: {}",
                n.text,
                c.ty.unwrap().annotation(self.applied)
            )
            .unwrap();
            out.push_str(&self.scoped_block(a, &format!("{indent}    "), branch_mode));
            self.vec3_locals = before_vec3;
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
            let inner_indent = format!("{indent}  ");
            let (pre, condition) = self.with_vec3_pre(&inner_indent, |this| this.expr(c));
            let if_indent = if pre.is_empty() {
                indent
            } else {
                writeln!(out, "{indent}do").unwrap();
                out.push_str(&pre);
                inner_indent.as_str()
            };
            let before = self.unfrozen_locals.clone();
            let before_frozen = self.frozen_locals.clone();
            writeln!(out, "{if_indent}if {condition} then").unwrap();
            out.push_str(&self.scoped_block(a, &format!("{if_indent}  "), branch_mode));
            let after_a = std::mem::replace(&mut self.unfrozen_locals, before);
            let after_fa = std::mem::replace(&mut self.frozen_locals, before_frozen);
            if !empty_else {
                writeln!(out, "{if_indent}else").unwrap();
                out.push_str(&self.scoped_block(b, &format!("{if_indent}  "), branch_mode));
            }
            self.unfrozen_locals.retain(|k| after_a.contains(k));
            self.frozen_locals.retain(|k| after_fa.contains(k));
            writeln!(out, "{if_indent}end").unwrap();
            if !pre.is_empty() {
                writeln!(out, "{indent}end").unwrap();
            }
        }
    }

    pub(super) fn iteration(&mut self, body: &Block, indent: &str) -> String {
        let before_unfrozen = self.unfrozen_locals.clone();
        let before_frozen = self.frozen_locals.clone();
        let parent = self.finite_loop.replace(false);
        let mode = if iteration::plain_body(body) {
            BlockMode::NativeLoop
        } else {
            BlockMode::Ordinary
        };
        let code = self.scoped_block(body, &format!("{indent}  "), mode);
        self.unfrozen_locals.retain(|k| before_unfrozen.contains(k));
        self.frozen_locals.retain(|k| before_frozen.contains(k));
        let exits = std::mem::replace(&mut self.finite_loop, parent) == Some(true);
        if exits {
            self.loop_runtime = true;
            format!("{indent}  if finite_iteration(function()\n{code}{indent}  end) then break end\n{indent}end\n")
        } else {
            format!("{code}{indent}end\n")
        }
    }

    pub(super) fn branch(&mut self, b: &Block) -> String {
        let Some(tail) = b.value.as_ref() else {
            let saved_direct = std::mem::replace(&mut self.direct_return, false);
            let saved_io_ret = self.direct_inout_ret.take();
            let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
            let saved_pre = self.vec3_pre.take();
            let body = self.scoped_block(b, "    ", BlockMode::Discard);
            self.vec3_pre = saved_pre;
            self.return_vec3 = saved_ret_v3;
            self.direct_return = saved_direct;
            self.direct_inout_ret = saved_io_ret;
            return format!("(function(): any\n{body}end)()");
        };
        if b.statements.is_empty() {
            let saved_pre = self.vec3_pre.take();
            let out = self.expr(tail);
            self.vec3_pre = saved_pre;
            return out;
        }
        let saved_direct = std::mem::replace(&mut self.direct_return, false);
        let saved_io_ret = self.direct_inout_ret.take();
        let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
        let saved_pre = self.vec3_pre.take();
        let body = self.block(b, "    ");
        self.vec3_pre = saved_pre;
        self.return_vec3 = saved_ret_v3;
        self.direct_return = saved_direct;
        self.direct_inout_ret = saved_io_ret;
        format!(
            "(function(): {}\n{body}end)()",
            tail.ty.unwrap().annotation(self.applied),
        )
    }
    pub(super) fn owned_expr(&mut self, e: &Expr) -> String {
        if let ExprKind::Construct(Type::Nominal(id), None, fields, None) = &e.kind {
            let fields = fields
                .iter()
                .map(|(f, v)| format!("f_{} = {}", f.as_ref().unwrap().text, self.owned_expr(v)))
                .collect::<Vec<_>>()
                .join(", ");
            if self.needs_seal(Type::Nominal(*id)) {
                self.mutation_runtime = true;
                return format!("owned({id}, {{{fields}}})");
            }
            return format!("{{{fields}}}");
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
            let val_s = self.expr(val);
            let count_s = self.expr(count);
            let val_enc = self.encode_array_item(item_ty, val_s);
            let ann = e.ty.unwrap().annotation(self.applied);
            if !self.is_cheap_pure(val) || !self.is_cheap_pure(count) {
                return format!(
                    "((function() local _v = {val_enc}; return table.create(math.max(0, {count_s}), _v) end)() :: {ann})"
                );
            }
            return format!("(table.create(math.max(0, {count_s}), {val_enc}) :: {ann})");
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
        self.emit_inline_checked_lhs(out, indent, &format!("v_{name}"), rhs)
    }

    #[inline(never)]
    fn emit_inline_checked_lhs(
        &mut self,
        out: &mut String,
        indent: &str,
        lhs: &str,
        rhs: &str,
    ) -> bool {
        if expr::is_single_call_or_grouped(rhs, "chk_f") {
            let inner = &rhs[6..rhs.len() - 1];
            writeln!(
                out,
                "{indent}do local _v = {inner}; if _v - _v ~= 0 then error(\"R0001\", 0) end; {lhs} = _v end"
            )
            .unwrap();
            return true;
        }
        if expr::is_single_call_or_grouped(rhs, "chk_i") {
            let inner = &rhs[6..rhs.len() - 1];
            self.helpers.insert("MAX_INT".into());
            writeln!(
                out,
                "{indent}do local _v = ({inner}) + 0; if _v < -MAX_INT or _v > MAX_INT then error(\"R0001\", 0) end; {lhs} = _v end"
            )
            .unwrap();
            return true;
        }
        false
    }

    #[inline(never)]
    fn emit_direct_inout_discard(&mut self, out: &mut String, indent: &str, e: &Expr) -> bool {
        let inner_call = match &e.kind {
            ExprKind::Call(cname, cargs) => Some((cname, cargs)),
            ExprKind::NumericUnary(
                numeric::Unary::U32ToInt | numeric::Unary::I32ToInt | numeric::Unary::ToNumber,
                inner,
            ) => match &inner.kind {
                ExprKind::Call(cname, cargs) => Some((cname, cargs)),
                _ => None,
            },
            _ => None,
        };
        let Some((cname, cargs)) = inner_call else {
            return false;
        };
        let Some(PreparedDirectInout { callee, returns_unit, pre, arg_vals, io_places }) =
            self.prepare_direct_inout(indent, cname, cargs)
        else {
            return false;
        };
        let all_simple = io_places
            .iter()
            .all(|p| p.fields.is_empty() && !self.inout.contains(&p.root.text));
        if pre.is_empty() {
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
        } else {
            writeln!(out, "{indent}do").unwrap();
            for line in pre.lines() {
                writeln!(out, "  {line}").unwrap();
            }
            if returns_unit && all_simple {
                let lhs = io_places
                    .iter()
                    .map(|p| format!("v_{}", p.root.text))
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(out, "{indent}  {lhs} = {callee}({})", arg_vals.join(", ")).unwrap();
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
                    "{indent}  local {} = {callee}({}); {}",
                    tmps.join(", "),
                    arg_vals.join(", "),
                    stores.join("; ")
                )
                .unwrap();
            }
            writeln!(out, "{indent}end").unwrap();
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
        let inner = format!("{indent}  ");
        let Some(PreparedDirectInout { callee, returns_unit, pre, arg_vals, io_places }) =
            self.prepare_direct_inout(&inner, cname, cargs)
        else {
            return false;
        };
        let all_simple = io_places
            .iter()
            .all(|p| p.fields.is_empty() && !self.inout.contains(&p.root.text));
        writeln!(out, "{indent}do").unwrap();
        out.push_str(&pre);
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
        let PreparedDirectInout { callee, returns_unit, pre, arg_vals, io_places } =
            self.prepare_direct_inout(" ", n, args)?;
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
        let pre_inline = if pre.is_empty() {
            String::new()
        } else {
            format!("\n{pre} ")
        };
        Some(format!(
            "(function(): {ann}{pre_inline} local {} = {callee}({}); {}; return {ret} end)()",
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
        let inner_call = match &e.kind {
            ExprKind::Call(cname, cargs) => Some((cname, cargs)),
            ExprKind::NumericUnary(
                numeric::Unary::U32ToInt | numeric::Unary::I32ToInt | numeric::Unary::ToNumber,
                inner,
            ) => match &inner.kind {
                ExprKind::Call(cname, cargs) => Some((cname, cargs)),
                _ => None,
            },
            _ => None,
        };
        let Some((cname, cargs)) = inner_call else {
            return false;
        };
        let Some(PreparedDirectInout { callee, returns_unit, pre, arg_vals, io_places }) =
            self.prepare_direct_inout(indent, cname, cargs)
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
        self.vec3_locals.remove(&n.text);
        self.unfrozen_locals.remove(&n.text);
        self.frozen_locals.remove(&n.text);
        let ann = e.ty.unwrap().annotation(self.applied);
        let all_simple = io_places.iter().all(|p| {
            p.fields.is_empty() && !self.inout.contains(&p.root.text) && p.root.text != n.text
        });
        if pre.is_empty() {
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
        } else {
            writeln!(out, "{indent}local v_{}: {ann}", n.text).unwrap();
            writeln!(out, "{indent}do").unwrap();
            for line in pre.lines() {
                writeln!(out, "  {line}").unwrap();
            }
            if !returns_unit && all_simple {
                let io_lhs = io_places
                    .iter()
                    .map(|p| format!("v_{}", p.root.text))
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(
                    out,
                    "{indent}  v_{}, {io_lhs} = {callee}({})",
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
                    "{indent}  local {} = {callee}({}); {}; v_{} = true",
                    tmps.join(", "),
                    arg_vals.join(", "),
                    stores.join("; "),
                    n.text
                )
                .unwrap();
            } else {
                let mut tmps = vec!["_r".to_owned()];
                tmps.extend((0..io_places.len()).map(|i| format!("_io_{i}")));
                let stores: Vec<_> = io_places
                    .iter()
                    .enumerate()
                    .map(|(i, p)| self.store(p, &format!("_io_{i}")))
                    .collect();
                writeln!(
                    out,
                    "{indent}  local {} = {callee}({}); {}; v_{} = _r",
                    tmps.join(", "),
                    arg_vals.join(", "),
                    stores.join("; "),
                    n.text
                )
                .unwrap();
            }
            writeln!(out, "{indent}end").unwrap();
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
        let inner_call = match &e.kind {
            ExprKind::Call(cname, cargs) => Some((cname, cargs)),
            ExprKind::NumericUnary(
                numeric::Unary::U32ToInt | numeric::Unary::I32ToInt | numeric::Unary::ToNumber,
                inner,
            ) => match &inner.kind {
                ExprKind::Call(cname, cargs) => Some((cname, cargs)),
                _ => None,
            },
            _ => None,
        };
        let Some((cname, cargs)) = inner_call else {
            return false;
        };
        let Some(PreparedDirectInout { callee, returns_unit, pre, arg_vals, io_places }) =
            self.prepare_direct_inout(indent, cname, cargs)
        else {
            return false;
        };
        self.unfrozen_locals.remove(&n.root.text);
        let vec3_dst = if n.fields.is_empty() {
            self.vec3_locals.get(&n.root.text).cloned()
        } else {
            None
        };
        let dst_simple =
            n.fields.is_empty() && !self.inout.contains(&n.root.text) && vec3_dst.is_none();
        let all_simple = dst_simple
            && io_places.iter().all(|p| {
                p.fields.is_empty()
                    && !self.inout.contains(&p.root.text)
                    && p.root.text != n.root.text
            });
        if pre.is_empty() {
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
                if let Some([bx, by, bz]) = vec3_dst {
                    stores.push(format!("{bx}, {by}, {bz} = _r[1], _r[2], _r[3]"));
                } else {
                    stores.push(self.store(n, if returns_unit { "true" } else { "_r" }));
                }
                writeln!(
                    out,
                    "{indent}do local {} = {callee}({}); {} end",
                    tmps.join(", "),
                    arg_vals.join(", "),
                    stores.join("; ")
                )
                .unwrap();
            }
        } else {
            writeln!(out, "{indent}do").unwrap();
            for line in pre.lines() {
                writeln!(out, "  {line}").unwrap();
            }
            if !returns_unit && all_simple {
                let io_lhs = io_places
                    .iter()
                    .map(|p| format!("v_{}", p.root.text))
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(
                    out,
                    "{indent}  v_{}, {io_lhs} = {callee}({})",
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
                if let Some([bx, by, bz]) = vec3_dst {
                    stores.push(format!("{bx}, {by}, {bz} = _r[1], _r[2], _r[3]"));
                } else {
                    stores.push(self.store(n, if returns_unit { "true" } else { "_r" }));
                }
                writeln!(
                    out,
                    "{indent}  local {} = {callee}({}); {}",
                    tmps.join(", "),
                    arg_vals.join(", "),
                    stores.join("; ")
                )
                .unwrap();
            }
            writeln!(out, "{indent}end").unwrap();
        }
        true
    }

    pub(super) fn prepare_direct_inout<'b>(
        &mut self,
        indent: &str,
        name: &Name,
        args: &'b [Expr],
    ) -> Option<PreparedDirectInout<'b>> {
        if self.checked_caller && self.checked_returns.contains(&name.text) {
            return None;
        }
        let (returns_unit, inout_flags) = self.direct_inout_fns.get(&name.text)?.clone();
        if self.dual_inout_fns.contains(&name.text)
            && args.iter().zip(&inout_flags).any(|(arg, is_io)| {
                *is_io
                    && matches!(&arg.kind, ExprKind::Inout(p) if self.inout.contains(&p.root.text))
            })
        {
            return None;
        }
        let scalar_sig = self.scalar_vec3_fns.get(&name.text).cloned();
        let mut pre = String::new();
        let mut arg_vals = Vec::with_capacity(args.len() + 6);
        let mut io_places = Vec::new();
        let mut unspilled_impure: Vec<usize> = Vec::new();
        for (i, (arg, &is_io)) in args.iter().zip(&inout_flags).enumerate() {
            let later_nested_io = args[i + 1..]
                .iter()
                .zip(&inout_flags[i + 1..])
                .any(|(a, &io)| !io && expr_has_inout(a));
            if is_io {
                let ExprKind::Inout(place) = &arg.kind else {
                    unreachable!("inout parameter expects Inout argument");
                };
                arg_vals.push(self.raw(place));
                io_places.push(place);
            } else if scalar_sig.as_ref().is_some_and(|s| s.param_vec3[i]) {
                let mut step_pre = String::new();
                let mut xyz = self.emit_vec3_components_any(&mut step_pre, indent, arg);
                if !step_pre.is_empty() {
                    for idx in unspilled_impure.drain(..) {
                        let tmp = self.alloc_vec3_tmp();
                        writeln!(pre, "{indent}local {tmp} = {}", arg_vals[idx]).unwrap();
                        arg_vals[idx] = tmp;
                    }
                    pre.push_str(&step_pre);
                }
                if later_nested_io {
                    xyz = self.snapshot_vec3(&mut pre, indent, xyz);
                }
                arg_vals.push(xyz[0].clone());
                arg_vals.push(xyz[1].clone());
                arg_vals.push(xyz[2].clone());
            } else {
                let (step_pre, val) = self.with_vec3_pre(indent, |this| this.expr(arg));
                if !step_pre.is_empty() {
                    for idx in unspilled_impure.drain(..) {
                        let tmp = self.alloc_vec3_tmp();
                        writeln!(pre, "{indent}local {tmp} = {}", arg_vals[idx]).unwrap();
                        arg_vals[idx] = tmp;
                    }
                    pre.push_str(&step_pre);
                }
                if later_nested_io && !spatial_sroa::is_const_literal(arg) {
                    let tmp = self.alloc_vec3_tmp();
                    writeln!(pre, "{indent}local {tmp} = {val}").unwrap();
                    arg_vals.push(tmp);
                } else {
                    if !spatial_sroa::is_pure_for_hoist(arg) {
                        unspilled_impure.push(arg_vals.len());
                    }
                    arg_vals.push(val);
                }
            }
        }
        for place in &io_places {
            self.unfrozen_locals.remove(&place.root.text);
            self.frozen_locals.remove(&place.root.text);
        }
        self.used_local_fns.insert(name.text.clone());
        Some(PreparedDirectInout {
            callee: format!("f_{}", name.text),
            returns_unit,
            pre,
            arg_vals,
            io_places,
        })
    }

    fn hoist_loop_freezes(
        &mut self,
        out: &mut String,
        indent: &str,
        escaped: &HashSet<String>,
        body: &Block,
        extra_mutated: Option<&HashSet<String>>,
    ) {
        let mut mutated = HashSet::new();
        block_mutates_places(body, &mut mutated);
        if let Some(extra) = extra_mutated {
            mutated.extend(extra.iter().cloned());
        }
        self.frozen_locals.retain(|k| !mutated.contains(k));
        if self.mutable_arrays.is_empty() || escaped.is_empty() {
            return;
        }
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

pub(super) fn block_mutates_places(b: &Block, out: &mut HashSet<String>) {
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
            Statement::ForArray(n, s, body) | Statement::ForSet(n, s, body, _) => {
                out.insert(n.text.clone());
                expr_mutates_places(s, out);
                block_mutates_places(body, out);
            }
            Statement::ForMap(k, v, s, body) => {
                out.insert(k.text.clone());
                out.insert(v.text.clone());
                expr_mutates_places(s, out);
                block_mutates_places(body, out);
            }
            Statement::ForRange(n, a, b, body) => {
                out.insert(n.text.clone());
                expr_mutates_places(a, out);
                expr_mutates_places(b, out);
                block_mutates_places(body, out);
            }
            Statement::WhileBounded(a, b, body) => {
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
        Return(Some(x)) => expr_mutates_places(x, out),
        Realm(RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body)) => {
            block_mutates_places(body, out);
        }
        Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => expr_mutates_places(x, out),
        _ => {}
    }
}

fn block_has_owners(b: &Block) -> bool {
    b.statements.iter().any(|s| match s {
        Statement::Channel(..)
        | Statement::DrainOwnerMap(..)
        | Statement::MoveEndpoint(..)
        | Statement::PayloadLet(..)
        | Statement::FinishQueue(_, _, true)
        | Statement::OpenScope(..)
        | Statement::Group { .. }
        | Statement::Defer(_, _, false) => true,
        Statement::Let(_, _, e) if e.ty == Some(Type::Owner(OwnerKind::Connection)) => true,
        _ => false,
    })
}

/// True if `b` (or any nested branch/block that can wrap a return of the
/// enclosing function) emits an owner-wrapped `task_state.owned` / `withPayload`
/// / `withChannel` / `withEndpoint` closure.
pub(super) fn block_has_owners_deep(b: &Block) -> bool {
    fn expr_has_owners(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::If(_, a, b) | ExprKind::IfLet(_, _, a, b) => {
                block_has_owners_deep(a) || block_has_owners_deep(b)
            }
            ExprKind::Match(_, arms) => arms.iter().any(|a| block_has_owners_deep(&a.body)),
            ExprKind::Block(b) => block_has_owners_deep(b),
            ExprKind::Default(a, b) => expr_has_owners(a) || expr_has_owners(b),
            _ => false,
        }
    }
    if block_has_owners(b) {
        return true;
    }
    for s in &b.statements {
        let hit = match s {
            Statement::If(_, _, a, c) => block_has_owners_deep(a) || block_has_owners_deep(c),
            Statement::ForArray(_, _, body)
            | Statement::ForSet(_, _, body, _)
            | Statement::ForMap(_, _, _, body)
            | Statement::ForRange(_, _, _, body)
            | Statement::WhileBounded(_, _, body)
            | Statement::ForReceiver(_, _, body)
            | Statement::ForDrained(_, _, body) => block_has_owners_deep(body),
            Statement::Discard(e)
            | Statement::Let(_, _, e)
            | Statement::Var(_, _, e)
            | Statement::Assign(_, e) => expr_has_owners(e),
            _ => false,
        };
        if hit {
            return true;
        }
    }
    b.value.as_deref().is_some_and(expr_has_owners)
}

fn expr_mentions_name(e: &Expr, target: &str) -> bool {
    expr_uses_name(e, target, false)
}

fn expr_binds_name(e: &Expr, target: &str) -> bool {
    expr_uses_name(e, target, true)
}

fn block_uses_name(b: &Block, target: &str, binds_only: bool) -> bool {
    for s in &b.statements {
        let hit = match s {
            Statement::Let(n, _, e) | Statement::Var(n, _, e) | Statement::PayloadLet(n, e) => {
                n.text == target || expr_uses_name(e, target, binds_only)
            }
            Statement::LetTuple(ns, e) => {
                ns.iter().any(|n| n.text == target) || expr_uses_name(e, target, binds_only)
            }
            Statement::Assign(p, e) => {
                (!binds_only && p.root.text == target) || expr_uses_name(e, target, binds_only)
            }
            Statement::ArraySet(p, i, v) | Statement::IndexSet(p, i, v) => {
                (!binds_only && p.root.text == target)
                    || expr_uses_name(i, target, binds_only)
                    || expr_uses_name(v, target, binds_only)
            }
            Statement::MapSet(p, k, v, _) => {
                (!binds_only && p.root.text == target)
                    || expr_uses_name(k, target, binds_only)
                    || expr_uses_name(v, target, binds_only)
            }
            Statement::MapRemove(p, k, _) => {
                (!binds_only && p.root.text == target) || expr_uses_name(k, target, binds_only)
            }
            Statement::Discard(e) | Statement::Assert(e) => expr_uses_name(e, target, binds_only),
            Statement::If(binding, c, a, b) => {
                binding.as_ref().is_some_and(|n| n.text == target)
                    || expr_uses_name(c, target, binds_only)
                    || block_uses_name(a, target, binds_only)
                    || block_uses_name(b, target, binds_only)
            }
            Statement::ForArray(n, s, body) | Statement::ForSet(n, s, body, _) => {
                n.text == target
                    || expr_uses_name(s, target, binds_only)
                    || block_uses_name(body, target, binds_only)
            }
            Statement::ForMap(k, v, s, body) => {
                k.text == target
                    || v.text == target
                    || expr_uses_name(s, target, binds_only)
                    || block_uses_name(body, target, binds_only)
            }
            Statement::ForRange(n, a, b, body) => {
                n.text == target
                    || expr_uses_name(a, target, binds_only)
                    || expr_uses_name(b, target, binds_only)
                    || block_uses_name(body, target, binds_only)
            }
            Statement::WhileBounded(c, b, body) => {
                expr_uses_name(c, target, binds_only)
                    || expr_uses_name(b, target, binds_only)
                    || block_uses_name(body, target, binds_only)
            }
            Statement::ForReceiver(n, src, body) | Statement::ForDrained(n, src, body) => {
                n.text == target
                    || (!binds_only && src.text == target)
                    || block_uses_name(body, target, binds_only)
            }
            Statement::ForOwnerMap(k, item, map, body) => {
                k.as_ref().is_some_and(|n| n.text == target)
                    || item.text == target
                    || (!binds_only && map.text == target)
                    || block_uses_name(body, target, binds_only)
            }
            Statement::Defer(_, body, _) => block_uses_name(body, target, binds_only),
            Statement::Spawn(n, body, _) | Statement::Branch(n, body, _) => {
                (!binds_only && n.text == target) || block_uses_name(body, target, binds_only)
            }
            Statement::Group { arms, bindings, .. } => {
                bindings.iter().any(|n| n.text == target)
                    || arms
                        .iter()
                        .any(|(arm, _)| block_uses_name(arm, target, binds_only))
            }
            Statement::Channel(tx, rx, _, _) => tx.text == target || rx.text == target,
            Statement::UnpackRecord(_, fields, src) => {
                fields.iter().any(|(_, b)| b.text == target) || (!binds_only && src.text == target)
            }
            Statement::MoveOwner(n, src)
            | Statement::DrainOwnerMap(n, src)
            | Statement::MoveEndpoint(n, src)
            | Statement::SenderCopy(n, src)
            | Statement::FinishQueue(n, src, _) => {
                n.text == target || (!binds_only && src.text == target)
            }
            Statement::OpenScope(n, _, cleanup) => {
                n.text == target
                    || cleanup.as_ref().is_some_and(|(_, args)| {
                        args.iter().any(|a| expr_uses_name(a, target, binds_only))
                    })
            }
            Statement::Own(p, c) => {
                !binds_only && (p.text == target || c.text == target)
            }
            Statement::PassOwner(_, n) | Statement::Drain(n, _) => !binds_only && n.text == target,
        };
        if hit {
            return true;
        }
    }
    b.value
        .as_deref()
        .is_some_and(|e| expr_uses_name(e, target, binds_only))
}

fn expr_uses_name(e: &Expr, target: &str, binds_only: bool) -> bool {
    use ExprKind::*;
    match &e.kind {
        Name(n) => !binds_only && n.text == target,
        Inout(p) => !binds_only && p.root.text == target,
        ReleaseRecord(n) | MoveField(n) | MoveRecord(n) | ChannelArg(n) | ClosePayload(n)
        | InoutTransform(n) => !binds_only && n.text == target,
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
        | OptionBlock(x) => expr_uses_name(x, target, binds_only),
        Return(Some(x)) => expr_uses_name(x, target, binds_only),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b)
        | RobloxPropertyWrite(a, _, _, b)
        | ProfileScope(a, b) => {
            expr_uses_name(a, target, binds_only) || expr_uses_name(b, target, binds_only)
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
        | Signal(_, _, _, xs) => xs.iter().any(|a| expr_uses_name(a, target, binds_only)),
        Method(base, _, args) | Invoke(base, args) => {
            expr_uses_name(base, target, binds_only)
                || args.iter().any(|a| expr_uses_name(a, target, binds_only))
        }
        Construct(_, _, fields, base) => {
            fields.iter().any(|(_, v)| expr_uses_name(v, target, binds_only))
                || base
                    .as_deref()
                    .is_some_and(|b| expr_uses_name(b, target, binds_only))
        }
        PackRecord(_, fields) => fields
            .iter()
            .any(|(_, v)| expr_uses_name(v, target, binds_only)),
        OwnerMapContains(m, k, _) => {
            (!binds_only && m.text == target) || expr_uses_name(k, target, binds_only)
        }
        OwnerMapOp(m, _, k, _, input, limit) => {
            (!binds_only && m.text == target)
                || expr_uses_name(k, target, binds_only)
                || input
                    .as_deref()
                    .is_some_and(|v| expr_uses_name(v, target, binds_only))
                || limit
                    .as_deref()
                    .is_some_and(|v| expr_uses_name(v, target, binds_only))
        }
        If(c, a, b) => {
            expr_uses_name(c, target, binds_only)
                || block_uses_name(a, target, binds_only)
                || block_uses_name(b, target, binds_only)
        }
        IfLet(n, c, a, b) => {
            n.text == target
                || expr_uses_name(c, target, binds_only)
                || block_uses_name(a, target, binds_only)
                || block_uses_name(b, target, binds_only)
        }
        Block(b) => block_uses_name(b, target, binds_only),
        Transform(p, body) => p.text == target || expr_uses_name(body, target, binds_only),
        EventHandler(params, body) | Closure(params, body) => {
            params.iter().any(|p| p.text == target) || block_uses_name(body, target, binds_only)
        }
        Match(v, arms) => {
            expr_uses_name(v, target, binds_only)
                || arms.iter().any(|arm| {
                    arm.bindings.iter().any(|b| b.text == target)
                        || block_uses_name(&arm.body, target, binds_only)
                })
        }
        Realm(RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body)) => {
            block_uses_name(body, target, binds_only)
        }
        Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => {
            expr_uses_name(x, target, binds_only)
        }
        _ => false,
    }
}
