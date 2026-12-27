use super::*;

/// Conservative room for optimizations in the caller's Luau frame.
/// A lifted condition or fallback keeps its own scratch locals live
/// while emitting the next arm. Count them along with source bindings.
/// Counting disjoint scopes together can only disable an optimization.
pub(super) fn spare_locals(body: &Block, parameters: usize) -> usize {
    let mut bindings = parameters;
    body.walk(|node| {
        bindings += match node {
            AstNode::Stmt(stmt) => match stmt {
                Statement::LetTuple(names, _) => names.len() + 1,
                Statement::Group { bindings, .. } => bindings.len(),
                Statement::UnpackRecord(_, fields, _) => fields.len(),
                Statement::ForMap(..) | Statement::ForOwnerMap(..) => 6,
                Statement::ForArray(..)
                | Statement::ForSet(..)
                | Statement::ForRange(..)
                | Statement::ForReceiver(..)
                | Statement::ForDrained(..) => 5,
                Statement::WhileBounded(..) | Statement::Channel(..) | Statement::ArraySet(..) => 2,
                Statement::If(Some(_), ..) => 3,
                Statement::If(None, ..)
                | Statement::MapSet(..)
                | Statement::MapRemove(..)
                | Statement::Assert(_)
                | Statement::Discard(_)
                | Statement::Drain(..)
                | Statement::Defer(..) => 0,
                _ => 1,
            },
            AstNode::Expr(e) => match &e.kind {
                ExprKind::IfLet(..) => 3,
                ExprKind::Match(_, arms) => {
                    arms.iter().map(|a| a.bindings.len()).max().unwrap_or(0) + 1
                }
                ExprKind::Closure(args, _) | ExprKind::EventHandler(args, _) => args.len(),
                ExprKind::Default(..) => 2,
                ExprKind::Inout(_) => 2,
                ExprKind::Construct(_, _, edits, Some(_)) => edits.len().min(2) + 1,
                _ => 0,
            },
        };
    });
    // Leave room for short-lived expression temporaries and wrappers.
    180usize.saturating_sub(bindings)
}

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
        | Statement::ArraySet(p, _, _) => Some(p.root.span),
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

fn can_discard_match(value: &Expr, arms: &[Arm], mode: BlockMode) -> bool {
    !matches!(value.kind, ExprKind::Engine(engine::Operation::Clone, _))
        && (mode != BlockMode::NativeLoop
            || arms.iter().all(|a| iteration::plain_block(&a.body, true)))
}

pub(super) fn match_arm_condition(option: bool, subj: &str, variant: &str) -> String {
    match (option, variant) {
        (true, "Some") => format!("{subj} ~= nil"),
        (true, _) => format!("{subj} == nil"),
        _ => format!("{subj}.tag == '{variant}'"),
    }
}

pub(super) fn match_binding_payload(
    shape: Option<&Applied>,
    applied: &[Applied],
    subj: &str,
    variant: &str,
    bi: usize,
) -> String {
    if matches!(shape, Some(Applied::Admission(_) | Applied::Outcome(_))) {
        match variant {
            "Done" => format!("{subj}.value"),
            "Panicked" => format!("{subj}.panic"),
            "Ok" => format!("{subj}.completion"),
            "Err" => format!("{subj}.work"),
            _ => unreachable!(),
        }
    } else if matches!(shape, Some(Applied::Option(_))) && !shape.unwrap().boxed(applied) {
        subj.to_owned()
    } else {
        format!("{subj}.p_{bi}")
    }
}

fn extract_direct_inout_call(e: &Expr) -> Option<(&Name, &[Expr])> {
    match &e.kind {
        ExprKind::Call(cname, cargs) => Some((cname, cargs)),
        ExprKind::NumericUnary(
            numeric::Unary::U32ToInt | numeric::Unary::I32ToInt | numeric::Unary::ToNumber,
            inner,
        ) => match &inner.kind {
            ExprKind::Call(cname, cargs) => Some((cname, cargs)),
            _ => None,
        },
        _ => None,
    }
}

fn emit_with_pre(out: &mut String, indent: &str, pre: &str, body: impl FnOnce(&mut String, &str)) {
    if pre.is_empty() {
        body(out, indent);
    } else {
        let inner = format!("{indent}  ");
        emitln!(out, "{indent}do");
        out.push_str(pre);
        body(out, &inner);
        emitln!(out, "{indent}end");
    }
}

fn emit_do(out: &mut String, indent: &str, statements: &[&str]) {
    emitln!(out, "{indent}do{}end", wrapper_body(indent, statements));
}

fn simple_places_lhs(io_places: &[&Place]) -> String {
    io_places
        .iter()
        .map(|p| format!("v_{}", p.root.text))
        .collect::<Vec<_>>()
        .join(", ")
}

