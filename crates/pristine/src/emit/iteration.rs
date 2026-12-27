use super::*;

// Only statement-position exits may target a Luau loop directly. An expression
// can introduce a function, and an owning statement wraps the rest of its block
// in a cleanup callback. Unrecognized forms keep the protected lowering.
pub(super) fn plain_body(block: &Block) -> bool {
    plain_block(block, true)
}

pub(super) fn plain_block(block: &Block, allow_exit: bool) -> bool {
    let discarded = |e: &Expr| {
        if allow_exit {
            match &e.kind {
                ExprKind::LoopExit(_) => return true,
                ExprKind::Return(arg) => return arg.as_deref().is_none_or(plain_value),
                ExprKind::If(c, yes, no) | ExprKind::IfLet(_, c, yes, no) => {
                    return plain_value(c) && plain_body(yes) && plain_body(no);
                }
                ExprKind::Match(v, arms)
                    if !matches!(v.kind, ExprKind::Engine(engine::Operation::Clone, _)) =>
                {
                    return plain_value(v) && arms.iter().all(|a| plain_block(&a.body, true));
                }
                _ => {}
            }
        }
        plain_value(e)
    };
    block.value.as_deref().is_none_or(discarded)
        && block.statements.iter().all(|s| match s {
            Statement::Discard(e) => discarded(e),
            Statement::If(_, c, yes, no) => {
                plain_value(c) && plain_block(yes, allow_exit) && plain_block(no, allow_exit)
            }
            Statement::Let(_, _, e) if e.ty == Some(Type::Owner(OwnerKind::Connection)) => false,
            Statement::Let(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Var(_, _, e)
            | Statement::Assign(_, e)
            | Statement::Assert(e) => plain_value(e),
            Statement::MapSet(_, key, value, _) => plain_value(key) && plain_value(value),
            Statement::MapRemove(_, key, _) => plain_value(key),
            Statement::ArraySet(_, idx, val) => plain_value(idx) && plain_value(val),
            // A nested loop owns its body loop exits, but `Return` still targets
            // the enclosing function when checking value-position blocks (`!allow_exit`).
            Statement::ForArray(_, source, body)
            | Statement::ForSet(_, source, body, _)
            | Statement::ForMap(_, _, source, body) => {
                plain_value(source) && (allow_exit || !block_has_return(body))
            }
            Statement::ForRange(_, first, end, body)
            | Statement::WhileBounded(first, end, body) => {
                plain_value(first) && plain_value(end) && (allow_exit || !block_has_return(body))
            }
            _ => false,
        })
}

/// True when every `Return` inside `block` (including inside nested loops and lifted
/// tail/`let`/`var`/`assign` branches) can be emitted as a native Luau `return` statement
/// rather than throwing through `catch_return`.
pub(super) fn direct_return_block(block: &Block) -> bool {
    let stmt_expr = |e: &Expr| match &e.kind {
        ExprKind::LoopExit(_) => true,
        ExprKind::Return(arg) => arg.as_deref().is_none_or(plain_value),
        ExprKind::If(c, yes, no) | ExprKind::IfLet(_, c, yes, no) => {
            plain_value(c) && direct_return_block(yes) && direct_return_block(no)
        }
        ExprKind::Block(b) => direct_return_block(b),
        ExprKind::Match(v, arms)
            if !matches!(v.kind, ExprKind::Engine(engine::Operation::Clone, _)) =>
        {
            plain_value(v) && arms.iter().all(|a| direct_return_block(&a.body))
        }
        _ => plain_value(e),
    };
    block.value.as_deref().is_none_or(direct_return_value)
        && block.statements.iter().all(|s| match s {
            Statement::Discard(e) => stmt_expr(e),
            Statement::If(_, c, yes, no) => {
                plain_value(c) && direct_return_block(yes) && direct_return_block(no)
            }
            Statement::Let(_, _, e) if e.ty == Some(Type::Owner(OwnerKind::Connection)) => false,
            Statement::Let(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Var(_, _, e)
            | Statement::Assign(_, e) => direct_return_value(e),
            Statement::Assert(e) => plain_value(e),
            Statement::MapSet(_, key, value, _) => plain_value(key) && plain_value(value),
            Statement::MapRemove(_, key, _) => plain_value(key),
            Statement::ArraySet(_, idx, val) => plain_value(idx) && direct_return_value(val),
            Statement::ForArray(_, source, body)
            | Statement::ForSet(_, source, body, _)
            | Statement::ForMap(_, _, source, body) => {
                plain_value(source) && plain_body(body) && direct_return_block(body)
            }
            Statement::ForRange(_, first, end, body)
            | Statement::WhileBounded(first, end, body) => {
                plain_value(first)
                    && plain_value(end)
                    && plain_body(body)
                    && direct_return_block(body)
            }
            _ => false,
        })
}

/// A lifted default keeps up to two scratch locals live in its fallback.
/// A chain uses the bounded expression emitter instead, so a return in
/// that chain needs the enclosing function's catch_return boundary.
pub(super) fn lift_default(fallback: &Expr) -> bool {
    !matches!(fallback.kind, ExprKind::Default(..))
}

fn direct_return_value(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Return(arg) => arg.as_deref().is_none_or(plain_value),
        ExprKind::If(c, yes, no) | ExprKind::IfLet(_, c, yes, no) => {
            plain_value(c) && direct_return_block(yes) && direct_return_block(no)
        }
        ExprKind::Match(v, arms)
            if !matches!(v.kind, ExprKind::Engine(engine::Operation::Clone, _)) =>
        {
            plain_value(v) && arms.iter().all(|a| direct_return_block(&a.body))
        }
        ExprKind::Block(b) => direct_return_block(b),
        ExprKind::Default(a, b) if lift_default(b) => plain_value(a) && direct_return_value(b),
        _ => plain_value(e),
    }
}

fn plain_value(e: &Expr) -> bool {
    use ExprKind::*;
    match &e.kind {
        Int(_) | Number(_) | Bool(_) | String(_) | Name(_) | Unit | Inout(_) | FunctionValue(_)
        | EmptyMap | EmptySet | RobloxEnum(..) | Asset(..) | Scene(_) | Closure(..)
        | EventHandler(..) | Transform(..) => true,
        Not(x)
        | Neg(x)
        | BitNot(x)
        | Field(x, _)
        | CheckedPayload(x)
        | ExtractOption(x)
        | NumericUnary(_, x)
        | ConstructionBound(_, _, x)
        | OptionBlock(x)
        | JsonEncode(x)
        | JsonDecode(_, _, x, _)
        | RobloxPropertyRead(x, ..) => plain_value(x),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b)
        | RobloxPropertyWrite(a, _, _, b) => plain_value(a) && plain_value(b),
        Array(args)
        | Tuple(args)
        | Call(_, args)
        | Bracket(_, args)
        | Engine(_, args)
        | Parallel(_, args)
        | Variant(_, args)
        | Instantiate(_, _, _, args)
        | Primitive(_, args)
        | MathOp(_, args)
        | StringOp(_, args) => args.iter().all(plain_value),
        Method(base, _, args) | Invoke(base, args) => {
            plain_value(base) && args.iter().all(plain_value)
        }
        Construct(_, _, fields, base) => {
            fields.iter().all(|(_, v)| plain_value(v)) && base.as_deref().is_none_or(plain_value)
        }
        Block(b) => plain_block(b, false),
        If(c, yes, no) | IfLet(_, c, yes, no) => {
            plain_value(c) && plain_block(yes, false) && plain_block(no, false)
        }
        Match(value, arms) => {
            plain_value(value) && arms.iter().all(|a| plain_block(&a.body, false))
        }
        _ => false,
    }
}

