//! Some generic values need concrete representation information. For example,
//! Some(None) needs a box, and a tuple needs the caller's structural type ID.
//! Specialize only these functions, after resolving all package imports.
use super::*;
use std::collections::{HashMap, HashSet};

pub(super) fn needs_layout(ty: Type, types: &[Applied]) -> bool {
    match Applied::of(ty, types) {
        Some(Applied::Array(t)) => needs_layout(t, types),
        Some(Applied::Callable(c)) => c
            .params
            .iter()
            .chain([&c.result])
            .any(|t| needs_layout(*t, types)),
        Some(_) => generic::open(ty, types),
        None => false,
    }
}

pub(super) fn needs_instance(f: &Function, types: &[Applied]) -> bool {
    if f.type_params == 0 {
        return false;
    }
    // A data constraint is checked at a typed Pristine call site. Do not
    // export a polymorphic Luau entry that could skip that obligation.
    if f.data_bounds != generic::DataBounds::default() {
        return true;
    }
    let mut needed =
        f.params.iter().any(|(_, t)| needs_layout(*t, types)) || needs_layout(f.result, types);
    let mut check = |node| {
        if let AstNode::Expr(e) = node {
            needed |= e.ty.is_some_and(|t| needs_layout(t, types));
            if let ExprKind::Instantiate(_, args, ..) = &e.kind {
                needed |= args.iter().any(|(t, _)| generic::open(*t, types));
            }
        }
    };
    f.body.walk(&mut check);
    for contract in f.requires.iter().chain(&f.ensures) {
        contract.walk(&mut check);
    }
    needed
}

#[derive(Default)]
struct Requests {
    failable: bool,
    instances: Vec<(Vec<Type>, String)>,
}

struct Pass<'a> {
    types: &'a mut Vec<Applied>,
    requests: HashMap<String, Requests>,
    symbols: HashSet<String>,
    args: Vec<Type>,
}

// The checker already established an acyclic order. Process callers before
// callees so nested uses enqueue concrete arguments without recursive expansion.
pub(super) fn lower(module: &mut Module) -> Result<()> {
    if !module.functions.iter().any(|f| f.specialize) {
        return Ok(());
    }
    let mut pass = Pass {
        types: &mut module.applied,
        requests: module
            .functions
            .iter()
            .filter(|f| f.specialize)
            .map(|f| {
                (
                    f.name.text.clone(),
                    Requests {
                        failable: f.effects.invocation.contains(&Effect::Fails),
                        ..Default::default()
                    },
                )
            })
            .collect(),
        symbols: module
            .functions
            .iter()
            .map(|f| f.name.text.clone())
            .collect(),
        args: Vec::new(),
    };
    for test in &mut module.tests {
        pass.block(&mut test.body)?;
    }
    let mut groups: Vec<_> = std::mem::take(&mut module.functions)
        .into_iter()
        .map(|f| (None, vec![f]))
        .collect();
    for &idx in module.order.iter().rev() {
        let (original, group) = &mut groups[idx];
        if !group[0].specialize {
            pass.args.clear();
            pass.function(&mut group[0])?;
            continue;
        }
        let template = group.pop().unwrap();
        for (args, symbol) in pass.requests.remove(&template.name.text).unwrap().instances {
            pass.args = args;
            let mut f = template.clone();
            f.name.text = symbol;
            f.public = false;
            // Concrete instances are internal typed calls. They cannot be
            // exported or taken as function values under the current rules.
            f.guard_arguments = false;
            f.emission = Emission::OnUse;
            f.specialize = false;
            f.type_params = 0;
            f.bounds.clear();
            f.data_bounds = generic::DataBounds::default();
            pass.function(&mut f)?;
            group.push(f);
        }
        *original = Some(template);
    }
    let mut ranges = Vec::new();
    for (original, group) in groups {
        let first = module.functions.len();
        module.functions.extend(group);
        let range = first..module.functions.len();
        if let Some(template) = original {
            module.templates.push((range.clone(), template));
        }
        ranges.push(range);
    }
    module.order = module
        .order
        .iter()
        .flat_map(|&i| ranges[i].clone())
        .collect();
    Ok(())
}