impl Emitter<'_> {
    // Luau widens inferred locals (even the result of a cast) from true
    // to boolean. Unit and its unboxed optional are the only standalone
    // singleton values in the Pristine ABI.
    pub(super) fn singleton_hint(&self, ty: Type) -> &'static str {
        match ty {
            Type::Unit => ": true",
            Type::Applied(id) if self.applied[id] == Applied::Option(Type::Unit) => ": true?",
            _ => "",
        }
    }

    // A literal constructor (also produced by release inlining) infers
    // just one tag. Keep the whole enum visible to the other match arms.
    pub(super) fn match_hint(&self, ty: Type) -> String {
        if let Type::Nominal(id) = ty {
            format!(": T_{id}")
        } else {
            self.singleton_hint(ty).to_owned()
        }
    }

    pub(super) fn binding_hint(&self, ty: Type, arm: &Arm, index: usize) -> &'static str {
        self.binding_type(ty, arm, index)
            .map_or("", |t| self.singleton_hint(t))
    }

    pub(super) fn binding_type(&self, ty: Type, arm: &Arm, index: usize) -> Option<Type> {
        let variant = arm.variant.text.as_str();
        let payload = match ty {
            Type::Nominal(id) => {
                let Shape::Enum(variants) = &self.declarations[id].shape else {
                    unreachable!()
                };
                let (_, fields) = variants.iter().find(|(n, _)| n.text == variant).unwrap();
                fields[index].1
            }
            Type::Applied(id) => match (&self.applied[id], variant) {
                (Applied::Option(t), "Some")
                | (Applied::Result(t, _), "Ok")
                | (Applied::Result(_, t), "Err")
                | (Applied::Outcome(t), "Done") => *t,
                _ => return None,
            },
            _ => unreachable!(),
        };
        Some(payload)
    }

    pub(super) fn fresh_tmp(&mut self) -> String {
        let id = self.tmp_counter;
        self.tmp_counter += 1;
        format!("_t{id}")
    }

    fn prep_loop_freezes(&mut self, out: &mut String, indent: &str, body: &Block) {
        let mut escaped = HashSet::new();
        self.block_escapes_or_rebinds(body, &mut escaped);
        self.hoist_loop_freezes(out, indent, &escaped, body, None);
        self.unfrozen_locals.retain(|k| !escaped.contains(k));
    }

    fn retain_opaque_loop(&mut self, body: &Block) {
        let mut mutated = HashSet::new();
        block_mutates_places(body, &mut mutated);
        let mut escaped = HashSet::new();
        self.block_escapes_or_rebinds(body, &mut escaped);
        self.unfrozen_locals
            .retain(|k| !escaped.contains(k) && !mutated.contains(k));
        self.frozen_locals.retain(|k| !mutated.contains(k));
    }

    fn finish_local_decl(&mut self, name: &str, is_var: bool, is_arr: bool) {
        self.vec3_locals.remove(name);
        self.frozen_locals.remove(name);
        self.unfrozen_locals.remove(name);
        if is_var {
            self.mutable.insert(name.to_owned());
            if is_arr {
                self.mutable_arrays.insert(name.to_owned());
            } else {
                self.mutable_arrays.remove(name);
            }
        } else {
            self.mutable_arrays.remove(name);
        }
    }

    fn all_simple_places(&self, io_places: &[&Place], skip_root: Option<&str>) -> bool {
        io_places.iter().all(|p| {
            p.fields.is_empty()
                && !self.inout.contains(&p.root.text)
                && skip_root != Some(p.root.text.as_str())
        })
    }

    fn direct_inout_tmps_stores(
        &mut self,
        ret_tmp: Option<&str>,
        io_places: &[&Place],
    ) -> (Vec<String>, Vec<String>) {
        let mut tmps = Vec::with_capacity(io_places.len() + 1);
        if let Some(r) = ret_tmp {
            tmps.push(r.to_owned());
        }
        tmps.extend((0..io_places.len()).map(|i| format!("_io_{i}")));
        let stores = io_places
            .iter()
            .enumerate()
            .map(|(i, p)| self.store(p, &format!("_io_{i}")))
            .collect();
        (tmps, stores)
    }

    pub(super) fn block(&mut self, b: &Block, indent: &str) -> String {
        self.scoped_block(b, indent, BlockMode::Ordinary)
    }

    pub(super) fn work(&mut self, task: &Block, moved: &[Name], indent: &str) -> String {
        let mut body = self.with_isolated_closure(|this| {
            this.scoped_block(task, &format!("{indent}    "), BlockMode::Task)
        });
        if task.value.is_none() {
            emitln!(body, "{indent}    return true");
        }
        if moved.is_empty() {
            return format!(
                "{{run = function(task_ctx: any)\n{body}{indent}end, drop = function() end}}"
            );
        }
        let names: Vec<_> = moved.iter().map(|n| format!("v_{}", n.text)).collect();
        let mut bindings = String::new();
        for (i, name) in names.iter().enumerate() {
            emitln!(bindings, "{indent}    local {name}: any = moved[{}]", i + 1);
        }
        format!("task_state.captureWork({{{}}}, function(task_ctx: any, moved: {{any}})\n{bindings}{body}{indent}end)", names.join(", "))
    }

    pub(super) fn scoped_block(&mut self, b: &Block, indent: &str, mode: BlockMode) -> String {
        self.scoped_block_to(b, indent, mode, None)
    }

    // A continued expression must be indented past its statement, including
    // the inline 'do return' and 'do local' forms. Lifted match arms can
    // introduce deeper statements without entering a new block.
    fn with_statement_indent<T>(&mut self, indent: &str, emit: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::replace(&mut self.continuation_indent, indent.len() + 4);
        let value = emit(self);
        self.continuation_indent = saved;
        value
    }

    fn scoped_block_to(
        &mut self,
        b: &Block,
        indent: &str,
        mode: BlockMode,
        target: Option<ValueTarget<'_>>,
    ) -> String {
        with_stack(|| {
            self.with_statement_indent(indent, |this| {
                this.with_block_outline(b, |this| this.scoped_block_inner(b, indent, mode, target))
            })
        })
    }

    // Keep source boundaries with their code. Outlining can indent, reorder
    // or discard whole subexpressions, including identical release asserts.
    // User strings are escaped by luau_literal. Raw NUL is reserved for
    // these temporary delimiters and is removed before mangling or output.
    fn start_statement(&mut self, out: &mut String, span: Option<Span>) -> bool {
        if let (Some(spans), Some(span)) = (&mut self.stmt_spans, span) {
            write!(out, "\0{}\0", spans.len()).unwrap();
            spans.push(span);
            true
        } else {
            false
        }
    }

    pub(super) fn take_statement_marks(
        &mut self,
        out: &mut String,
        source: &Option<std::sync::Arc<project::SourceFile>>,
        symbol: &str,
    ) -> StatementMarks {
        let Some(spans) = self.stmt_spans.take() else {
            return Vec::new();
        };
        // Closed Parallel workers move to module scope. Resolve their tags
        // now, while they still refer to the current function's source.
        for worker in &mut self.parallel_worker_defs[self.mapped_worker_defs..] {
            for (a, b, span) in Self::strip_marks(worker, &spans) {
                let (file, pr_line, pr_col) =
                    sourcemap::resolve_location(source, self.source, span);
                self.worker_marks.push(sourcemap::RawEntry {
                    start_byte: self.mapped_worker_bytes + a,
                    end_byte: self.mapped_worker_bytes + b,
                    file,
                    pr_line,
                    pr_col,
                    symbol: symbol.to_owned(),
                });
            }
            self.mapped_worker_bytes += worker.len();
        }
        self.mapped_worker_defs = self.parallel_worker_defs.len();
        Self::strip_marks(out, &spans)
    }

    fn strip_marks(out: &mut String, spans: &[Span]) -> StatementMarks {
        if !out.contains('\0') {
            return Vec::new();
        }
        let mut marks = Vec::new();
        let mut open = Vec::new();
        let tagged = std::mem::take(out);
        out.reserve(tagged.len());
        let mut parts = tagged.split('\0');
        out.push_str(parts.next().unwrap());
        while let Some(tag) = parts.next() {
            if tag.is_empty() {
                let index: usize = open.pop().expect("unmatched statement end");
                // Outlining adds indentation after each newline, including
                // the one just before this marker. End on the original line.
                let end = out.trim_end_matches(' ').len();
                let (_, stop, _) = &mut marks[index];
                *stop = end;
            } else {
                let id = tag.parse::<usize>().expect("statement marker");
                open.push(marks.len());
                marks.push((out.len(), out.len(), spans[id]));
            }
            out.push_str(parts.next().expect("unterminated statement marker"));
        }
        debug_assert!(open.is_empty());
        marks.retain(|(start, end, _)| end > start);
        marks
    }

    fn scoped_block_inner(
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
        let tail_returns = b.value.is_some()
            && matches!(mode, BlockMode::Ordinary | BlockMode::Task)
            && !matches!(target, Some(ValueTarget::Assign(_)));
        let stmt_mode =
            if matches!(target, Some(ValueTarget::Assign(_))) && mode != BlockMode::NativeLoop {
                BlockMode::Discard
            } else {
                mode
            };
        let parent = self.suspend_outline_for_statements(b);
        let mut pending = false;
        for s in &b.statements {
            // Close at the next boundary to include early-continue lowerings.
            if pending {
                out.push_str("\0\0");
            }
            pending = self.start_statement(&mut out, statement_span(s));
            match s {
                Statement::Channel(tx, rx, item, one) => {
                    let prefix = if tail_returns { "return " } else { "" };
                    emitln!(out, "{indent}{prefix}task_state.withChannel({one}, function(v_{}: any, v_{}: any)", tx.text, rx.text);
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
                        emitln!(
                            out,
                            "{indent}v_{}.stamp(function(handle: any) seal(-{}, handle) end)",
                            n.text,
                            id + 1
                        );
                    }
                }
                Statement::UnpackRecord(_, fields, source) => {
                    for (field, binding) in fields {
                        self.vec3_locals.remove(&binding.text);
                        emitln!(
                            out,
                            "{indent}local v_{} = task_state.recordFields(v_{}).f_{}",
                            binding.text,
                            source.text,
                            field.text
                        );
                    }
                }
                Statement::ForOwnerMap(key, item, map, body) => {
                    self.retain_opaque_loop(body);
                    emitln!(
                        out,
                        "{indent}task_state.withPayload(v_{}.drain(), function(queue: any)",
                        map.text
                    );
                    emitln!(out, "{indent}for index = 1, queue.n do");
                    let mut shadowed = vec![item.text.as_str()];
                    if let Some(key) = key {
                        shadowed.push(key.text.as_str());
                        emitln!(out, "{indent}local v_{} = queue.keys[index]", key.text);
                    }
                    emitln!(out, "{indent}local v_{} = queue[index]", item.text);
                    // A unit-valued tail belongs to the iteration, not the loop closure.
                    emitln!(out, "{indent}local function iteration()");
                    let emitted = self.with_retain_freeze(|this| {
                        this.with_vec3_boundary(|this| {
                            this.with_vec3_shadow(&shadowed, |this| {
                                this.block(body, &format!("{indent}    "))
                            })
                        })
                    });
                    out.push_str(&emitted);
                    emitln!(
                        out,
                        "{indent}end\n{indent}iteration()\n{indent}end\n{indent}end)"
                    );
                }
                Statement::DrainOwnerMap(n, src) => {
                    let prefix = if tail_returns { "return " } else { "" };
                    emitln!(
                        out,
                        "{indent}{prefix}task_state.withPayload(v_{}.drain(), function(v_{}: any)",
                        src.text,
                        n.text
                    );
                    self.vec3_locals.remove(&n.text);
                    owners.push(None);
                }
                Statement::MoveEndpoint(n, src) => {
                    let prefix = if tail_returns { "return " } else { "" };
                    emitln!(
                        out,
                        "{indent}{prefix}task_state.withEndpoint(v_{}, function(v_{}: any)",
                        src.text,
                        n.text
                    );
                    self.vec3_locals.remove(&n.text);
                    owners.push(None);
                }
                Statement::SenderCopy(n, src) => {
                    self.vec3_locals.remove(&n.text);
                    emitln!(out, "{indent}local v_{} = v_{}", n.text, src.text);
                }
                Statement::PayloadLet(n, e) => {
                    let prefix = if tail_returns { "return " } else { "" };
                    let val = self.expr(e);
                    emitln!(
                        out,
                        "{indent}{prefix}task_state.withPayload({val}, function(v_{}: any)",
                        n.text
                    );
                    self.vec3_locals.remove(&n.text);
                    owners.push(None);
                }
                Statement::FinishQueue(n, src, resource) => {
                    self.vec3_locals.remove(&n.text);
                    if *resource {
                        let prefix = if tail_returns { "return " } else { "" };
                        emitln!(out, "{indent}{prefix}task_state.withPayload(v_{}.finish(), function(v_{}: any)", src.text, n.text);
                        owners.push(None);
                    } else {
                        emitln!(out, "{indent}local v_{} = v_{}.finish()", n.text, src.text);
                    }
                }
                Statement::ForMap(key, item, source, body) => {
                    let key_ty = match Applied::of(source.ty.unwrap(), self.applied) {
                        Some(Applied::Map(k, _)) => k,
                        _ => unreachable!(),
                    };
                    let source = self.expr(source);
                    self.prep_loop_freezes(&mut out, indent, body);
                    if let Type::Nominal(id) = key_ty {
                        emitln!(out, "{indent}for raw_k, stored in {source} do");
                        emitln!(
                            out,
                            "{indent}    local v_{}: {} = seal({id}, {{tag = raw_k}})",
                            key.text,
                            key_ty.annotation(self.applied)
                        );
                    } else {
                        emitln!(out, "{indent}for v_{}, stored in {source} do", key.text);
                    }
                    let iter = self.with_vec3_shadow(&[&key.text, &item.text], |this| {
                        this.iteration(body, indent)
                    });
                    // A key-only traversal never needs to decode the
                    // stored value, even when the value type is nullable.
                    let name = format!("v_{}", item.text);
                    let mut reads_value = false;
                    visit_identifiers(&iter, |s| {
                        reads_value |= !s.after_dot_or_colon && iter[s.start..s.end] == name;
                    });
                    if reads_value {
                        emitln!(
                            out,
                            "{indent}    local {name} = if stored == present_none then nil else stored"
                        );
                    }
                    out.push_str(&iter);
                }
                Statement::ForArray(n, source, body) => {
                    let Some(Applied::Array(item_ty)) =
                        Applied::of(source.ty.unwrap(), self.applied)
                    else {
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
                        }) {
                        self.raw_read(source)
                    } else {
                        self.expr(source)
                    };
                    self.prep_loop_freezes(&mut out, indent, body);
                    let iter_src = if !body_has_extern {
                        source_s
                    } else {
                        let levels = self.array_levels(source.ty.unwrap());
                        self.copies.push(format!(
                            "{}: snapshot mutable native arrays before iteration",
                            self.location(source.span.start)
                        ));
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
                        emitln!(out, "{indent}for _, _raw_{} in {iter_src} do", n.text);
                        emitln!(
                            out,
                            "{indent}    local v_{}: {} = arr_dec(_raw_{})",
                            n.text,
                            item_ty.annotation(self.applied),
                            n.text
                        );
                    } else {
                        let hint = self.singleton_hint(item_ty);
                        emitln!(out, "{indent}for _, v_{}{hint} in {iter_src} do", n.text);
                    }
                    let iter =
                        self.with_vec3_shadow(&[&n.text], |this| this.iteration(body, indent));
                    out.push_str(&iter);
                }
                Statement::ForSet(n, source, body, paths) => {
                    let item_ty = match Applied::of(source.ty.unwrap(), self.applied) {
                        Some(Applied::Set(item)) => item,
                        _ => unreachable!(),
                    };
                    let source = self.expr(source);
                    self.prep_loop_freezes(&mut out, indent, body);
                    if paths.is_some() {
                        emitln!(
                            out,
                            "{indent}for _, v_{} in value_set.items({source}) do",
                            n.text
                        );
                    } else {
                        let order = match item_ty {
                            Type::Int | Type::I32 | Type::U32 | Type::String => "\"scalar\"",
                            Type::Bool => "\"bool\"",
                            _ => "\"none\"",
                        };
                        emitln!(
                            out,
                            "{indent}for _, v_{} in shared.items({source}, {order}) do",
                            n.text
                        );
                    }
                    let iter =
                        self.with_vec3_shadow(&[&n.text], |this| this.iteration(body, indent));
                    out.push_str(&iter);
                }
                Statement::ForRange(n, first, end, body) => {
                    let first = self.expr(first);
                    let end = self.expr(end);
                    self.prep_loop_freezes(&mut out, indent, body);
                    let end_term = expr::wrap_term(&end);
                    emitln!(out, "{indent}for v_{} = {first}, {end_term} - 1 do", n.text);
                    let iter =
                        self.with_vec3_shadow(&[&n.text], |this| this.iteration(body, indent));
                    out.push_str(&iter);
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
                    let end_term = expr::wrap_term(&bound_s);
                    let (cond_s, iter) = self.with_retain_freeze(|this| {
                        let cond_s = this.expr_no_pre(cond);
                        let iter = this.iteration(body, indent);
                        (cond_s, iter)
                    });
                    emitln!(out, "{indent}for _w = 0, {end_term} - 1 do");
                    emitln!(out, "{indent}  if not ({cond_s}) then break end");
                    out.push_str(&iter);
                }
                Statement::ForReceiver(n, src, body) => {
                    self.retain_opaque_loop(body);
                    emitln!(
                        out,
                        "{indent}task_state.forReceiver(v_{}, function(v_{}: any)",
                        src.text,
                        n.text
                    );
                    let emitted = self.with_retain_freeze(|this| {
                        this.with_vec3_boundary(|this| {
                            this.with_vec3_shadow(&[&n.text], |this| {
                                let parent = this.finite_loop.take();
                                let code = this.block(body, &format!("{indent}    "));
                                this.finite_loop = parent;
                                code
                            })
                        })
                    });
                    out.push_str(&emitted);
                    if body.value.is_none() {
                        emitln!(out, "{indent}    return true");
                    }
                    emitln!(out, "{indent}end)");
                }
                Statement::ForDrained(n, src, body) => {
                    self.retain_opaque_loop(body);
                    emitln!(out, "{indent}for index = 1, v_{}.n do", src.text);
                    emitln!(
                        out,
                        "{indent}    local v_{} = v_{}[index]",
                        n.text,
                        src.text
                    );
                    let emitted = self.with_retain_freeze(|this| {
                        this.with_vec3_shadow(&[&n.text], |this| {
                            this.block(body, &format!("{indent}    "))
                        })
                    });
                    out.push_str(&emitted);
                    emitln!(out, "{indent}    v_{}[index] = nil", src.text);
                    emitln!(out, "{indent}end");
                }
                Statement::MoveOwner(new, old) => {
                    self.vec3_locals.remove(&new.text);
                    emitln!(out, "{indent}local v_{} = v_{}", new.text, old.text);
                }
                Statement::Own(parent, child) => emitln!(
                    out,
                    "{indent}{0}.own(v_{1}.take({0}))",
                    self.root(parent),
                    child.text
                ),
                Statement::PassOwner(op, n) => {
                    if op.text == "dispose" {
                        emitln!(out, "{indent}v_{}.close()", n.text);
                    } else {
                        emitln!(out, "{indent}functions.f_{}(v_{})", op.text, n.text);
                    }
                }
                Statement::OpenScope(n, kind, cleanup) => {
                    let mut captures = Vec::new();
                    if let Some((_, args)) = cleanup {
                        for (index, arg) in args.iter().enumerate() {
                            let capture = format!("cleanup_field_{index}");
                            emitln!(out, "{indent}local {capture} = {}", self.expr(arg));
                            captures.push(capture);
                        }
                    }
                    let prefix = if tail_returns { "return " } else { "" };
                    emitln!(
                        out,
                        "{indent}{prefix}task_state.owned(function(v_{}: any){}",
                        n.text,
                        if !tail_returns { ": ()" } else { "" }
                    );
                    self.vec3_locals.remove(&n.text);
                    if let Some((op, _)) = cleanup {
                        emitln!(
                            out,
                            "{indent}v_{}.token('{}', function() functions.f_{}({}) end)",
                            n.text,
                            op.text,
                            op.text,
                            captures.join(", ")
                        );
                    }
                    owners.push(Some(kind.abi_tag()));
                }
                Statement::Group {
                    race,
                    arms,
                    bindings,
                    ..
                } => {
                    let works = arms
                        .iter()
                        .map(|(body, moved)| self.work(body, moved, indent))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let prefix = if tail_returns { "return " } else { "" };
                    emitln!(out, "{indent}{prefix}task_state.withPayload(task_state.group({race}, {{{works}}}), function(results: any)");
                    for (i, n) in bindings.iter().enumerate() {
                        self.vec3_locals.remove(&n.text);
                        emitln!(out, "{indent}local v_{}: any = results[{}]", n.text, i + 1);
                    }
                    owners.push(None);
                }
                Statement::Branch(n, task, moved) | Statement::Spawn(n, task, moved) => {
                    let work = self.work(task, moved, indent);
                    let msg = err_msg(
                        self.release,
                        "R0002",
                        &format!("TaskScope sealed at {}", self.location(n.span.start)),
                    );
                    emitln!(out, "{indent}v_{}.spawn({work}, \"{msg}\")", n.text);
                }
                Statement::Drain(n, cancel) => {
                    emitln!(
                        out,
                        "{indent}v_{}.{}()",
                        n.text,
                        if *cancel { "close" } else { "join" }
                    );
                }
                Statement::Defer(_, cleanup, in_task) => {
                    block_mutates_places(cleanup, &mut deferred_mutated);
                    self.block_escapes_or_rebinds(cleanup, &mut deferred_escaped);
                    let body = self.with_isolated_closure(|this| {
                        this.block(cleanup, &format!("{indent}    "))
                    });
                    if *in_task {
                        self.frozen_locals.retain(|k| !deferred_mutated.contains(k));
                        self.unfrozen_locals.retain(|k| {
                            !deferred_escaped.contains(k) && !deferred_mutated.contains(k)
                        });
                        emitln!(out, "{indent}task_ctx.defer(function()\n{body}{indent}end)");
                    } else {
                        let prefix = if tail_returns { "return " } else { "" };
                        // Statement-only guards unwind through early_return and
                        // have no value on fallthrough, like an ordinary scope.
                        emitln!(
                            out,
                            "{indent}{prefix}task_state.owned(function(guard: any){}",
                            if tail_returns { "" } else { ": ()" }
                        );
                        emitln!(out, "{indent}guard.own(function()\n{body}{indent}end)");
                        owners.push(Some("-1".into()));
                    }
                }
                Statement::Let(n, _, e) if e.ty == Some(Type::Owner(OwnerKind::Connection)) => {
                    let prefix = if tail_returns { "return " } else { "" };
                    emitln!(
                        out,
                        "{indent}{prefix}task_state.withPayload({}, function(v_{}: any)",
                        self.expr(e),
                        n.text
                    );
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
                        let self_ref = expr_mentions_name(e, &n.text);
                        let dst = if self_ref {
                            self.fresh_tmp()
                        } else {
                            format!("v_{}", n.text)
                        };
                        emitln!(out, "{indent}local {dst}: {ann}");
                        self.emit_value_to(
                            &mut out,
                            indent,
                            e,
                            stmt_mode,
                            ValueTarget::Assign(&dst),
                        );
                        self.finish_local_decl(&n.text, is_var, is_arr);
                        if self_ref {
                            emitln!(out, "{indent}local v_{}: {ann} = {dst}", n.text);
                        }
                        continue;
                    }
                    self.frozen_locals.remove(&n.text);
                    let inner = format!("{indent}  ");
                    let (pre, value) = self.with_vec3_pre(&inner, |this| {
                        let v = if is_var {
                            this.owned_expr(e)
                        } else {
                            this.expr(e)
                        };
                        this.finish_local_decl(&n.text, is_var, is_arr);
                        if is_var
                            && matches!(e.kind, ExprKind::Array(_) | ExprKind::ArrayRepeat(..))
                        {
                            this.unfrozen_locals.insert(n.text.clone());
                        }
                        v
                    });
                    let ann = e.ty.unwrap().annotation(self.applied);
                    if pre.is_empty() {
                        if !self.release
                            || !self
                                .emit_inline_checked_let(&mut out, indent, &n.text, &ann, &value)
                        {
                            emitln!(out, "{indent}local v_{}: {ann} = {value}", n.text);
                        }
                    } else {
                        emitln!(out, "{indent}local v_{}: {ann}", n.text);
                        emit_with_pre(&mut out, indent, &pre, |out, ind| {
                            if !self.release
                                || !self.emit_inline_checked_assign(out, ind, &n.text, &value)
                            {
                                emitln!(out, "{ind}v_{} = {value}", n.text);
                            }
                        });
                    }
                }
                Statement::LetTuple(names, e) => {
                    let Type::Applied(id) = e.ty.unwrap() else {
                        unreachable!()
                    };
                    let Applied::Tuple(items) = &self.applied[id] else {
                        unreachable!()
                    };
                    // Keep the unpacking temporary live only until the
                    // components are copied. The value bindings themselves
                    // remain in the enclosing lexical scope.
                    for (n, item_ty) in names.iter().zip(items) {
                        if n.text != "_" {
                            emitln!(
                                out,
                                "{indent}local v_{}: {}",
                                n.text,
                                item_ty.annotation(self.applied)
                            );
                        }
                    }
                    emitln!(out, "{indent}do");
                    let body_indent = &format!("{indent}  ");
                    let tmp = self.fresh_tmp();
                    let ann = e.ty.unwrap().annotation(self.applied);
                    if self.is_liftable_value(e, false) {
                        emitln!(out, "{body_indent}local {tmp}: {ann}");
                        self.emit_value_to(
                            &mut out,
                            body_indent,
                            e,
                            stmt_mode,
                            ValueTarget::Assign(&tmp),
                        );
                    } else {
                        let inner = format!("{body_indent}  ");
                        let (pre, val) = self.with_vec3_pre(&inner, |this| this.expr(e));
                        if pre.is_empty() {
                            emitln!(out, "{body_indent}local {tmp} = {val}");
                        } else {
                            emitln!(out, "{body_indent}local {tmp}: {ann}");
                            emit_with_pre(&mut out, body_indent, &pre, |out, ind| {
                                emitln!(out, "{ind}{tmp} = {val}");
                            });
                        }
                    }
                    for (i, n) in names.iter().enumerate() {
                        if n.text != "_" {
                            block_declared.insert(n.text.clone());
                            self.mutable.remove(&n.text);
                            self.finish_local_decl(&n.text, false, false);
                            emitln!(out, "{body_indent}v_{} = {tmp}.f_{i}", n.text);
                        }
                    }
                    emitln!(out, "{indent}end");
                }
                Statement::MapSet(place, key, value, paths) => {
                    let root = self.raw(place);
                    if place.fields.is_empty() && is_flat_map_key(key.ty) {
                        let set = self.map_helper("map_set_local");
                        let key_s = self.expr(key);
                        let value_s = self.expr(value);
                        self.frozen_locals.remove(&place.root.text);
                        self.unfrozen_locals.remove(&place.root.text);
                        if !self.inout.contains(&place.root.text)
                            && !expr_has_inout(key)
                            && !expr_has_inout(value)
                        {
                            emitln!(
                                out,
                                "{indent}v_{} = {set}({root}, {key_s}, {value_s})",
                                place.root.text
                            );
                        } else {
                            let store = self.store(place, &format!("{set}({root}, key, assigned)"));
                            emit_do(
                                &mut out,
                                indent,
                                &[
                                    &format!("local key = {key_s}"),
                                    &format!("local assigned = {value_s}"),
                                    &store,
                                ],
                            );
                        }
                        self.copies.push(format!(
                            "{} {}: map set clones a published root on first write",
                            self.location(place.root.span.start),
                            place.root.text
                        ));
                        continue;
                    }
                    let path = paths.luau(&self.expr(key), key.ty.unwrap());
                    let value = self.expr(value);
                    self.frozen_locals.remove(&place.root.text);
                    self.unfrozen_locals.remove(&place.root.text);
                    self.copies.push(format!(
                        "{} {}: map set clones the updated key path",
                        self.location(place.root.span.start),
                        place.root.text
                    ));
                    let set = self.map_helper("map_set");
                    let store = self.store(place, &format!("{set}({root}, path, assigned)"));
                    emit_do(
                        &mut out,
                        indent,
                        &[
                            &format!("local path = {path}"),
                            &format!("local assigned = {value}"),
                            &store,
                        ],
                    );
                }
                Statement::MapRemove(place, key, paths) => {
                    let root = self.raw(place);
                    if place.fields.is_empty() && is_flat_map_key(key.ty) {
                        let remove = self.map_helper("map_remove_local");
                        let key_s = self.expr(key);
                        self.frozen_locals.remove(&place.root.text);
                        self.unfrozen_locals.remove(&place.root.text);
                        if !self.inout.contains(&place.root.text) && !expr_has_inout(key) {
                            emitln!(
                                out,
                                "{indent}v_{} = {remove}({root}, {key_s})",
                                place.root.text
                            );
                        } else {
                            let store = self.store(place, &format!("{remove}({root}, key)"));
                            emit_do(&mut out, indent, &[&format!("local key = {key_s}"), &store]);
                        }
                        continue;
                    }
                    let path = paths.luau(&self.expr(key), key.ty.unwrap());
                    self.frozen_locals.remove(&place.root.text);
                    self.unfrozen_locals.remove(&place.root.text);
                    let remove = self.map_helper("map_remove");
                    let store = self.store(place, &format!("{remove}({root}, path)"));
                    emit_do(&mut out, indent, &[&format!("local path = {path}"), &store]);
                }
                Statement::IndexSet(..) => unreachable!("index writes are lowered during checking"),
                Statement::ArraySet(place, index, value) => {
                    let lift_val = self.is_liftable_value(value, false);
                    let (idx, val_raw, wrapped) = if lift_val {
                        let idx_tmp = self.fresh_tmp();
                        let val_tmp = self.fresh_tmp();
                        let inner_indent = format!("{indent}  ");
                        let idx_s = self.expr(index);
                        emitln!(
                            out,
                            "{indent}do\n{inner_indent}local {idx_tmp} = {idx_s}\n{inner_indent}local {val_tmp}: {}",
                            value.ty.unwrap().annotation(self.applied)
                        );
                        self.emit_value_to(
                            &mut out,
                            &inner_indent,
                            value,
                            stmt_mode,
                            ValueTarget::Assign(&val_tmp),
                        );
                        (idx_tmp, val_tmp, true)
                    } else {
                        (self.expr(index), self.expr(value), false)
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
                                emitln!(
                                    out,
                                    "{w_indent}{root}[{} + 1] = {val}",
                                    expr::wrap_term(&idx)
                                );
                            } else if self.release {
                                let fault = err_msg(
                                    !self.model_trace,
                                    "R0001",
                                    "array index out of bounds",
                                );
                                if !self.is_cheap_pure(value) {
                                    emit_do(&mut out,&w_indent,&[
        &format!("local _i = ({idx}) + 1"),
        &format!("local _v = {val}"),
        &format!("if {root}[_i] == nil then error(\"{fault}\", 0) end"),
        &format!("{root}[_i] = _v"),
    ]);
                                } else if !idx.is_empty()
                                    && idx.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                                {
                                    emitln!(out, "{w_indent}if {root}[{idx} + 1] == nil then error(\"{fault}\", 0) end; {root}[{idx} + 1] = {val}");
                                } else {
                                    emitln!(out, "{w_indent}do local _i = ({idx}) + 1; if {root}[_i] == nil then error(\"{fault}\", 0) end; {root}[_i] = {val} end");
                                }
                            } else {
                                self.need_arr_set_raw = true;
                                emitln!(out, "{w_indent}arr_set_raw({root}, {idx}, {val})");
                            }
                        } else {
                            self.need_arr_set_local = true;
                            emitln!(
                                out,
                                "{w_indent}v_{} = arr_set_local({root}, {idx}, {val})",
                                place.root.text
                            );
                        }
                    } else {
                        self.need_arr_set_local = true;
                        let store =
                            self.store(place, &format!("arr_set_local({root}, idx, assigned)"));
                        emit_do(
                            &mut out,
                            &w_indent,
                            &[
                                &format!("local idx = {idx}"),
                                &format!("local assigned = {val}"),
                                &store,
                            ],
                        );
                    }
                    if wrapped {
                        emitln!(out, "{indent}end");
                    }
                }
                Statement::If(binding, c, a, b) => {
                    self.write_if(
                        &mut out,
                        indent,
                        IfBranch {
                            binding: binding.as_ref(),
                            cond: c,
                            yes: a,
                            no: b,
                        },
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
                            && matches!(
                                Applied::of(base.ty.unwrap(), self.applied),
                                Some(Applied::Array(_))
                            )
                            && Place::from_expr(base)
                                .as_ref()
                                .is_some_and(|p| same_place(p, n))
                            && !expr_has_inout(&args[0])
                        {
                            let Some(Applied::Array(item_ty)) =
                                Applied::of(base.ty.unwrap(), self.applied)
                            else {
                                unreachable!()
                            };
                            let (val_raw, wrapped) = if self.is_liftable_value(&args[0], false) {
                                let tmp = self.fresh_tmp();
                                let inner_indent = format!("{indent}  ");
                                emitln!(
                                    out,
                                    "{indent}do\n{inner_indent}local {tmp}: {}",
                                    args[0].ty.unwrap().annotation(self.applied)
                                );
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
                                    emitln!(out, "{w_indent}table.insert({root}, {val})");
                                } else {
                                    self.need_arr_push_local = true;
                                    emitln!(
                                        out,
                                        "{w_indent}v_{} = arr_push_local({root}, {val})",
                                        n.root.text
                                    );
                                }
                            } else {
                                self.need_arr_push_local = true;
                                let store =
                                    self.store(n, &format!("arr_push_local({root}, assigned)"));
                                emitln!(out, "{w_indent}do local assigned = {val}; {store} end");
                            }
                            if wrapped {
                                emitln!(out, "{indent}end");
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
                            emitln!(
                                out,
                                "{indent}do\n{inner_indent}local {tmp}: {}",
                                e.ty.unwrap().annotation(self.applied)
                            );
                            self.emit_value_to(
                                &mut out,
                                &inner_indent,
                                e,
                                stmt_mode,
                                ValueTarget::Assign(&tmp),
                            );
                            if n.fields.is_empty() && !self.inout.contains(&n.root.text) {
                                emitln!(out, "{inner_indent}v_{} = {tmp}", n.root.text);
                            } else {
                                let store = self.store(n, &tmp);
                                emitln!(out, "{inner_indent}{store}");
                            }
                            emitln!(out, "{indent}end");
                        }
                        self.frozen_locals.remove(&n.root.text);
                        self.unfrozen_locals.remove(&n.root.text);
                        continue;
                    }
                    let inner_pre_indent = format!("{indent}  ");
                    let (pre, rhs) =
                        self.with_vec3_pre(&inner_pre_indent, |this| this.owned_expr(e));
                    self.frozen_locals.remove(&n.root.text);
                    emit_with_pre(&mut out, indent, &pre, |out, assign_indent| {
                        if n.fields.is_empty() && !self.inout.contains(&n.root.text) {
                            if matches!(e.kind, ExprKind::Array(_) | ExprKind::ArrayRepeat(..)) {
                                self.unfrozen_locals.insert(n.root.text.clone());
                            } else {
                                self.unfrozen_locals.remove(&n.root.text);
                            }
                            if !self.release
                                || !self.emit_inline_checked_assign(
                                    out,
                                    assign_indent,
                                    &n.root.text,
                                    &rhs,
                                )
                            {
                                emitln!(out, "{assign_indent}v_{} = {rhs}", n.root.text);
                            }
                        } else if n.fields.is_empty() && !expr_has_inout(e) {
                            self.unfrozen_locals.remove(&n.root.text);
                            emitln!(out, "{assign_indent}v_{}.set({rhs})", n.root.text);
                        } else {
                            self.unfrozen_locals.remove(&n.root.text);
                            emitln!(
                                out,
                                "{assign_indent}do local assigned = {rhs}; {} end",
                                self.store(n, "assigned")
                            );
                        }
                    });
                }
                Statement::Discard(e) => {
                    self.discard(&mut out, indent, e, stmt_mode);
                }
                Statement::Assert(e) => {
                    // An explicit failing assertion is a runtime fault. Keep
                    // the typed continuation (and its source map) even when
                    // the condition is the literal false, e.g. in a task.
                    let cond = if matches!(e.kind, ExprKind::Bool(false)) {
                        "false :: boolean".to_owned()
                    } else {
                        self.expr(e)
                    };
                    let msg = err_msg(
                        self.release && !self.model_trace,
                        "R0002",
                        &format!("assertion failed at {}", self.location(e.span.start)),
                    );
                    emitln!(out, "{indent}assert({cond}, \"{msg}\")");
                }
            }
        }
        if pending {
            out.push_str("\0\0");
        }
        self.resume_outline_for_tail(parent, b);
        if let Some(e) = &b.value {
            let marked = self.start_statement(&mut out, Some(e.span));
            let tail = match (target, mode) {
                (None, BlockMode::Ordinary | BlockMode::Task) => Some(ValueTarget::Return),
                _ => target,
            };
            match (&e.kind, tail) {
                // At the end of a block the subject already has exactly
                // the right lifetime. A redundant do/end for every arm
                // doubles nesting and can exhaust the strict analyzer.
                (ExprKind::Match(value, arms), Some(t))
                    if self.is_liftable_value(e, matches!(t, ValueTarget::Return)) =>
                {
                    self.write_match_in_scope(&mut out, indent, value, arms, mode, Some(t));
                }
                (ExprKind::Match(value, arms), None)
                    if mode != BlockMode::CaptureRet && can_discard_match(value, arms, mode) =>
                {
                    self.write_match_in_scope(&mut out, indent, value, arms, mode, None);
                }
                (_, Some(t)) => self.emit_value_to(&mut out, indent, e, mode, t),
                (_, None) if mode == BlockMode::CaptureRet => {
                    let ann = e.ty.unwrap().annotation(self.applied);
                    if self.is_liftable_value(e, false) {
                        emitln!(out, "{indent}local __ret: {ann}");
                        self.emit_value_to(&mut out, indent, e, mode, ValueTarget::Assign("__ret"));
                    } else {
                        emitln!(out, "{indent}local __ret: {ann} = {}", self.expr(e));
                    }
                }
                _ => self.discard(&mut out, indent, e, mode),
            }
            if marked {
                out.push_str("\0\0");
            }
        }
        let context = if mode == BlockMode::Task {
            "task_ctx"
        } else {
            "nil"
        };
        for kind in owners.into_iter().rev() {
            if kind.is_none() && !tail_returns {
                emitln!(out, "{indent}return true");
            }
            match kind {
                Some(tag) => emitln!(out, "{indent}end, {context}, {tag})"),
                None => emitln!(out, "{indent}end)"),
            }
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
        // The checker already budgets for match and if-let bindings.
        // Keep those as statements so deep decision trees do not turn
        // into hundreds of nested anonymous functions.
        if self.spare_locals == 0
            && matches!(
                e.kind,
                ExprKind::Default(..) | ExprKind::Call(..) | ExprKind::Construct(..)
            )
        {
            return false;
        }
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
            // Each lifted edit uses a local in addition to the cloned
            // record. Wider spreads use a single table of pending edits.
            ExprKind::Construct(Type::Nominal(_), None, edits, Some(_)) => {
                (1..=2).contains(&edits.len())
            }
            ExprKind::Default(a, b) => {
                if !iteration::lift_default(b) {
                    return false;
                }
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

    fn emit_leaf_to(&mut self, out: &mut String, indent: &str, val: &str, target: ValueTarget<'_>) {
        match target {
            ValueTarget::Return => {
                if self.return_vec3 {
                    emitln!(
                        out,
                        "{indent}do local _rv = {val}; return _rv[1], _rv[2], _rv[3] end"
                    );
                } else {
                    emitln!(out, "{indent}return {val}");
                }
            }
            ValueTarget::Assign(dst) => {
                if !self.release || !self.emit_inline_checked_lhs(out, indent, dst, val) {
                    emitln!(out, "{indent}{dst} = {val}");
                }
            }
        }
    }

    fn emit_leaf_expr_to(
        &mut self,
        out: &mut String,
        indent: &str,
        e: &Expr,
        target: ValueTarget<'_>,
    ) {
        // A non-tail match shares its expression's outline budget. Keep
        // operands inside that budget instead of creating a new prelude
        // for every nested arm.
        if self.outlined.active() {
            let val = self.expr_no_pre(e);
            self.emit_leaf_to(out, indent, &val, target);
            return;
        }
        let inner = format!("{indent}  ");
        let (pre, val) = self.with_vec3_pre(&inner, |this| this.expr(e));
        emit_with_pre(out, indent, &pre, |out, ind| {
            self.emit_leaf_to(out, ind, &val, target);
        });
    }

    pub(super) fn emit_value_to(
        &mut self,
        out: &mut String,
        indent: &str,
        e: &Expr,
        mode: BlockMode,
        target: ValueTarget<'_>,
    ) {
        // A chain of match subjects recurses without entering a block.
        with_stack(|| {
            self.with_statement_indent(indent, |this| {
                this.emit_value_inner(out, indent, e, mode, target)
            })
        })
    }

    fn emit_value_inner(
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
                emitln!(
                    out,
                    "{indent}do {} end",
                    if *stop { "break" } else { "continue" }
                );
                return;
            }
        }
        if !self.is_liftable_value(e, allow_owners) {
            if self.return_vec3 && matches!(target, ValueTarget::Return) {
                self.emit_vec3_return(out, indent, e, false);
                return;
            }
            self.emit_leaf_expr_to(out, indent, e, target);
            return;
        }
        let inner = format!("{indent}  ");
        match &e.kind {
            ExprKind::If(c, yes, no) => {
                self.write_if_to(
                    out,
                    indent,
                    IfBranch {
                        binding: None,
                        cond: c,
                        yes,
                        no,
                    },
                    mode,
                    Some(target),
                );
            }
            ExprKind::IfLet(n, init, yes, no) => {
                self.write_if_to(
                    out,
                    indent,
                    IfBranch {
                        binding: Some(n),
                        cond: init,
                        yes,
                        no,
                    },
                    mode,
                    Some(target),
                );
            }
            ExprKind::Match(value, arms) => {
                self.write_match_to(out, indent, value, arms, mode, Some(target));
            }
            ExprKind::Block(b) => {
                emitln!(out, "{indent}do");
                out.push_str(&self.scoped_block_to(b, &inner, mode, Some(target)));
                emitln!(out, "{indent}end");
            }
            ExprKind::Construct(Type::Nominal(id), None, args, Some(base)) => {
                self.copies.push(format!(
                    "{}: record update clones base",
                    self.location(e.span.start)
                ));
                emitln!(out, "{indent}do");
                for (i, (_, arg)) in args.iter().enumerate() {
                    let arg_s = self.expr(arg);
                    let ty = self.singleton_hint(arg.ty.unwrap());
                    emitln!(out, "{inner}local _e{i}{ty} = {arg_s}");
                }
                let base_s = self.expr(base);
                emitln!(out, "{inner}local _v = table.clone({base_s})");
                for (i, (field, _)) in args.iter().enumerate() {
                    emitln!(out, "{inner}_v.f_{} = _e{i}", field.as_ref().unwrap().text);
                }
                let finish = if self.needs_seal(Type::Nominal(*id)) {
                    format!("seal({id}, _v)")
                } else {
                    "_v".into()
                };
                self.emit_leaf_to(out, &inner, &finish, target);
                emitln!(out, "{indent}end");
            }
            ExprKind::Default(a, b) => {
                let ty = a.ty.unwrap();
                let ann = ty.annotation(self.applied);
                let optional_hint = if ty == Type::Unit { ": true?" } else { "" };
                let branch_indent = format!("{inner}  ");
                let emit_fb = |this: &mut Self, out: &mut String| {
                    this.with_retain_freeze(|this| {
                        this.emit_value_to(out, &branch_indent, b, mode, target);
                    });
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
                        emitln!(out, "{indent}do");
                        if array_uses_sentinel(ty, self.applied) {
                            self.need_arr_dec = true;
                            let ta = self.fresh_tmp();
                            let ti = self.fresh_tmp();
                            emitln!(out, "{inner}local {ta}, {ti} = {base_s}, {idx_s}");
                            emitln!(out, "{inner}if {ti} >= 0 and {ti} < #{ta} then");
                            self.emit_leaf_to(
                                out,
                                &branch_indent,
                                &format!("arr_dec({ta}[{ti} + 1])"),
                                target,
                            );
                        } else {
                            let tv = self.fresh_tmp();
                            let access = format!(
                                "{}[{} + 1]",
                                expr::wrap_base(&base_s),
                                expr::wrap_term(&idx_s)
                            );
                            emitln!(out, "{inner}local {tv}{optional_hint} = {access}");
                            emitln!(out, "{inner}if {tv} ~= nil then");
                            self.emit_leaf_to(out, &branch_indent, &tv, target);
                        }
                        emitln!(out, "{inner}else");
                        emit_fb(self, out);
                        emitln!(out, "{inner}end\n{indent}end");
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
                        emitln!(out, "{indent}do");
                        emitln!(out, "{inner}local {tv} = {access}");
                        emitln!(out, "{inner}if {tv} == nil then");
                        emit_fb(self, out);
                        if is_opt {
                            emitln!(out, "{inner}elseif {tv} == present_none then");
                            self.emit_leaf_to(out, &branch_indent, "nil :: any", target);
                        }
                        emitln!(out, "{inner}else");
                        self.emit_leaf_to(out, &branch_indent, &format!("({tv} :: {ann})"), target);
                        emitln!(out, "{inner}end\n{indent}end");
                        return;
                    }
                    ExprKind::Primitive(op, args) if !args.iter().any(expr_can_fail) => {
                        let call = self.emit_primitive_call(op, args);
                        let tv = self.fresh_tmp();
                        emitln!(out, "{indent}do");
                        emitln!(out, "{inner}local {tv} = {call}");
                        emitln!(out, "{inner}if {tv} ~= nil then");
                        self.emit_leaf_to(out, &branch_indent, &tv, target);
                        emitln!(out, "{inner}else");
                        emit_fb(self, out);
                        emitln!(out, "{inner}end\n{indent}end");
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
                        emitln!(out, "{indent}do");
                        emitln!(out, "{inner}local {tv}{optional_hint} = {base_s}");
                        emitln!(out, "{inner}if {tv} ~= nil then");
                        self.emit_leaf_to(out, &branch_indent, &unwrap, target);
                        emitln!(out, "{inner}else");
                        emit_fb(self, out);
                        emitln!(out, "{inner}end\n{indent}end");
                        return;
                    }
                    _ => {}
                }
                self.need_attempt = true;
                emitln!(out, "{indent}do");
                let a_s = self.with_nested_fn(|this| this.with_retain_freeze(|this| this.expr(a)));
                let ok = self.fresh_tmp();
                let value = self.fresh_tmp();
                emitln!(
                    out,
                    "{inner}local {ok}, {value} = {}",
                    attempt_call(&inner, &a_s)
                );
                emitln!(out, "{inner}if {ok} then");
                self.emit_leaf_to(out, &branch_indent, &format!("({value} :: {ann})"), target);
                emitln!(out, "{inner}else");
                emit_fb(self, out);
                emitln!(out, "{inner}end\n{indent}end");
            }
            ExprKind::Call(cname, cargs) => {
                if let Some(PreparedDirectInout {
                    callee,
                    returns_unit,
                    pre,
                    arg_vals,
                    io_places,
                }) = self.prepare_statement_inout(&inner, cname, cargs)
                {
                    let (tmps, stores) =
                        self.direct_inout_tmps_stores((!returns_unit).then_some("_r"), &io_places);
                    let ret = if returns_unit { "true" } else { "_r" };
                    emitln!(out, "{indent}do");
                    out.push_str(&pre);
                    emitln!(
                        out,
                        "{inner}local {} = {callee}({})",
                        tmps.join(", "),
                        arg_vals.join(", ")
                    );
                    if !stores.is_empty() {
                        emitln!(out, "{inner}{}", stores.join("; "));
                    }
                    self.emit_leaf_to(out, &inner, ret, target);
                    emitln!(out, "{indent}end");
                } else {
                    self.emit_leaf_expr_to(out, indent, e, target);
                }
            }
            _ => {
                let val = self.expr(e);
                self.emit_leaf_to(out, indent, &val, target);
            }
        }
    }

    pub(super) fn emit_direct_return(
        &mut self,
        out: &mut String,
        indent: &str,
        arg: Option<&Expr>,
    ) {
        if self.return_vec3 {
            if let Some(a) = arg {
                self.emit_vec3_return(out, indent, a, true);
                return;
            }
        }
        let inner = format!("{indent}  ");
        let (pre, mut vals) = self.with_vec3_pre(&inner, |this| {
            if this.direct_inout_ret.as_ref().is_some_and(|(u, _)| *u) {
                Vec::new()
            } else {
                vec![arg.map_or_else(|| "true".into(), |a| this.expr(a))]
            }
        });
        if let Some((_, ios)) = &self.direct_inout_ret {
            vals.extend(ios.iter().map(|io| format!("v_{io}")));
        }
        let ret = vals.join(", ");
        if pre.is_empty() {
            emitln!(out, "{indent}do return {ret} end");
        } else {
            emitln!(out, "{indent}do\n{pre}{inner}return {ret}\n{indent}end");
        }
    }

    pub(super) fn discard(&mut self, out: &mut String, indent: &str, e: &Expr, mode: BlockMode) {
        // An implicit unit at the end of a statement arm has no side effects.
        // Emitting it after a failing assertion creates unreachable Luau.
        if matches!(e.kind, ExprKind::Unit) {
            return;
        }
        if self.direct_return {
            if let ExprKind::Return(arg) = &e.kind {
                self.emit_direct_return(out, indent, arg.as_deref());
                return;
            }
        }
        if mode == BlockMode::NativeLoop {
            if let ExprKind::LoopExit(stop) = &e.kind {
                emitln!(
                    out,
                    "{indent}do {} end",
                    if *stop { "break" } else { "continue" }
                );
                return;
            }
        }
        match &e.kind {
            ExprKind::If(c, yes, no) => {
                self.write_if(
                    out,
                    indent,
                    IfBranch {
                        binding: None,
                        cond: c,
                        yes,
                        no,
                    },
                    mode,
                );
                return;
            }
            ExprKind::IfLet(n, c, yes, no) => {
                self.write_if(
                    out,
                    indent,
                    IfBranch {
                        binding: Some(n),
                        cond: c,
                        yes,
                        no,
                    },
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
                emitln!(out, "{indent}do");
                out.push_str(&self.scoped_block(b, &format!("{indent}  "), inner_mode));
                emitln!(out, "{indent}end");
                return;
            }
            _ => {}
        }
        if self.emit_direct_inout_discard(out, indent, e) {
            return;
        }
        if let ExprKind::Match(value, arms) = &e.kind {
            if can_discard_match(value, arms, mode) {
                self.write_match_to(out, indent, value, arms, mode, None);
                return;
            }
        }
        let inner_pre = format!("{indent}  ");
        let (pre, val) = self.with_vec3_pre(&inner_pre, |this| this.expr(e));
        if pre.is_empty() {
            emitln!(out, "{indent}do local _ = {val} end");
        } else {
            emitln!(
                out,
                "{indent}do\n{pre}{inner_pre}local _ = {val}\n{indent}end"
            );
        }
    }

    fn write_match_to(
        &mut self,
        out: &mut String,
        indent: &str,
        value: &Expr,
        arms: &[Arm],
        mode: BlockMode,
        target: Option<ValueTarget<'_>>,
    ) {
        emitln!(out, "{indent}do");
        self.write_match_in_scope(out, &format!("{indent}  "), value, arms, mode, target);
        emitln!(out, "{indent}end");
    }

    fn write_match_in_scope(
        &mut self,
        out: &mut String,
        inner: &str,
        value: &Expr,
        arms: &[Arm],
        mode: BlockMode,
        target: Option<ValueTarget<'_>>,
    ) {
        let arm_mode = if target.is_some() || mode == BlockMode::NativeLoop {
            mode
        } else {
            BlockMode::Discard
        };
        let scrut_mode = if mode == BlockMode::NativeLoop {
            BlockMode::NativeLoop
        } else {
            BlockMode::Discard
        };
        let shape = Applied::of(value.ty.unwrap(), self.applied);
        let option = matches!(shape, Some(Applied::Option(_)));
        let branch_indent = format!("{inner}  ");
        let subj = self.fresh_tmp();
        if self.is_liftable_value(value, false) {
            emitln!(
                out,
                "{inner}local {subj}: {}",
                value.ty.unwrap().annotation(self.applied)
            );
            self.emit_value_to(out, inner, value, scrut_mode, ValueTarget::Assign(&subj));
        } else {
            let val_s = self.expr(value);
            let hint = self.match_hint(value.ty.unwrap());
            emitln!(out, "{inner}local {subj}{hint} = {val_s}");
        }
        let before_u = self.unfrozen_locals.clone();
        let mut surviving_u = before_u.clone();
        let before_f = self.frozen_locals.clone();
        let mut surviving_f = before_f.clone();
        for (i, a) in arms.iter().enumerate() {
            self.unfrozen_locals.clone_from(&before_u);
            self.frozen_locals.clone_from(&before_f);
            if a.variant.text == "_" {
                emitln!(
                    out,
                    "{inner}{}",
                    if i == 0 { "if true then" } else { "else" }
                );
            } else {
                let cond = match_arm_condition(option, &subj, &a.variant.text);
                emitln!(
                    out,
                    "{inner}{} {cond} then",
                    if i == 0 { "if" } else { "elseif" }
                );
            }
            let bound: Vec<&str> = a
                .bindings
                .iter()
                .filter(|n| n.text != "_")
                .map(|n| n.text.as_str())
                .collect();
            for (bi, n) in a.bindings.iter().enumerate() {
                if n.text != "_" {
                    let payload = match_binding_payload(
                        shape.as_ref(),
                        self.applied,
                        &subj,
                        &a.variant.text,
                        bi,
                    );
                    let hint = self.binding_hint(value.ty.unwrap(), a, bi);
                    emitln!(out, "{branch_indent}local v_{}{hint} = {payload}", n.text);
                }
            }
            let body = self.with_vec3_shadow(&bound, |this| {
                this.scoped_block_to(&a.body, &branch_indent, arm_mode, target)
            });
            out.push_str(&body);
            surviving_u.retain(|k| self.unfrozen_locals.contains(k));
            surviving_f.retain(|k| self.frozen_locals.contains(k));
        }
        self.unfrozen_locals = surviving_u;
        self.frozen_locals = surviving_f;
        if target.is_some() && !arms.last().is_some_and(|a| a.variant.text == "_") {
            emitln!(out, "{inner}else\n{branch_indent}error('invalid variant')");
        }
        emitln!(out, "{inner}end");
    }

    pub(super) fn write_if(
        &mut self,
        out: &mut String,
        indent: &str,
        branch: IfBranch<'_>,
        mode: BlockMode,
    ) {
        self.write_if_to(out, indent, branch, mode, None);
    }

    fn write_if_to(
        &mut self,
        out: &mut String,
        indent: &str,
        branch: IfBranch<'_>,
        mode: BlockMode,
        target: Option<ValueTarget<'_>>,
    ) {
        let IfBranch {
            binding,
            cond: c,
            yes: a,
            no: b,
        } = branch;
        let branch_mode = if target.is_some() || mode == BlockMode::NativeLoop {
            mode
        } else {
            BlockMode::Discard
        };
        let empty_else = target.is_none() && b.statements.is_empty() && b.value.is_none();
        if let Some(n) = binding {
            self.need_attempt = true;
            let inner = format!("{indent}  ");
            let branch_indent = format!("{inner}  ");
            let init_s = self.with_nested_fn(|this| this.with_retain_freeze(|this| this.expr(c)));
            let ok = self.fresh_tmp();
            let value = self.fresh_tmp();
            emitln!(out, "{indent}do");
            emitln!(
                out,
                "{inner}local {ok}, {value} = {}",
                attempt_call(&inner, &init_s)
            );
            let (yes_body, no_body) = self.with_branch_freeze(
                |this| {
                    this.with_vec3_shadow(&[&n.text], |this| {
                        this.scoped_block_to(a, &branch_indent, branch_mode, target)
                    })
                },
                |this| {
                    if empty_else {
                        String::new()
                    } else {
                        this.scoped_block_to(b, &branch_indent, branch_mode, target)
                    }
                },
            );
            emitln!(out, "{inner}if {ok} then");
            let hint = self.singleton_hint(c.ty.unwrap());
            emitln!(
                out,
                "{branch_indent}local v_{}{hint} = {value} :: {}",
                n.text,
                c.ty.unwrap().annotation(self.applied)
            );
            out.push_str(&yes_body);
            if !empty_else {
                emitln!(out, "{inner}else");
                out.push_str(&no_body);
            }
            emitln!(out, "{inner}end\n{indent}end");
        } else {
            if target.is_none()
                && self.emit_direct_inout_if(out, indent, c, a, b, branch_mode, empty_else)
            {
                return;
            }
            let inner_indent = format!("{indent}  ");
            let (pre, condition) = self.with_vec3_pre(&inner_indent, |this| this.expr(c));
            emit_with_pre(out, indent, &pre, |out, if_indent| {
                let body_indent = format!("{if_indent}  ");
                let (yes_body, no_body) = self.with_branch_freeze(
                    |this| this.scoped_block_to(a, &body_indent, branch_mode, target),
                    |this| {
                        if empty_else {
                            String::new()
                        } else {
                            this.scoped_block_to(b, &body_indent, branch_mode, target)
                        }
                    },
                );
                emitln!(out, "{if_indent}if {condition} then");
                out.push_str(&yes_body);
                if !empty_else {
                    emitln!(out, "{if_indent}else");
                    out.push_str(&no_body);
                }
                emitln!(out, "{if_indent}end");
            });
        }
    }

    pub(super) fn iteration(&mut self, body: &Block, indent: &str) -> String {
        let parent = self.finite_loop.replace(false);
        let mode = if iteration::plain_body(body) {
            BlockMode::NativeLoop
        } else {
            BlockMode::Ordinary
        };
        let code =
            self.with_retain_freeze(|this| this.scoped_block(body, &format!("{indent}  "), mode));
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
            let body = self.with_nested_fn(|this| this.scoped_block(b, "    ", BlockMode::Discard));
            return format!("(function(): any\n{body}end)()");
        };
        if b.statements.is_empty() {
            return self.expr_no_pre(tail);
        }
        let body = self.with_nested_fn(|this| this.block(b, "    "));
        format!(
            "(function(): {}\n{body}end)()",
            tail.ty.unwrap().annotation(self.applied),
        )
    }

    pub(super) fn owned_expr(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Construct(Type::Nominal(id), None, fields, None) => {
                let mut can_delay = true;
                let fields = fields
                    .iter()
                    .map(|(f, v)| {
                        let value = if can_delay {
                            let value = self.owned_expr(v);
                            can_delay = self.can_delay(v);
                            value
                        } else {
                            self.without_vec3_pre(|this| this.owned_expr(v))
                        };
                        format!("f_{} = {value}", f.as_ref().unwrap().text)
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                if self.needs_seal(Type::Nominal(*id)) {
                    self.mutation_runtime = true;
                    format!("owned({id}, {{{fields}}})")
                } else {
                    format!("{{{fields}}}")
                }
            }
            ExprKind::Array(items) => self.emit_array_lit(e, items, false),
            ExprKind::ArrayRepeat(val, count) => self.emit_array_repeat(e, val, count, false),
            _ => self.expr(e),
        }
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
            let fault = err_msg(!self.model_trace, "R0001", "non-finite numeric result");
            emitln!(out, "{indent}local v_{name}: {ann} = {inner}; if v_{name} - v_{name} ~= 0 then error(\"{fault}\", 0) end");
            return true;
        }
        if expr::is_single_call_or_grouped(value, "chk_i") {
            let inner = &value[6..value.len() - 1];
            self.helpers.insert("MAX_INT".into());
            let fault = err_msg(!self.model_trace, "R0001", "integer overflow");
            emitln!(out, "{indent}local v_{name}: {ann} = ({inner}) + 0; if v_{name} < -MAX_INT or v_{name} > MAX_INT then error(\"{fault}\", 0) end");
            return true;
        }
        if value.starts_with("math.max(0e0, chk_f(")
            && value.ends_with("))")
            && expr::is_single_call_or_grouped(&value[14..value.len() - 1], "chk_f")
        {
            let inner = &value[20..value.len() - 2];
            let fault = err_msg(!self.model_trace, "R0001", "non-finite numeric result");
            emitln!(out, "{indent}local v_{name}: {ann} = {inner}; if v_{name} - v_{name} ~= 0 then error(\"{fault}\", 0) end; if v_{name} <= 0e0 then v_{name} = 0e0 end");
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
            let fault = err_msg(!self.model_trace, "R0001", "non-finite numeric result");
            emitln!(out, "{indent}do local _v = {inner}; if _v - _v ~= 0 then error(\"{fault}\", 0) end; {lhs} = _v end");
            return true;
        }
        if expr::is_single_call_or_grouped(rhs, "chk_i") {
            let inner = &rhs[6..rhs.len() - 1];
            self.helpers.insert("MAX_INT".into());
            let fault = err_msg(!self.model_trace, "R0001", "integer overflow");
            emitln!(out, "{indent}do local _v = ({inner}) + 0; if _v < -MAX_INT or _v > MAX_INT then error(\"{fault}\", 0) end; {lhs} = _v end");
            return true;
        }
        false
    }

    #[inline(never)]
    fn emit_direct_inout_discard(&mut self, out: &mut String, indent: &str, e: &Expr) -> bool {
        let Some((cname, cargs)) = extract_direct_inout_call(e) else {
            return false;
        };
        let inner = format!("{indent}  ");
        let Some(PreparedDirectInout {
            callee,
            returns_unit,
            pre,
            arg_vals,
            io_places,
        }) = self.prepare_statement_inout(&inner, cname, cargs)
        else {
            return false;
        };
        let call = format!("{callee}({})", arg_vals.join(", "));
        if returns_unit && self.all_simple_places(&io_places, None) {
            let lhs = simple_places_lhs(&io_places);
            emit_with_pre(out, indent, &pre, |out, ind| {
                emitln!(out, "{ind}{lhs} = {call}")
            });
        } else {
            let (tmps, stores) =
                self.direct_inout_tmps_stores((!returns_unit).then_some("_r"), &io_places);
            let stmt = format!("local {} = {call}; {}", tmps.join(", "), stores.join("; "));
            if pre.is_empty() {
                emitln!(out, "{indent}do {stmt} end");
            } else {
                emitln!(out, "{indent}do\n{pre}{inner}{stmt}\n{indent}end");
            }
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
                ExprKind::Call(cname, cargs) if self.direct_inout_fns.contains_key(&cname.text) => {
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
        let Some(PreparedDirectInout {
            callee,
            returns_unit,
            pre,
            arg_vals,
            io_places,
        }) = self.prepare_statement_inout(&inner, cname, cargs)
        else {
            return false;
        };
        let call = format!("{callee}({})", arg_vals.join(", "));
        emitln!(out, "{indent}do");
        out.push_str(&pre);
        if !returns_unit && self.all_simple_places(&io_places, None) {
            emitln!(out, "{inner}local _c: boolean");
            emitln!(out, "{inner}_c, {} = {call}", simple_places_lhs(&io_places));
        } else {
            let (tmps, stores) =
                self.direct_inout_tmps_stores((!returns_unit).then_some("_c"), &io_places);
            emitln!(out, "{inner}local {} = {call}", tmps.join(", "));
            emitln!(out, "{inner}{}", stores.join("; "));
        }
        let cond_s = if neg { "(not _c)" } else { "_c" };
        let body_indent = format!("{indent}    ");
        let (yes_body, no_body) = self.with_branch_freeze(
            |this| this.scoped_block(a, &body_indent, branch_mode),
            |this| {
                if empty_else {
                    String::new()
                } else {
                    this.scoped_block(b, &body_indent, branch_mode)
                }
            },
        );
        emitln!(out, "{inner}if {cond_s} then");
        out.push_str(&yes_body);
        if !empty_else {
            emitln!(out, "{inner}else");
            out.push_str(&no_body);
        }
        emitln!(out, "{inner}end\n{indent}end");
        true
    }

    #[inline(never)]
    pub(super) fn emit_direct_inout_expr(
        &mut self,
        n: &Name,
        args: &[Expr],
        ty: Type,
    ) -> Option<String> {
        let PreparedDirectInout {
            callee,
            returns_unit,
            pre,
            arg_vals,
            io_places,
        } = self.prepare_direct_inout(" ", n, args)?;
        let ann = ty.annotation(self.applied);
        let (tmps, stores) =
            self.direct_inout_tmps_stores((!returns_unit).then_some("_r"), &io_places);
        let ret = if returns_unit { "true" } else { "_r" };
        let pre_inline = if pre.is_empty() {
            String::new()
        } else {
            format!("\n{pre} ")
        };
        let body = wrapper_body(
            "",
            &[
                &format!(
                    "local {} = {callee}({})",
                    tmps.join(", "),
                    arg_vals.join(", ")
                ),
                &stores.join("; "),
                &format!("return {ret}"),
            ],
        );
        Some(format!("(function(): {ann}{pre_inline}{body}end)()"))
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
        let Some((cname, cargs)) = extract_direct_inout_call(e) else {
            return false;
        };
        let inner = format!("{indent}  ");
        let Some(PreparedDirectInout {
            callee,
            returns_unit,
            pre,
            arg_vals,
            io_places,
        }) = self.prepare_statement_inout(&inner, cname, cargs)
        else {
            return false;
        };
        self.finish_local_decl(&n.text, is_var, is_arr);
        let ann = e.ty.unwrap().annotation(self.applied);
        let call = format!("{callee}({})", arg_vals.join(", "));
        emitln!(out, "{indent}local v_{}: {ann}", n.text);
        if !returns_unit && self.all_simple_places(&io_places, Some(&n.text)) {
            let io_lhs = simple_places_lhs(&io_places);
            emit_with_pre(out, indent, &pre, |out, ind| {
                emitln!(out, "{ind}v_{}, {io_lhs} = {call}", n.text)
            });
        } else {
            let (tmps, stores) =
                self.direct_inout_tmps_stores((!returns_unit).then_some("_r"), &io_places);
            let rhs = if returns_unit { "true" } else { "_r" };
            let stmt = format!(
                "local {} = {call}; {}; v_{} = {rhs}",
                tmps.join(", "),
                stores.join("; "),
                n.text
            );
            if pre.is_empty() {
                emitln!(out, "{indent}do {stmt} end");
            } else {
                emitln!(out, "{indent}do\n{pre}{inner}{stmt}\n{indent}end");
            }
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
        let Some((cname, cargs)) = extract_direct_inout_call(e) else {
            return false;
        };
        let inner = format!("{indent}  ");
        let Some(PreparedDirectInout {
            callee,
            returns_unit,
            pre,
            arg_vals,
            io_places,
        }) = self.prepare_statement_inout(&inner, cname, cargs)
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
        let call = format!("{callee}({})", arg_vals.join(", "));
        if !returns_unit && dst_simple && self.all_simple_places(&io_places, Some(&n.root.text)) {
            let io_lhs = simple_places_lhs(&io_places);
            emit_with_pre(out, indent, &pre, |out, ind| {
                emitln!(out, "{ind}v_{}, {io_lhs} = {call}", n.root.text)
            });
        } else {
            let (tmps, mut stores) =
                self.direct_inout_tmps_stores((!returns_unit).then_some("_r"), &io_places);
            if let Some([bx, by, bz]) = vec3_dst {
                stores.push(format!("{bx}, {by}, {bz} = _r[1], _r[2], _r[3]"));
            } else {
                stores.push(self.store(n, if returns_unit { "true" } else { "_r" }));
            }
            let stmt = format!("local {} = {call}; {}", tmps.join(", "), stores.join("; "));
            if pre.is_empty() {
                emitln!(out, "{indent}do {stmt} end");
            } else {
                emitln!(out, "{indent}do\n{pre}{inner}{stmt}\n{indent}end");
            }
        }
        true
    }

    fn prepare_statement_inout<'b>(
        &mut self,
        indent: &str,
        name: &Name,
        args: &'b [Expr],
    ) -> Option<PreparedDirectInout<'b>> {
        // Direct writeback may need one local per place plus the result.
        // Leave wide calls and argument spills in the expression's own
        // frame, even when the call occurs in a let, branch or discard.
        if self.spare_locals == 0
            || self.call_weight(name, args.len()) > outline::EXPR_CHUNK
            || (self.scalar_vec3_fns.contains_key(&name.text) && self.large_vector_tree(args))
        {
            return None;
        }
        let (_, flags) = self.direct_inout_fns.get(&name.text)?;
        if flags.iter().filter(|&&io| io).count() >= check::STATEMENT_SCRATCH
            || args
                .iter()
                .zip(flags)
                .any(|(arg, io)| !io && expr_has_inout(arg))
        {
            return None;
        }
        self.prepare_direct_inout(indent, name, args)
    }

    fn prepare_direct_inout<'b>(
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
        let boxed = scalar_sig.is_some() && self.large_vector_tree(args);
        let mut pre = String::new();
        let mut arg_vals = Vec::with_capacity(args.len() + 6);
        let mut io_places = Vec::new();
        let mut unspilled_impure = Vec::new();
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
            } else if boxed {
                let vector = scalar_sig.as_ref().unwrap().param_vec3[i];
                self.push_boxed_arg(&mut pre, indent, arg, vector, &mut arg_vals);
            } else if scalar_sig.as_ref().is_some_and(|s| s.param_vec3[i]) {
                self.push_vec3_arg(
                    &mut pre,
                    indent,
                    arg,
                    later_nested_io,
                    &mut arg_vals,
                    &mut unspilled_impure,
                );
            } else {
                self.push_scalar_arg(
                    &mut pre,
                    indent,
                    arg,
                    later_nested_io,
                    &mut arg_vals,
                    &mut unspilled_impure,
                );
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
            emitln!(
                out,
                "{indent}if not table.isfrozen(v_{name}) then table.freeze(v_{name}) end"
            );
            self.unfrozen_locals.remove(&name);
            self.frozen_locals.insert(name);
        }
    }
}

