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
            // A nested loop owns its body exits. Its bounds still belong to this loop.
            Statement::ForArray(_, source, _)
            | Statement::ForSet(_, source, _, _)
            | Statement::ForMap(_, _, source, _) => plain_value(source),
            Statement::ForRange(_, first, end, _) => plain_value(first) && plain_value(end),
            _ => false,
        })
}

fn plain_value(e: &Expr) -> bool {
    use ExprKind::*;
    match &e.kind {
        Int(_) | Number(_) | Bool(_) | String(_) | Name(_) | Unit | Inout(_) | FunctionValue(_)
        | EmptyMap | EmptySet | RobloxEnum(..) | Asset(..) | Scene(_) => true,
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
