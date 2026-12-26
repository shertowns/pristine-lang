//! Keep generated Luau expressions within each function's register,
//! upvalue and type-checking budgets. Only helper definitions move.
//! Arguments, failures and writes stay at their original evaluation sites.
use super::*;

pub(super) const EXPR_CHUNK: usize = 24;
const MAX_OUTLINE_INPUTS: usize = 32;

// Start multiline returns on their own line. A continuation after a nested
// closure's `end` otherwise appears to start to the left of the statement.
fn return_body(value: &str) -> String {
    if value.contains('\n') {
        format!("\n  return {}\n", value.replace('\n', "\n  "))
    } else {
        format!(" return {value} ")
    }
}

#[derive(Default)]
pub(super) struct Outlines {
    depth: usize,
    // Reserve a slot before rendering the body, which may outline more
    // functions. Definitions are then appended in dependency order.
    helpers: usize,
    // Work in this helper only. A balanced tree can capture hundreds of
    // distinct inputs without reaching the register-depth limit.
    nodes: usize,
    // Read-only locals at an outlined call site. Their declarations
    // stay in the block or callback that binds them.
    bindings: Vec<(String, Type)>,
    definitions: String,
    // At high capture counts, sibling closures are arguments to the
    // wrapper. They share this table of callable dependencies.
    siblings: Option<String>,
}

impl Outlines {
    pub(super) fn active(&self) -> bool {
        self.depth != 0
    }
}

impl Emitter<'_> {
    pub(super) fn with_block_outline<R>(
        &mut self,
        b: &Block,
        render: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if !self.outlined.active() {
            return render(self);
        }
        if !self.can_share_outline(b) {
            return self.with_expression_scope(render);
        }
        let start = self.outlined.bindings.len();
        let body = render(self);
        self.outlined.bindings.truncate(start);
        body
    }

    // Only the tail can refer to every declaration. Give initializers
    // fresh scopes and resume the enclosing expression for the tail.
    pub(super) fn suspend_outline_for_statements(&mut self, b: &Block) -> Option<Outlines> {
        (self.outlined.active() && !b.statements.is_empty())
            .then(|| std::mem::take(&mut self.outlined))
    }

    pub(super) fn resume_outline_for_tail(&mut self, parent: Option<Outlines>, b: &Block) {
        if let Some(mut outlines) = parent {
            for s in &b.statements {
                if let Statement::Let(name, _, e) | Statement::Var(name, _, e) = s {
                    outlines
                        .bindings
                        .push((format!("v_{}", name.text), e.ty.unwrap()));
                }
            }
            self.outlined = outlines;
        }
    }

    // A tail that can still mutate a local must keep its helpers in the
    // same lexical scope. Constants and read-only scalar locals can travel
    // as parameters. Keep owners and additional control-flow bindings local.
    fn can_share_outline(&self, b: &Block) -> bool {
        let Some(tail) = b.value.as_deref() else {
            return false;
        };
        if self.outlined.bindings.len() + b.statements.len() > MAX_OUTLINE_INPUTS
            || self.is_liftable_value(tail, true)
        {
            return false;
        }
        let mut writes = None;
        b.statements.iter().all(|s| match s {
            Statement::Assert(_) | Statement::Assign(..) => true,
            Statement::Let(_, _, e) | Statement::Var(_, _, e) => {
                if let Statement::Var(n, ..) = s {
                    let changed = writes.get_or_insert_with(|| {
                        let mut names = HashSet::new();
                        stmt::expr_mutates_places(tail, &mut names);
                        names
                    });
                    if changed.contains(&n.text) {
                        return false;
                    }
                }
                matches!(
                    e.ty,
                    Some(
                        Type::Unit
                            | Type::Bool
                            | Type::Int
                            | Type::Number
                            | Type::Refined(_)
                            | Type::I32
                            | Type::U32
                            | Type::String
                            | Type::Bytes
                    )
                )
            }
            _ => false,
        })
    }

    pub(super) fn with_expression_scope<R>(&mut self, render: impl FnOnce(&mut Self) -> R) -> R {
        if self.outlined.depth == 0 {
            return render(self);
        }
        let outer = std::mem::take(&mut self.outlined);
        let value = render(self);
        self.outlined = outer;
        value
    }

    // Definitions can move outside the binding scope if each helper
    // receives the values it needs from the original point of use.
    pub(super) fn with_outline_inputs<'b, R>(
        &mut self,
        inputs: impl IntoIterator<Item = (&'b Name, Type)>,
        render: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if self.outlined.depth == 0 {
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
    pub(super) fn bounded_expr(
        &mut self,
        e: &Expr,
        render: impl FnOnce(&mut Self) -> String,
    ) -> String {
        const MAX_HELPERS: usize = 32;
        // Even a scalarized input takes at most three captures. Reserve
        // room for the group and the arithmetic/collection helpers.
        const MAX_CAPTURE_NODES: usize = 48;
        let depth = self.outlined.depth;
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
        if split && self.outlined.siblings.is_none() && self.outlined.helpers >= MAX_HELPERS {
            // Many deep siblings can otherwise overflow Luau's local
            // limit. Indexed siblings do not consume additional locals,
            // and a wrapper around them would capture all their inputs.
            let ty = e.ty.unwrap().annotation(self.applied);
            let body = self.with_expression_scope(|this| {
                this.with_nested_fn(|nested| nested.bounded_expr(e, render))
            });
            return format!("(function(): {ty}{}end)()", return_body(&body));
        }
        self.outlined.depth = if split { weight } else { depth + weight };
        let value = if split {
            // A wrapper which defines its helpers also captures the union
            // of their upvalues. Near Luau's 200-upvalue limit, build each
            // closure in the caller instead. Only calls cross this boundary,
            // so mutable reads, errors and short circuiting stay in order.
            if self.outlined.helpers == 0 && high_capture {
                self.outlined.siblings = Some(self.fresh_tmp());
            }
            self.outlined.helpers += 1;
            let slot = self.outlined.helpers;
            let ty = e.ty.unwrap().annotation(self.applied);
            let outer_nodes = std::mem::replace(&mut self.outlined.nodes, 1);
            let expression = self.with_nested_fn(render);
            self.outlined.nodes = outer_nodes;
            let (params, args) = self.outline_parameters(&expression);
            let body = return_body(&expression);
            if let Some(group) = &self.outlined.siblings {
                emitln!(
                    self.outlined.definitions,
                    "[{slot}] = function({params}): {ty}{body}end,"
                );
                format!("({group}[{slot}]({args}) :: {ty})")
            } else {
                let temp = self.fresh_tmp();
                emitln!(
                    self.outlined.definitions,
                    "local function {temp}({params}): {ty}{body}end"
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
        self.outlined.depth = depth;
        if depth == 0 {
            self.outlined.nodes = 0;
        }
        if depth == 0 && (wide || self.outlined.helpers != 0) {
            let outlines = std::mem::take(&mut self.outlined);
            let definitions = outlines.definitions;
            let ty = e.ty.unwrap().annotation(self.applied);
            if let Some(group) = outlines.siblings {
                let body = return_body(&value);
                return format!("(function({group}: {{any}}): {ty}{body}end)({{\n{definitions}}})");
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
}