impl Pass<'_> {
    fn ty(&mut self, t: &mut Type, span: Span) -> Result<()> {
        if !self.args.is_empty() && generic::open(*t, self.types) {
            *t = generic::substitute(*t, &self.args, self.types, span)?;
            Applied::check_array_depth(*t, self.types, span)?;
        }
        Ok(())
    }

    fn function(&mut self, f: &mut Function) -> Result<()> {
        for (name, ty) in &mut f.params {
            self.ty(ty, name.span)?;
        }
        self.ty(&mut f.result, f.name.span)?;
        for e in f.requires.iter_mut().chain(&mut f.ensures) {
            self.expr(e)?;
        }
        self.block(&mut f.body)
    }

    fn block(&mut self, b: &mut Block) -> Result<()> {
        use Statement::*;
        for stmt in &mut b.statements {
            match stmt {
                Let(name, hint, e) | Var(name, hint, e) => {
                    if let Some(t) = hint {
                        self.ty(t, name.span)?;
                    }
                    self.expr(e)?;
                }
                PayloadLet(_, e)
                | MapRemove(_, e, _)
                | LetTuple(_, e)
                | Assign(_, e)
                | Discard(e)
                | Assert(e) => self.expr(e)?,
                MapSet(_, a, b, _) | IndexSet(_, a, b) | ArraySet(_, a, b) => {
                    self.expr(a)?;
                    self.expr(b)?;
                }
                OpenScope(_, _, Some((_, args))) => self.exprs(args)?,
                ForOwnerMap(_, _, _, body)
                | ForReceiver(_, _, body)
                | ForDrained(_, _, body)
                | Spawn(_, body, _)
                | Branch(_, body, _)
                | Defer(_, body, _) => self.block(body)?,
                Group {
                    arms, types, hint, ..
                } => {
                    for t in types.iter_mut().chain(hint) {
                        self.ty(t, b.span)?;
                    }
                    for (body, _) in arms {
                        self.block(body)?;
                    }
                }
                ForArray(_, src, body) | ForSet(_, src, body, _) | ForMap(_, _, src, body) => {
                    self.expr(src)?;
                    self.block(body)?;
                }
                ForRange(_, a, b, body) | WhileBounded(a, b, body) => {
                    self.expr(a)?;
                    self.expr(b)?;
                    self.block(body)?;
                }
                If(_, c, yes, no) => {
                    self.expr(c)?;
                    self.block(yes)?;
                    self.block(no)?;
                }
                Channel(_, _, t, _) | UnpackRecord(t, ..) => self.ty(t, b.span)?,
                OpenScope(_, _, None)
                | SenderCopy(..)
                | MoveEndpoint(..)
                | DrainOwnerMap(..)
                | FinishQueue(..)
                | Own(..)
                | MoveOwner(..)
                | PassOwner(..)
                | Drain(..) => {}
            }
        }
        if let Some(e) = &mut b.value {
            self.expr(e)?;
        }
        Ok(())
    }

    fn exprs(&mut self, xs: &mut [Expr]) -> Result<()> {
        for x in xs {
            self.expr(x)?;
        }
        Ok(())
    }

    fn expr(&mut self, e: &mut Expr) -> Result<()> {
        use ExprKind::*;
        if let Some(t) = &mut e.ty {
            self.ty(t, e.span)?;
        }
        match &mut e.kind {
            Instantiate(name, types, _, xs) => {
                self.exprs(xs)?;
                let mut args = Vec::new();
                for (ty, span) in types {
                    self.ty(ty, *span)?;
                    if generic::open(*ty, self.types) {
                        return Err(error("E0201", *span, "expected concrete type arguments"));
                    }
                    args.push(*ty);
                }
                let req = self.requests.get_mut(&name.text).ok_or_else(|| {
                    error(
                        "E0201",
                        name.span,
                        "cannot specialize a recursive generic call",
                    )
                })?;
                let symbol =
                    if let Some((_, symbol)) = req.instances.iter().find(|(ts, _)| ts == &args) {
                        symbol.clone()
                    } else {
                        let mut symbol = format!("__inst_{}_{}", req.instances.len(), name.text);
                        while !self.symbols.insert(symbol.clone()) {
                            symbol.push('_');
                        }
                        req.instances.push((args, symbol.clone()));
                        symbol
                    };
                name.text = symbol;
                let call = if req.failable { Bracket } else { Call };
                e.kind = call(name.clone(), std::mem::take(xs));
            }
            JsonDecode(t, _, x, _) | RemoteSend(_, t, x) | Atom(Some(t), x) => {
                self.ty(t, e.span)?;
                self.expr(x)?;
            }
            Signal(_, _, t, xs) | RemoteEvent(_, t, _, xs) => {
                self.ty(t, e.span)?;
                self.exprs(xs)?;
            }
            ConstructionBound(_, _, x)
            | NumericUnary(_, x)
            | JsonEncode(x)
            | Sleep(x)
            | Return(Some(x))
            | CheckedPayload(x)
            | Rebind(x)
            | ExtractOption(x)
            | Atom(None, x)
            | Transform(_, x)
            | Try(x)
            | Field(x, _)
            | RobloxPropertyRead(x, ..)
            | OptionBlock(x)
            | BitNot(x)
            | Neg(x)
            | Not(x)
            | OwnerMapContains(_, x, _)
            | Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => self.expr(x)?,
            ProfileScope(a, b)
            | ArrayRepeat(a, b)
            | MapGet(a, b, _)
            | MapOptionGet(a, b, _)
            | MapContains(a, b, _)
            | ArrayGet(a, b)
            | RobloxPropertyWrite(a, _, _, b)
            | Default(a, b)
            | Bin(_, a, b) => {
                self.expr(a)?;
                self.expr(b)?;
            }
            MathOp(_, xs)
            | StringOp(_, xs)
            | Engine(_, xs)
            | Parallel(_, xs)
            | ChannelOp(_, _, xs)
            | Array(xs)
            | Tuple(xs)
            | Variant(_, xs)
            | Call(_, xs)
            | Bracket(_, xs)
            | Primitive(_, xs) => self.exprs(xs)?,
            Invoke(base, args) | Method(base, _, args) => {
                self.expr(base)?;
                self.exprs(args)?;
            }
            PackRecord(t, fields) => {
                self.ty(t, e.span)?;
                for (_, v) in fields {
                    self.expr(v)?;
                }
            }
            Construct(t, _, fields, base) => {
                self.ty(t, e.span)?;
                for (_, v) in fields {
                    self.expr(v)?;
                }
                if let Some(x) = base {
                    self.expr(x)?;
                }
            }
            OwnerMapOp(_, _, k, _, input, limit) => {
                self.expr(k)?;
                for x in input.iter_mut().chain(limit) {
                    self.expr(x)?;
                }
            }
            EventHandler(_, b) | Closure(_, b) | Block(b) | Realm(RealmExpr::Register(b)) => {
                self.block(b)?
            }
            Realm(RealmExpr::Submit(owner, body, _, _)) => {
                self.expr(owner)?;
                self.block(body)?;
            }
            If(c, a, b) | IfLet(_, c, a, b) => {
                self.expr(c)?;
                self.block(a)?;
                self.block(b)?;
            }
            Match(v, arms) => {
                self.expr(v)?;
                for arm in arms {
                    if let Some(t) = &mut arm.owner {
                        self.ty(t, arm.variant.span)?;
                    }
                    self.block(&mut arm.body)?;
                }
            }
            RobloxEnum(..)
            | Scene(_)
            | Asset(..)
            | UiBuilder
            | LoopExit(_)
            | Return(None)
            | Unit
            | TransferredToken(..)
            | ClosePayload(_)
            | MoveField(_)
            | MoveRecord(_)
            | ReleaseRecord(_)
            | OwnerMapNew
            | ChannelArg(_)
            | FunctionValue(_)
            | InoutTransform(_)
            | EmptySet
            | EmptyMap
            | Inout(_)
            | Int(_)
            | Number(_)
            | Bool(_)
            | String(_)
            | Name(_)
            | Realm(RealmExpr::Spawner(_)) => {}
        }
        Ok(())
    }
}
