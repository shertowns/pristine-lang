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
            Statement::ForRange(_, first, end, body) | Statement::WhileBounded(first, end, body) => {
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
            Statement::ForRange(_, first, end, body) | Statement::WhileBounded(first, end, body) => {
                plain_value(first) && plain_value(end) && plain_body(body) && direct_return_block(body)
            }
            _ => false,
        })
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
        ExprKind::Default(a, b) => plain_value(a) && direct_return_value(b),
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
        | JsonDecode(_, _, x)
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
    block.value.as_deref().is_some_and(|e| expr_has_ctrl(e, look_for_try))
        || block.statements.iter().any(|s| match s {
            Statement::Discard(e)
            | Statement::Let(_, _, e)
            | Statement::Var(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Assign(_, e)
            | Statement::Assert(e)
            | Statement::PayloadLet(_, e) => expr_has_ctrl(e, look_for_try),
            Statement::If(_, c, a, b) => {
                expr_has_ctrl(c, look_for_try)
                    || block_has_ctrl(a, look_for_try)
                    || block_has_ctrl(b, look_for_try)
            }
            Statement::MapSet(_, k, v, _) => {
                expr_has_ctrl(k, look_for_try) || expr_has_ctrl(v, look_for_try)
            }
            Statement::MapRemove(_, k, _) => expr_has_ctrl(k, look_for_try),
            Statement::ArraySet(_, i, v) | Statement::IndexSet(_, i, v) => {
                expr_has_ctrl(i, look_for_try) || expr_has_ctrl(v, look_for_try)
            }
            Statement::ForArray(_, s, body)
            | Statement::ForSet(_, s, body, _)
            | Statement::ForMap(_, _, s, body) => {
                expr_has_ctrl(s, look_for_try) || block_has_ctrl(body, look_for_try)
            }
            Statement::ForReceiver(_, _, body)
            | Statement::ForDrained(_, _, body)
            | Statement::ForOwnerMap(_, _, _, body)
            | Statement::Defer(_, body, _) => block_has_ctrl(body, look_for_try),
            Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                expr_has_ctrl(a, look_for_try)
                    || expr_has_ctrl(b, look_for_try)
                    || block_has_ctrl(body, look_for_try)
            }
            Statement::OpenScope(_, _, Some((_, args))) => {
                args.iter().any(|a| expr_has_ctrl(a, look_for_try))
            }
            _ => false,
        })
}

fn expr_has_ctrl(e: &Expr, look_for_try: bool) -> bool {
    use ExprKind::*;
    match &e.kind {
        Return(_) if !look_for_try => true,
        Try(_) if look_for_try => true,
        Closure(..) | EventHandler(..) | Transform(..) => false,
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
        | Atom(_, x)
        | Sleep(x)
        | JsonEncode(x)
        | JsonDecode(_, _, x)
        | RobloxPropertyRead(x, ..)
        | RemoteSend(_, _, x)
        | OptionBlock(x) => expr_has_ctrl(x, look_for_try),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b)
        | RobloxPropertyWrite(a, _, _, b)
        | ProfileScope(a, b) => expr_has_ctrl(a, look_for_try) || expr_has_ctrl(b, look_for_try),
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
        | Signal(_, _, _, xs) => xs.iter().any(|x| expr_has_ctrl(x, look_for_try)),
        Method(base, _, args) | Invoke(base, args) => {
            expr_has_ctrl(base, look_for_try) || args.iter().any(|a| expr_has_ctrl(a, look_for_try))
        }
        Construct(_, _, fields, base) => {
            fields.iter().any(|(_, v)| expr_has_ctrl(v, look_for_try))
                || base.as_deref().is_some_and(|b| expr_has_ctrl(b, look_for_try))
        }
        PackRecord(_, fields) => fields.iter().any(|(_, v)| expr_has_ctrl(v, look_for_try)),
        OwnerMapContains(_, k, _) => expr_has_ctrl(k, look_for_try),
        OwnerMapOp(_, _, k, _, input, limit) => {
            expr_has_ctrl(k, look_for_try)
                || input.as_deref().is_some_and(|x| expr_has_ctrl(x, look_for_try))
                || limit.as_deref().is_some_and(|x| expr_has_ctrl(x, look_for_try))
        }
        Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => expr_has_ctrl(x, look_for_try),
        If(c, a, b) | IfLet(_, c, a, b) => {
            expr_has_ctrl(c, look_for_try)
                || block_has_ctrl(a, look_for_try)
                || block_has_ctrl(b, look_for_try)
        }
        Block(b) => block_has_ctrl(b, look_for_try),
        Match(v, arms) => {
            expr_has_ctrl(v, look_for_try) || arms.iter().any(|a| block_has_ctrl(&a.body, look_for_try))
        }
        _ => false,
    }
}