pub(super) fn block_has_return(block: &Block) -> bool {
    block_has_ctrl(block, false)
}

pub(super) fn block_has_try(block: &Block) -> bool {
    block_has_ctrl(block, true)
}

fn block_has_ctrl(block: &Block, look_for_try: bool) -> bool {
    block
        .value
        .as_deref()
        .is_some_and(|e| expr_has_ctrl(e, look_for_try))
        || block.statements.iter().any(|s| {
            !matches!(
                s,
                Statement::Spawn(..) | Statement::Branch(..) | Statement::Group { .. }
            ) && s
                .try_for_each_child(|c| {
                    check_child(
                        c,
                        |e| expr_has_ctrl(e, look_for_try),
                        |b| block_has_ctrl(b, look_for_try),
                    )
                })
                .is_break()
        })
}

fn expr_has_ctrl(e: &Expr, look_for_try: bool) -> bool {
    use ExprKind::*;
    match &e.kind {
        Return(_) if !look_for_try => true,
        Try(_) if look_for_try => true,
        Closure(..) | EventHandler(..) | Transform(..) | Realm(RealmExpr::Register(_)) => false,
        Realm(RealmExpr::Submit(owner, ..)) => expr_has_ctrl(owner, look_for_try),
        _ => e
            .try_for_each_child(|c| {
                check_child(
                    c,
                    |x| expr_has_ctrl(x, look_for_try),
                    |b| block_has_ctrl(b, look_for_try),
                )
            })
            .is_break(),
    }
}
