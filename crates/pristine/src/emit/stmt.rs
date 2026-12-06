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
        Statement::If(_, c, _, _) => Some(c.span),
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
                    self.need_array_snapshot = true;
                    let levels = self.array_levels(source.ty.unwrap());
                    self.copies.push(format!("{}: snapshot mutable native arrays before iteration",self.location(source.span.start)));
                    let source = self.expr(source);
                    writeln!(out, "{indent}for _, v_{} in array_snapshot({source}, {levels}) do", n.text).unwrap();
                    out.push_str(&self.iteration(body, indent));
                }
                Statement::ForSet(n, source, body, paths) => {
                    let item_ty = match Applied::of(source.ty.unwrap(), self.applied) {
                        Some(Applied::Set(item)) => item,
                        _ => unreachable!(),
                    };
                    let source = self.expr(source);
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
                Statement::MapRemove(place, key, paths) => {
                    let root = self.raw(place);
                    if place.fields.is_empty() && !self.inout.contains(&place.root.text)
                        && matches!(
                            key.ty,
                            Some(Type::String | Type::Bytes | Type::Int | Type::I32 | Type::U32 | Type::Bool)
                        )
                    {
                        let key = self.expr(key);
                        let store = self.store(place, &format!("map_remove_local({root}, key)"));
                        writeln!(out, "{indent}do local key = {key}; {store} end").unwrap();
                        continue;
                    }
                    let path = paths.luau(&self.expr(key), key.ty.unwrap());
                    let store = self.store(place, &format!("map_remove({root}, path)"));
                    writeln!(out, "{indent}do local path = {path}; {store} end").unwrap();
                }
                Statement::IndexSet(..) => unreachable!("index writes are lowered during checking"),
                Statement::ArraySet(place, index, value) => {
                    self.need_array_ops = true;
                    let root = self.raw(place);
                    let idx = self.expr(index);
                    let val = self.expr(value);
                    let store = self.store(place, &format!("array_ops.setInPlace({root}, idx, assigned)"));
                    writeln!(
                        out,
                        "{indent}do local idx = {idx}; local assigned = {val}; {store} end"
                    )
                    .unwrap();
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
            if mode == BlockMode::NativeLoop {
                self.discard(&mut out, indent, e, mode);
            } else {
                writeln!(out, "{indent}return {}", self.expr(e)).unwrap();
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

    pub(super) fn discard(&mut self, out: &mut String, indent: &str, e: &Expr, mode: BlockMode) {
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
        writeln!(out, "{indent}do local _ = {} end", self.expr(e)).unwrap();
    }

    pub(super) fn write_if(&mut self, out: &mut String, indent: &str, branch: IfBranch<'_>, mode: BlockMode) {
        let IfBranch { binding, cond: c, yes: a, no: b } = branch;
        let branch_mode = if mode == BlockMode::NativeLoop {
            mode
        } else {
            BlockMode::Ordinary
        };
        writeln!(out, "{indent}do").unwrap();
        let condition = if binding.is_some() {
            self.need_attempt = true;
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

    pub(super) fn iteration(&mut self, body: &Block, indent: &str) -> String {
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
        self.expr(e)
    }

}