fn node_mutates_places(node: AstNode<'_>, out: &mut HashSet<String>) {
    match node {
        AstNode::Stmt(
            Statement::Assign(p, _)
            | Statement::ArraySet(p, _, _)
            | Statement::IndexSet(p, _, _)
            | Statement::MapSet(p, _, _, _)
            | Statement::MapRemove(p, _, _),
        )
        | AstNode::Expr(Expr {
            kind: ExprKind::Inout(p),
            ..
        }) => {
            out.insert(p.root.text.clone());
        }
        AstNode::Stmt(
            Statement::Var(n, _, _)
            | Statement::Let(n, _, _)
            | Statement::ForArray(n, _, _)
            | Statement::ForSet(n, _, _, _)
            | Statement::ForRange(n, _, _, _),
        ) => {
            out.insert(n.text.clone());
        }
        AstNode::Stmt(Statement::LetTuple(names, _)) => {
            out.extend(names.iter().map(|n| n.text.clone()));
        }
        AstNode::Stmt(Statement::ForMap(k, v, _, _)) => {
            out.insert(k.text.clone());
            out.insert(v.text.clone());
        }
        _ => {}
    }
}

pub(super) fn block_mutates_places(b: &Block, out: &mut HashSet<String>) {
    b.walk(|n| node_mutates_places(n, out));
}

pub(super) fn expr_mutates_places(e: &Expr, out: &mut HashSet<String>) {
    e.walk(|n| node_mutates_places(n, out));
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

fn expr_uses_name(e: &Expr, target: &str, binds_only: bool) -> bool {
    e.try_walk(|node| {
        let hit = match node {
            AstNode::Stmt(s) => match s {
                Statement::Let(n, _, _)
                | Statement::Var(n, _, _)
                | Statement::PayloadLet(n, _)
                | Statement::ForArray(n, _, _)
                | Statement::ForSet(n, _, _, _)
                | Statement::ForRange(n, _, _, _)
                | Statement::OpenScope(n, _, _) => n.text == target,
                Statement::LetTuple(ns, _) | Statement::Group { bindings: ns, .. } => {
                    ns.iter().any(|n| n.text == target)
                }
                Statement::Assign(p, _)
                | Statement::ArraySet(p, _, _)
                | Statement::IndexSet(p, _, _)
                | Statement::MapSet(p, _, _, _)
                | Statement::MapRemove(p, _, _) => !binds_only && p.root.text == target,
                Statement::If(binding, ..) => binding.as_ref().is_some_and(|n| n.text == target),
                Statement::ForMap(k, v, _, _) | Statement::Channel(k, v, _, _) => {
                    k.text == target || v.text == target
                }
                Statement::ForReceiver(n, src, _)
                | Statement::ForDrained(n, src, _)
                | Statement::MoveOwner(n, src)
                | Statement::DrainOwnerMap(n, src)
                | Statement::MoveEndpoint(n, src)
                | Statement::SenderCopy(n, src)
                | Statement::FinishQueue(n, src, _) => {
                    n.text == target || (!binds_only && src.text == target)
                }
                Statement::ForOwnerMap(k, item, map, _) => {
                    k.as_ref().is_some_and(|n| n.text == target)
                        || item.text == target
                        || (!binds_only && map.text == target)
                }
                Statement::Spawn(n, _, _)
                | Statement::Branch(n, _, _)
                | Statement::PassOwner(_, n)
                | Statement::Drain(n, _) => !binds_only && n.text == target,
                Statement::UnpackRecord(_, fields, src) => {
                    fields.iter().any(|(_, b)| b.text == target)
                        || (!binds_only && src.text == target)
                }
                Statement::Own(p, c) => !binds_only && (p.text == target || c.text == target),
                Statement::Discard(_)
                | Statement::Assert(_)
                | Statement::WhileBounded(..)
                | Statement::Defer(..) => false,
            },
            AstNode::Expr(expr) => match &expr.kind {
                ExprKind::Name(n)
                | ExprKind::ReleaseRecord(n)
                | ExprKind::MoveField(n)
                | ExprKind::MoveRecord(n)
                | ExprKind::ChannelArg(n)
                | ExprKind::ClosePayload(n)
                | ExprKind::InoutTransform(n)
                | ExprKind::OwnerMapContains(n, _, _)
                | ExprKind::OwnerMapOp(n, ..) => !binds_only && n.text == target,
                ExprKind::Inout(p) => !binds_only && p.root.text == target,
                ExprKind::IfLet(n, ..) | ExprKind::Transform(n, _) => n.text == target,
                ExprKind::EventHandler(params, _) | ExprKind::Closure(params, _) => {
                    params.iter().any(|p| p.text == target)
                }
                ExprKind::Match(_, arms) => arms
                    .iter()
                    .any(|arm| arm.bindings.iter().any(|b| b.text == target)),
                _ => false,
            },
        };
        if hit {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    })
    .is_break()
}
