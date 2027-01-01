use super::*;

enum MathInput {
    Literal,
    Infer,
    DefaultInt,
}

impl Checker {
    pub(super) fn roblox_enum_path<'a>(
        &self,
        e: &'a Expr,
        locals: &Locals,
    ) -> Option<(&'a Name, &'a Name)> {
        let ExprKind::Field(base, item) = &e.kind else {
            return None;
        };
        let ExprKind::Field(root, family) = &base.kind else {
            return None;
        };
        let ExprKind::Name(n) = &root.kind else {
            return None;
        };
        (n.text == "Enum"
            && !locals.types.contains_key(&n.text)
            && !self.constants.contains_key(&n.text))
        .then_some((family, item))
    }

    // Use the same evidence before and after a builtin Call is rewritten.
    // In particular, max(abs(x), abs(y)) needs the inner operands' types.
    fn math_anchor(&self, op: numeric::MathOp, args: &[Expr], locals: &Locals) -> Option<Type> {
        match op {
            numeric::MathOp::Atan2 | numeric::MathOp::Pi | numeric::MathOp::Noise => {
                Some(Type::Number)
            }
            _ => args
                .iter()
                .filter_map(|a| self.anchor(a, locals).map(Type::unrefined))
                .find(|t| matches!(t, Type::Int | Type::Number)),
        }
    }

    // With no static anchor, only literal arithmetic can wait for a later
    // operand. An unresolved generic call may still need the default int hint.
    fn math_input(&self, e: &Expr, locals: &Locals) -> MathInput {
        use MathInput::*;
        match &e.kind {
            ExprKind::Int(_) => Literal,
            ExprKind::Neg(a) => self.math_input(a, locals),
            ExprKind::Bin(Op::Add | Op::Sub | Op::Mul, a, b) => match self.math_input(a, locals) {
                Literal => self.math_input(b, locals),
                input => input,
            },
            ExprKind::Call(n, _) if locals.types.contains_key(&n.text) => Infer,
            ExprKind::Call(n, _) if self.has_function(&n.text) => DefaultInt,
            ExprKind::Call(n, args)
                if numeric::MathOp::named(&n.text).is_some_and(|op| op.arity() == args.len()) =>
            {
                if args
                    .iter()
                    .all(|arg| matches!(self.math_input(arg, locals), Literal))
                {
                    Literal
                } else {
                    Infer
                }
            }
            ExprKind::Engine(..)
            | ExprKind::Method(..)
            | ExprKind::Field(..)
            | ExprKind::Invoke(..)
            | ExprKind::Instantiate(..) => Infer,
            _ => DefaultInt,
        }
    }

    fn math_arguments(
        &mut self,
        op: numeric::MathOp,
        args: &mut [Expr],
        locals: &Locals,
        hint: Option<Type>,
    ) -> Result<Type> {
        let mut target = hint
            .map(Type::unrefined)
            .filter(|t| matches!(t, Type::Int | Type::Number))
            .or_else(|| self.math_anchor(op, args, locals));
        let mut deferred = 0;
        let mut fallback = None;
        if target.is_none() {
            for arg in args.iter() {
                match self.math_input(arg, locals) {
                    MathInput::Literal => deferred += 1,
                    MathInput::Infer => break,
                    MathInput::DefaultInt => {
                        fallback = Some(Type::Int);
                        break;
                    }
                }
            }
        }
        let (literals, rest) = args.split_at_mut(deferred);
        for arg in rest.iter_mut().chain(literals) {
            let actual = self.expr(arg, locals, target.or(fallback))?.unrefined();
            let expected = *target.get_or_insert(if actual == Type::Number {
                Type::Number
            } else {
                Type::Int
            });
            matches_type(actual, expected, arg.span)?;
        }
        Ok(target.unwrap_or(Type::Int))
    }

    pub(super) fn anchor(&self, e: &Expr, locals: &Locals) -> Option<Type> {
        if let Some((family, _)) = self.roblox_enum_path(e, locals) {
            return spatial::Kind::enum_family(&family.text).map(Type::Spatial);
        }
        match &e.kind {
            ExprKind::MoveField(..)
            | ExprKind::PackRecord(..)
            | ExprKind::MoveRecord(..)
            | ExprKind::ReleaseRecord(..)
            | ExprKind::OwnerMapNew
            | ExprKind::OwnerMapContains(..)
            | ExprKind::OwnerMapOp(..)
            | ExprKind::TransferredToken(..)
            | ExprKind::ClosePayload(..)
            | ExprKind::CheckedPayload(..)
            | ExprKind::ChannelArg(..)
            | ExprKind::ChannelOp(..) => e.ty,
            ExprKind::RemoteEvent(_, _, remote::Op::SendTo, _) => Some(Type::Unit),
            ExprKind::RemoteEvent(..) => Some(Type::Owner(OwnerKind::Connection)),
            ExprKind::RemoteSend(..)
            | ExprKind::Sleep(_)
            | ExprKind::LoopExit(_)
            | ExprKind::Unit => Some(Type::Unit),
            ExprKind::ProfileScope(_, body) => self.anchor(body, locals),
            ExprKind::Engine(op, _) => handles::number_signature(*op).map(|_| Type::Number),
            ExprKind::UiBuilder
            | ExprKind::Realm(..)
            | ExprKind::EventHandler(..)
            | ExprKind::Closure(..)
            | ExprKind::Parallel(..)
            | ExprKind::Invoke(..)
            | ExprKind::Signal(..)
            | ExprKind::FunctionValue(..)
            | ExprKind::Rebind(..)
            | ExprKind::Method(..)
            | ExprKind::Instantiate(..)
            | ExprKind::Array(_)
            | ExprKind::ArrayRepeat(..)
            | ExprKind::Return(_)
            | ExprKind::Inout(_) => None,
            ExprKind::Try(v) => match Applied::of(self.anchor(v, locals)?, &self.applied)? {
                Applied::Result(ok, _) => Some(ok),
                _ => None,
            },
            ExprKind::ConstructionBound(b, ..) => Some(Type::Refined(*b)),
            ExprKind::Atom(..)
            | ExprKind::InoutTransform(_)
            | ExprKind::Transform(..)
            | ExprKind::EmptySet
            | ExprKind::Variant(..)
            | ExprKind::Tuple(_)
            | ExprKind::EmptyMap => None,
            ExprKind::ExtractOption(base) => {
                match Applied::of(self.anchor(base, locals)?, &self.applied)? {
                    Applied::Option(v) => Some(v),
                    _ => None,
                }
            }
            ExprKind::MapGet(base, ..) | ExprKind::ArrayGet(base, ..) => {
                match Applied::of(self.anchor(base, locals)?, &self.applied)? {
                    Applied::Map(_, v) | Applied::Array(v) => Some(v),
                    _ => None,
                }
            }
            ExprKind::MapContains(..) => Some(Type::Bool),
            ExprKind::MapOptionGet(..) => e.ty,
            ExprKind::Int(_) => None,
            ExprKind::Number(_) => Some(Type::Number),
            ExprKind::NumericUnary(op, _) => Some(op.types().1),
            ExprKind::MathOp(op, args) => self.math_anchor(*op, args, locals),
            ExprKind::StringOp(op, args) => op.fixed_result().or_else(|| {
                matches!(op, strings::Op::AsciiLower)
                    .then(|| args.first().and_then(|a| self.anchor(a, locals)))
                    .flatten()
            }),
            ExprKind::JsonEncode(_) => Some(Type::String),
            ExprKind::JsonDecode(..) => None,
            ExprKind::Name(n) => locals
                .types
                .get(&n.text)
                .copied()
                .or_else(|| self.constants.get(&n.text).map(|c| c.ty)),
            ExprKind::Primitive(op, _) => Some(op.result()),
            ExprKind::Bracket(n, _) if locals.types.contains_key(&n.text) => {
                match Applied::of(locals.types[&n.text], &self.applied)? {
                    Applied::Map(_, v) | Applied::Option(v) | Applied::Array(v) => Some(v),
                    _ => None,
                }
            }
            ExprKind::Bracket(n, _) => self
                .signature(&n.text)
                .map(|s| s.result)
                .or_else(|| failure::Primitive::named(&n.text).map(|op| op.result())),
            ExprKind::Block(b) => b.value.as_ref().and_then(|v| self.anchor(v, locals)),
            ExprKind::OptionBlock(_) => None,
            ExprKind::Default(a, b) if matches!(b.kind, ExprKind::LoopExit(_)) => {
                self.anchor(a, locals)
            }
            ExprKind::Default(a, b) => self.anchor(a, locals).or_else(|| self.anchor(b, locals)),
            ExprKind::Call(n, args) => self
                .signature(&n.text)
                .filter(|s| s.type_params == 0)
                .map(|s| s.result)
                .or_else(|| {
                    if self.has_function(&n.text) || locals.types.contains_key(&n.text) {
                        return None;
                    }
                    numeric::Unary::named(&n.text)
                        .map(|op| op.types().1)
                        .or_else(|| {
                            numeric::MathOp::named(&n.text)
                                .and_then(|op| self.math_anchor(op, args, locals))
                        })
                        .or_else(|| strings::Op::named(&n.text).and_then(|op| op.fixed_result()))
                }),
            ExprKind::BitNot(a) | ExprKind::Bin(Op::Word(WordOp::Shl | WordOp::Shr), a, _) => {
                self.anchor(a, locals)
            }
            ExprKind::Neg(a) => self.anchor(a, locals).map(Type::unrefined),
            ExprKind::Bin(Op::Add | Op::Sub | Op::Word(_), a, b) => {
                self.operand_anchor(a, b, locals).map(Type::unrefined)
            }
            ExprKind::Bin(op @ (Op::Mul | Op::Div), a, b) => {
                if matches!(op, Op::Div) {
                    Some(Type::Number)
                } else {
                    self.anchor(a, locals)
                        .or_else(|| self.anchor(b, locals))
                        .map(Type::unrefined)
                }
            }
            ExprKind::If(_, a, b) | ExprKind::IfLet(_, _, a, b) => [a, b]
                .iter()
                .filter_map(|block| block.value.as_ref())
                .find_map(|value| self.anchor(value, locals)),
            ExprKind::Construct(t, ..) => Some(*t),
            ExprKind::Match(value, arms) => {
                let variants = self.variants(self.anchor(value, locals)?, value.span)?;
                self.arm_anchor(arms, &variants, locals)
            }
            ExprKind::Field(base, n) => {
                let base_ty = self.anchor(base, locals)?;
                if let Some((_, class)) = self.roblox_property_target(base_ty) {
                    return bindings::properties::lookup(class, &n.text)
                        .map(|spec| spec.ty.to_type());
                }
                self.field_type(base_ty, n, base.span).ok()
            }
            ExprKind::RobloxPropertyRead(_, _, prop) => {
                Some(bindings::properties::get(*prop).ty.to_type())
            }
            ExprKind::RobloxPropertyWrite(..) => Some(Type::Unit),
            ExprKind::Scene(scene) => Some(scene.result),
            ExprKind::RobloxEnum(kind, _) => Some(Type::Spatial(*kind)),
            ExprKind::Asset(kind, ..) => Some(Type::Asset(*kind)),
            ExprKind::String(_) => Some(Type::String),
            ExprKind::Bool(_) | ExprKind::Not(_) | ExprKind::Bin(..) => Some(Type::Bool),
        }
    }
    pub(super) fn arm_anchor(
        &self,
        arms: &[Arm],
        variants: &[(Name, Fields)],
        locals: &Locals,
    ) -> Option<Type> {
        arms.iter().find_map(|arm| {
            if arm.owner.is_none() && arm.variant.text == "_" {
                return self.anchor(arm.body.value.as_ref()?, locals);
            }
            let (_, fields) = variants.iter().find(|(n, _)| n.text == arm.variant.text)?;
            let mut scope = locals.clone();
            for (name, (_, ty)) in arm.bindings.iter().zip(fields) {
                scope.types.insert(name.text.clone(), *ty);
            }
            self.anchor(arm.body.value.as_ref()?, &scope)
        })
    }
    fn check_if_expr(
        &mut self,
        binding: Option<&Name>,
        cond: &mut Expr,
        a: &mut Block,
        b: &mut Block,
        locals: &Locals,
        hint: Option<Type>,
    ) -> Result<Type> {
        let (yes_scope, no_scope) = self.branch_scopes(binding, cond, locals)?;
        let a_ret = block_always_returns(a);
        let b_ret = block_always_returns(b);
        if a_ret && !b_ret {
            let no_ty = self.value_block(b, no_scope, hint)?;
            self.value_block(a, yes_scope, Some(no_ty))?;
            Ok(no_ty)
        } else if !a_ret && b_ret {
            let yes_ty = self.value_block(a, yes_scope, hint)?;
            self.value_block(b, no_scope, Some(yes_ty))?;
            Ok(yes_ty)
        } else {
            let branch_hint =
                hint.or_else(|| b.value.as_ref().and_then(|v| self.anchor(v, locals)));
            let yes_ty = self.value_block(a, yes_scope, branch_hint)?;
            matches_type(self.value_block(b, no_scope, Some(yes_ty))?, yes_ty, b.span)?;
            Ok(yes_ty)
        }
    }

    pub(super) fn expr(
        &mut self,
        e: &mut Expr,
        locals: &Locals,
        hint: Option<Type>,
    ) -> Result<Type> {
        self.expr_result(e, locals, hint, false)
    }

    pub(super) fn expr_result(
        &mut self,
        e: &mut Expr,
        locals: &Locals,
        hint: Option<Type>,
        accept_connection: bool,
    ) -> Result<Type> {
        // A left-associated sum has one AST level per operand. Keep the much
        // larger call and constructor checking frame off that recursive path.
        if let ExprKind::Bin(op, a, b) = &mut e.kind {
            let ty = with_stack(|| self.binary(*op, a, b, locals, hint, e.span))?;
            return self.finish_expr(e, locals, hint, accept_connection, ty);
        }
        with_stack(|| self.nonbinary_expr(e, locals, hint, accept_connection, false))
    }

    // Generic calls and Parallel workers can know the parameter types before
    // they know the result. A caller's own type variables are already known.
    pub(super) fn infer_closure(
        &mut self,
        e: &mut Expr,
        locals: &Locals,
        hint: Option<Type>,
    ) -> Result<Type> {
        debug_assert!(matches!(e.kind, ExprKind::Closure(..)));
        with_stack(|| self.nonbinary_expr(e, locals, hint, false, true))
    }

    // Service names are contextual. Wait until local bindings are known so
    // ordinary method calls keep their meaning inside a provided test.
    fn resolve_qualified_name(&self, e: &mut Expr, locals: &Locals) -> Result<()> {
        let (base, member, args) = match &mut e.kind {
            ExprKind::Method(base, member, args) => (base, member, Some(args)),
            ExprKind::Field(base, member) => (base, member, None),
            _ => return Ok(()),
        };
        let ExprKind::Name(name) = &base.kind else {
            return Ok(());
        };
        if locals.types.contains_key(&name.text)
            || locals.endpoints.contains_key(&name.text)
            || locals.scopes.contains_key(&name.text)
            || self.constants.contains_key(&name.text)
        {
            return Ok(());
        }
        // Only local enum variants are constructible. An imported alias
        // does not expose a package's private representation.
        if let Some(&ty) = self.enum_aliases.get(&name.text) {
            let values = args
                .into_iter()
                .flat_map(std::mem::take)
                .map(|v| (None, v))
                .collect();
            e.kind = ExprKind::Construct(ty, Some(member.clone()), values, None);
            return Ok(());
        }
        if let (Some(services), Some(args)) = (&self.test_services, args) {
            use crate::providers::{Op, Service};
            if let Some(service) = Service::named(&name.text) {
                let op = Op::named(service, member)?;
                if !services.contains(&service) {
                    return Err(error(
                        "E0231",
                        name.span,
                        format!("{service:?} missing from provide"),
                    ));
                }
                e.kind = ExprKind::Engine(engine::Operation::Provider(op), std::mem::take(args));
            }
        }
        Ok(())
    }

    fn nonbinary_expr(
        &mut self,
        e: &mut Expr,
        locals: &Locals,
        hint: Option<Type>,
        accept_connection: bool,
        infer_closure_result: bool,
    ) -> Result<Type> {
        if self.test_services.is_some() || !self.enum_aliases.is_empty() {
            self.resolve_qualified_name(e, locals)?;
        }
        if let Some((family, item)) = self.roblox_enum_path(e, locals) {
            let kind = spatial::Kind::enum_family(&family.text).ok_or_else(|| {
                error(
                    "E0204",
                    family.span,
                    format!("unknown Roblox enum family {}", family.text),
                )
            })?;
            let code = kind.enum_code(&item.text).ok_or_else(|| {
                error(
                    "E0204",
                    item.span,
                    format!(
                        "unknown Roblox enum item Enum.{}.{}",
                        family.text, item.text
                    ),
                )
            })?;
            e.kind = ExprKind::RobloxEnum(kind, code);
            self.uses_roblox_enum = true;
        }
        if let ExprKind::Call(n, args) = &mut e.kind {
            if n.text == "old" && (locals.post_snapshots.is_some() || !self.has_function("old")) {
                let invalid = || {
                    error(
                        "E0241",
                        e.span,
                        "old requires a direct scalar, map or set field of an inout parameter in ensures",
                    )
                };
                let snapshots = locals.post_snapshots.as_ref().ok_or_else(invalid)?;
                let [arg] = args.as_mut_slice() else {
                    return Err(invalid());
                };
                let place = Place::from_expr(arg).ok_or_else(invalid)?;
                if place.fields.len() != 1 || !snapshots.roots.contains(&place.root.text) {
                    return Err(invalid());
                }
                let ty = self.expr(arg, locals, None)?;
                if !matches!(
                    ty,
                    Type::Int | Type::Bool | Type::Number | Type::String | Type::I32 | Type::U32
                ) && !matches!(
                    Applied::of(ty, &self.applied),
                    Some(Applied::Map(..) | Applied::Set(_))
                ) {
                    return Err(invalid());
                }
                let mut captures = snapshots.places.borrow_mut();
                let index = captures
                    .iter()
                    .position(|p| {
                        p.root.text == place.root.text && p.fields[0].text == place.fields[0].text
                    })
                    .unwrap_or_else(|| {
                        captures.push(place);
                        captures.len() - 1
                    });
                e.kind = ExprKind::Name(Name {
                    text: format!("$old{index}"),
                    span: e.span,
                });
                e.ty = Some(ty);
                return Ok(ty);
            }
        }
        if let ExprKind::Name(n) | ExprKind::Bracket(n, _) | ExprKind::Call(n, _) = &e.kind {
            if locals.forbidden_spawners.contains(&n.text) {
                return Err(
                    error("E0230", n.span, "task cannot capture its own spawner")
                        .owner(n, "capture", None),
                );
            }
        }
        match &e.kind {
            ExprKind::Name(n) | ExprKind::Call(n, _) | ExprKind::Bracket(n, _)
                if locals.captured_places.contains(&n.text) =>
            {
                return Err(
                    error("E0230", n.span, "task cannot capture a mutable place")
                        .owner(n, "capture", None),
                );
            }
            _ => {}
        }
        if matches!(
            e.kind,
            ExprKind::MoveField(..)
                | ExprKind::PackRecord(..)
                | ExprKind::MoveRecord(..)
                | ExprKind::ReleaseRecord(..)
                | ExprKind::OwnerMapNew
                | ExprKind::OwnerMapContains(..)
                | ExprKind::OwnerMapOp(..)
        ) {
            return Ok(e.ty.unwrap());
        }
        if self.owner_map_contains(e, locals)? {
            return Ok(Type::Bool);
        }
        if let Some(ty) = self.channel_expr(e, locals)? {
            e.ty = Some(ty);
            return Ok(ty);
        }
        if let ExprKind::Call(op, args) = &e.kind {
            if matches!(op.text.as_str(), "close" | "join")
                && matches!(args.as_slice(), [arg] if self.anchor(arg, locals) == Some(Type::Realm(RealmType::AppScope)))
            {
                return Err(error(
                    "E0232",
                    op.span,
                    "only the bootstrap can drain AppScope",
                ));
            }
        }
        if let ExprKind::Name(n) = &e.kind {
            if let Some(access) = locals.arm_places.get(&n.text) {
                access.set(access.get().max(Some(Access::Read)));
            }
            if locals.endpoints.contains_key(&n.text) {
                return Err(error(
                    "E0230",
                    n.span,
                    "channel endpoint cannot be copied into a value",
                )
                .owner(n, "copy", None));
            }
            if locals.scopes.contains_key(&n.text) {
                locals.require_open(n)?;
                return Err(error("E0230", n.span, "resource owner cannot be copied")
                    .owner(n, "copy", None));
            }
        }
        if let ExprKind::Name(name) = &e.kind {
            if !locals.types.contains_key(&name.text) {
                if let Some(constant) = self.constants.get(&name.text) {
                    e.kind = constant.value.kind.clone();
                    e.ty = Some(constant.ty);
                    return Ok(constant.ty);
                }
            }
        }
        if hint.is_some_and(|t| t.is_number()) && matches!(e.kind, ExprKind::Neg(_)) {
            if let Some(value) = literal_number(e) {
                e.kind = ExprKind::Number(value);
            }
        }
        if let ExprKind::Neg(a) = &e.kind {
            if let ExprKind::Int(n) = a.kind {
                if hint != Some(Type::Number) {
                    e.kind = ExprKind::Int(-n);
                }
            }
        }
        let explicit = if let ExprKind::Instantiate(n, ts, span, args) = &mut e.kind {
            let arguments = (std::mem::take(ts), *span);
            e.kind = ExprKind::Call(n.clone(), std::mem::take(args));
            Some(arguments)
        } else {
            None
        };
        if let ExprKind::Call(name, args) = &mut e.kind {
            if !self.has_function(&name.text) && !locals.types.contains_key(&name.text) {
                if let Some((type_args, _)) = &explicit {
                    if matches!(name.text.as_str(), "json_decode" | "json_decode_strict") {
                        let strict = name.text == "json_decode_strict";
                        if type_args.len() != 1 {
                            return Err(error(
                                "E0201",
                                e.span,
                                "json_decode expects one type argument",
                            ));
                        }
                        if args.len() != 1 {
                            return Err(error(
                                "E0205",
                                e.span,
                                "json_decode expects one string argument",
                            ));
                        }
                        let (target_ty, ty_span) = type_args[0];
                        e.kind = ExprKind::JsonDecode(
                            target_ty,
                            ty_span,
                            Box::new(args.pop().unwrap()),
                            strict,
                        );
                    }
                } else if name.text == "json_encode" {
                    if args.len() != 1 {
                        return Err(error("E0205", e.span, "json_encode expects one argument"));
                    }
                    e.kind = ExprKind::JsonEncode(Box::new(args.pop().unwrap()));
                } else if let Some(op) = numeric::Unary::named(&name.text) {
                    if args.len() != 1 {
                        return Err(error(
                            "E0205",
                            e.span,
                            format!("{} expects one argument", name.text),
                        ));
                    }
                    e.kind = ExprKind::NumericUnary(op, Box::new(args.pop().unwrap()));
                } else if let Some(op) = numeric::MathOp::named(&name.text) {
                    e.kind = ExprKind::MathOp(op, std::mem::take(args));
                } else if let Some(op) = strings::Op::named(&name.text) {
                    e.kind = ExprKind::StringOp(op, std::mem::take(args));
                }
            }
        }
        let bracket = matches!(e.kind, ExprKind::Bracket(..));
        if let ExprKind::Bracket(n, args) = &mut e.kind {
            if locals.failure_depth == 0 {
                return Err(error(
                    "E0209",
                    e.span,
                    "failable operation requires a failure context",
                ));
            }
            let base = || {
                Box::new(Expr {
                    kind: ExprKind::Name(n.clone()),
                    span: n.span,
                    ty: None,
                })
            };
            match locals
                .types
                .get(&n.text)
                .and_then(|t| Applied::of(*t, &self.applied))
            {
                Some(Applied::Option(_)) => {
                    if !args.is_empty() {
                        return Err(error(
                            "E0205",
                            e.span,
                            "option extraction takes no arguments",
                        ));
                    }
                    e.kind = ExprKind::ExtractOption(base());
                }
                Some(Applied::Map(..)) => {
                    if args.len() != 1 {
                        return Err(error("E0205", e.span, "map lookup takes one key"));
                    }
                    e.kind =
                        ExprKind::MapGet(base(), Box::new(args.pop().unwrap()), Default::default());
                }
                Some(Applied::Array(_)) => {
                    if args.len() != 1 {
                        return Err(error("E0205", e.span, "array lookup takes one index"));
                    }
                    e.kind = ExprKind::ArrayGet(base(), Box::new(args.pop().unwrap()));
                }
                _ if !self.has_function(&n.text) && !locals.types.contains_key(&n.text) => {
                    if let Some(op) = failure::Primitive::named(&n.text) {
                        e.kind = ExprKind::Primitive(op, std::mem::take(args));
                    }
                }
                _ => {}
            }
        }
        // A projection reads only that path. Its base forms the address.
        let mut unrestricted;
        let locals = if let Some(place) = (!locals.loans.is_empty())
            .then(|| Place::from_expr(e))
            .flatten()
        {
            locals.available(&place, e.span)?;
            unrestricted = locals.clone();
            unrestricted.loans.clear();
            &unrestricted
        } else {
            locals
        };
        match &mut e.kind {
            ExprKind::Name(n)
                if !locals.types.contains_key(&n.text) && self.has_function(&n.text) =>
            {
                e.kind = ExprKind::FunctionValue(n.clone());
            }
            ExprKind::Call(n, args) if locals.types.contains_key(&n.text) && explicit.is_none() => {
                let base = Expr {
                    kind: ExprKind::Name(n.clone()),
                    span: n.span,
                    ty: None,
                };
                e.kind = ExprKind::Invoke(Box::new(base), std::mem::take(args));
            }
            _ => {}
        }
        if let ExprKind::Method(base, method, args) = &e.kind {
            if method.text == "await"
                && args.is_empty()
                && self.anchor(base, locals).is_some_and(|ty| {
                    matches!(Applied::of(ty, &self.applied), Some(Applied::Completion(_)))
                })
            {
                e.kind = ExprKind::Realm(RealmExpr::Await(base.clone()));
            }
        }
        if let Some(statement) = self.map_write(e, locals)? {
            // A map update is a unit expression whose write-back uses the ordinary place machinery.
            let value = Expr {
                kind: ExprKind::Unit,
                ty: Some(Type::Unit),
                span: e.span,
            };
            e.kind = ExprKind::Block(Block {
                statements: vec![statement],
                value: Some(Box::new(value)),
                span: e.span,
            });
            e.ty = Some(Type::Unit);
            return Ok(Type::Unit);
        }
        let mut rewrite = None;
        let ty = match &mut e.kind {
            ExprKind::ConstructionBound(b, _, arg) => {
                let actual = self.expr(arg, locals, Some(Type::Number))?;
                matches_type(actual, Type::Number, arg.span)?;
                Type::Refined(*b)
            }
            ExprKind::MoveField(..)
            | ExprKind::PackRecord(..)
            | ExprKind::MoveRecord(..)
            | ExprKind::ReleaseRecord(..)
            | ExprKind::OwnerMapNew
            | ExprKind::OwnerMapContains(..)
            | ExprKind::OwnerMapOp(..)
            | ExprKind::TransferredToken(..)
            | ExprKind::ClosePayload(..)
            | ExprKind::CheckedPayload(..)
            | ExprKind::ChannelArg(..)
            | ExprKind::ChannelOp(..) => unreachable!(),
            ExprKind::LoopExit(_) => {
                let outer = locals.receiver_outer.as_ref().ok_or_else(|| {
                    error(
                        "E0230",
                        e.span,
                        "loop exit requires an array, range or receiver loop",
                    )
                })?;
                if locals.endpoints.iter().any(|(n, ep)| {
                    !outer.contains(n)
                        && (ep.obligation()
                            || ep.kind == channels::Kind::Drained
                                && !ep.consumed
                                && resource::is_affine(ep.item, &self.applied, &self.declarations))
                }) || locals
                    .scopes
                    .iter()
                    .any(|(n, s)| !outer.contains(n) && *s == tasks::ScopeState::Open)
                {
                    return Err(error(
                        "E0230",
                        e.span,
                        "consume iteration owners before leaving the iteration",
                    ));
                }
                Type::Unit
            }
            ExprKind::Return(arg) => {
                let Some(expected) = self.enclosing_result else {
                    return Err(error(
                        "E0201",
                        e.span,
                        "return requires an enclosing function",
                    ));
                };
                if locals.failure_depth != 0 {
                    return Err(error(
                        "E0210",
                        e.span,
                        "failure context cannot return early",
                    ));
                }
                if resource::is_affine(expected, &self.applied, &self.declarations) {
                    return Err(error(
                        "E0232",
                        e.span,
                        "early return does not support affine return types; return from the tail expression",
                    ));
                }
                if locals.scopes.iter().any(|(n, s)| {
                    *s == tasks::ScopeState::Open
                        && locals.owner_types.get(n).is_some_and(|k| k.close_only())
                }) || locals
                    .endpoints
                    .values()
                    .any(|ep| !ep.consumed && self.contains_close_only(ep.item))
                {
                    return Err(error(
                        "E0230",
                        e.span,
                        "close or join TaskScope before returning early",
                    ));
                }
                if let Some(val) = arg {
                    let actual = self.expr(val, locals, Some(expected))?;
                    matches_type(actual, expected, val.span)?;
                } else {
                    matches_type(Type::Unit, expected, e.span)?;
                }
                self.early_returns = true;
                hint.unwrap_or(Type::Unit)
            }
            ExprKind::UiBuilder => Type::Ui(UiType::Builder),
            ExprKind::Unit => Type::Unit,
            ExprKind::ProfileScope(label, body) => {
                matches_type(
                    self.expr(label, locals, Some(Type::String))?,
                    Type::String,
                    label.span,
                )?;
                let capture = self.callback_capture(locals);
                let outer = self.context.clone();
                self.context.context = outer.context.max(Context::NoYield);
                self.context.invocation.remove(&Effect::Yields);
                self.context.invocation.remove(&Effect::Awaits);
                let result = self.enclosing_result.take();
                let checked = self.expr(body, &capture, hint);
                self.enclosing_result = result;
                self.context = outer;
                checked?
            }
            ExprKind::Realm(op) => self.realm_operation(op, locals, e.span)?,
            ExprKind::EventHandler(..) => {
                return Err(error(
                    "E0224",
                    e.span,
                    "expected handler in callback position",
                ))
            }
            ExprKind::Closure(params, body) => {
                let Some((bound_ty, target)) = hint.and_then(|t| self.callable_type(t)) else {
                    return Err(error(
                        "E0224",
                        e.span,
                        "inline closure requires an expected function type",
                    ));
                };
                if params.len() != target.params.len() {
                    return Err(error(
                        "E0224",
                        e.span,
                        format!(
                            "inline closure expects {} parameter(s), found {}",
                            target.params.len(),
                            params.len()
                        ),
                    ));
                }
                if target.effects.invocation.contains(&Effect::Fails) {
                    return Err(error(
                        "E0224",
                        e.span,
                        "inline closure requires ordinary invocation (cannot declare 'uses fails')",
                    ));
                }
                let mut capture = self.callback_capture(locals);
                capture.failure_depth = 0;
                capture.nonzero.clear();
                for (param, param_ty) in params.iter().zip(&target.params) {
                    if param.text != "_" {
                        bind(&mut capture, param, *param_ty)?;
                    }
                }
                let open_result = infer_closure_result;
                let result_hint = (!open_result).then_some(target.result);
                let saved = std::mem::replace(&mut self.context, target.effects.clone());
                let saved_res = std::mem::replace(&mut self.enclosing_result, result_hint);
                let saved_early = std::mem::replace(&mut self.early_returns, false);
                let saved_propagates = std::mem::replace(&mut self.propagates, false);
                let outer_auth = std::mem::take(&mut self.authority);
                let outer_acquires = std::mem::take(&mut self.acquires);
                let body_res = self.block(body, capture, result_hint);
                // Building a closure carries latent authority. The caller
                // charges resource acquisition when invoking the callable.
                self.record_callable(e.span, self.acquires);
                self.acquires = outer_acquires;
                let inner_auth = std::mem::replace(&mut self.authority, outer_auth);
                self.propagates = saved_propagates;
                self.early_returns = saved_early;
                self.enclosing_result = saved_res;
                self.context = saved;
                let body_opt = body_res?;
                let body_ty = if !open_result && body_opt.is_none() && block_always_returns(body) {
                    target.result
                } else {
                    body_opt.unwrap_or(Type::Unit)
                };
                if !open_result {
                    matches_type(body_ty, target.result, body.span)?;
                }
                if !inner_auth.is_subset(&target.effects.authority) {
                    return Err(error(
                        "E0224",
                        body.span,
                        "inline closure exceeds permitted callback effects",
                    ));
                }
                self.authority.extend(inner_auth);
                if open_result {
                    Applied::intern(
                        &mut self.applied,
                        Applied::Callable(Callable {
                            params: target.params,
                            result: body_ty,
                            effects: target.effects,
                        }),
                    )
                } else {
                    bound_ty
                }
            }
            ExprKind::RemoteEvent(_, request, op, args) => {
                self.remote_event(*request, *op, args, locals, e.span)?
            }
            ExprKind::RemoteSend(_, request, payload) => {
                if self.realm != packages::Realm::Client {
                    return Err(error(
                        "E0252",
                        e.span,
                        "sending a remote requires a client crate",
                    ));
                }
                let io = Effects::from([Effect::Io("remotes")]);
                let contract = EffectContract {
                    invocation: io.clone(),
                    authority: io,
                    context: Context::NoYield,
                };
                self.charge(&contract, locals, e.span)?;
                let actual = self.expr(payload, locals, Some(*request))?;
                matches_type(actual, *request, payload.span)?;
                Type::Unit
            }
            ExprKind::Sleep(seconds) => {
                self.charge(&tasks::scope_contract(), locals, e.span)?;
                if !matches!(self.expr(seconds, locals, None)?, Type::Number | Type::Int) {
                    return Err(error(
                        "E0201",
                        seconds.span,
                        "sleep requires numeric seconds",
                    ));
                }
                Type::Unit
            }
            ExprKind::Engine(op, args) => self.engine(*op, args, locals, e.span, false)?,
            ExprKind::Parallel(op, args) => {
                self.charge(&tasks::scope_contract(), locals, e.span)?;
                if args.len() != op.arity() {
                    return Err(error(
                        "E0205",
                        e.span,
                        format!(
                            "Parallel.{} expects {} arguments, found {}",
                            op.name(),
                            op.arity(),
                            args.len()
                        ),
                    ));
                }
                let mut worker_params = Vec::new();
                if op.is_map() {
                    let items_ty = self.expr(&mut args[0], locals, None)?;
                    let Some(Applied::Array(item_ty)) = Applied::of(items_ty, &self.applied) else {
                        return Err(error(
                            "E0201",
                            args[0].span,
                            format!(
                                "Parallel.{} requires an Array as its first argument",
                                op.name()
                            ),
                        ));
                    };
                    parallel::value_safe(item_ty, &self.applied, &self.declarations, args[0].span)?;
                    worker_params.push(item_ty);
                } else {
                    let count_ty = self.expr(&mut args[0], locals, Some(Type::Int))?;
                    matches_type(count_ty, Type::Int, args[0].span)?;
                    worker_params.push(Type::Int);
                }
                if op.has_shared() {
                    let shared_ty = self.expr(&mut args[1], locals, None)?;
                    parallel::value_safe(
                        shared_ty,
                        &self.applied,
                        &self.declarations,
                        args[1].span,
                    )?;
                    worker_params.push(shared_ty);
                }
                let worker_idx = args.len() - 1;
                let res_hint = hint.and_then(|h| match Applied::of(h, &self.applied) {
                    Some(Applied::Array(r)) if !generic::open(r, &self.applied) => Some(r),
                    _ => None,
                });
                let pure_contract = parallel::worker_contract();
                let worker_hint = if matches!(args[worker_idx].kind, ExprKind::Closure(..))
                    || res_hint.is_some()
                {
                    let result = res_hint.unwrap_or(Type::Param(0));
                    Some(Applied::intern(
                        &mut self.applied,
                        Applied::Callable(Callable {
                            params: worker_params.clone(),
                            result,
                            effects: pure_contract.clone(),
                        }),
                    ))
                } else {
                    None
                };
                let worker = &mut args[worker_idx];
                let worker_ty =
                    if res_hint.is_none() && matches!(worker.kind, ExprKind::Closure(..)) {
                        self.infer_closure(worker, locals, worker_hint)?
                    } else {
                        self.expr(worker, locals, worker_hint)?
                    };
                let (_, callable) = self.callable_type(worker_ty).ok_or_else(|| {
                    error(
                        "E0224",
                        args[worker_idx].span,
                        format!("Parallel.{} requires a pure worker function", op.name()),
                    )
                })?;
                if callable.params.len() != worker_params.len() {
                    return Err(error(
                        "E0224",
                        args[worker_idx].span,
                        format!(
                            "Parallel.{} worker expects {} parameter(s), found {}",
                            op.name(),
                            worker_params.len(),
                            callable.params.len()
                        ),
                    ));
                }
                for (actual, expected) in callable.params.iter().zip(&worker_params) {
                    matches_type(*actual, *expected, args[worker_idx].span)?;
                }
                callable.effects.fits(&pure_contract).map_err(|why| {
                    error(
                        "E0224",
                        args[worker_idx].span,
                        format!(
                            "Parallel.{} worker must be pure and frame-safe ({why})",
                            op.name()
                        ),
                    )
                })?;
                if self.may_acquire(&args[worker_idx], locals) {
                    return Err(error(
                        "E0224",
                        args[worker_idx].span,
                        "Parallel worker may acquire a resource or register a callback",
                    ));
                }
                parallel::value_safe(
                    callable.result,
                    &self.applied,
                    &self.declarations,
                    args[worker_idx].span,
                )?;
                match &args[worker_idx].kind {
                    ExprKind::FunctionValue(_) => {}
                    ExprKind::Closure(params, body) => {
                        for (name, &cap_ty) in &locals.types {
                            if !params.iter().any(|p| p.text == *name)
                                && super::handles::block_mentions(body, name)
                            {
                                parallel::value_safe(
                                    cap_ty,
                                    &self.applied,
                                    &self.declarations,
                                    args[worker_idx].span,
                                )?;
                            }
                        }
                        for name in locals
                            .endpoints
                            .keys()
                            .chain(locals.owner_types.keys())
                            .chain(locals.scopes.keys())
                        {
                            if !params.iter().any(|p| p.text == *name)
                                && super::handles::block_mentions(body, name)
                            {
                                return Err(error(
                                    "E0224",
                                    args[worker_idx].span,
                                    "Parallel workers cannot capture channel endpoints, owners, or scopes",
                                ));
                            }
                        }
                    }
                    _ => {
                        return Err(error(
                            "E0224",
                            args[worker_idx].span,
                            format!(
                                "Parallel.{} requires a direct pure function or inline closure",
                                op.name()
                            ),
                        ));
                    }
                }
                Applied::intern(&mut self.applied, Applied::Array(callable.result))
            }
            ExprKind::FunctionValue(n) => self.function_value(n, hint)?,
            ExprKind::Invoke(base, args) => self.indirect(base, args, locals)?,
            ExprKind::Atom(item, value) => self.new_atom(*item, value, locals, hint)?,
            ExprKind::InoutTransform(_) | ExprKind::Transform(..) => {
                return Err(error("E0201", e.span, "unexpected transformation"))
            }
            ExprKind::EmptySet => hint
                .filter(|t| matches!(Applied::of(*t, &self.applied), Some(Applied::Set(_))))
                .ok_or_else(|| error("E0201", e.span, "Set.new() needs an expected Set type"))?,
            ExprKind::Method(base, method, args)
                if matches!(&base.kind, ExprKind::Name(n)
                if n.text == "Roblox" && !locals.types.contains_key("Roblox")) =>
            {
                let (op, ty) = self.roblox_static(method, args, locals)?;
                rewrite = Some(ExprKind::Engine(
                    engine::Operation::Native(op),
                    std::mem::take(args),
                ));
                ty
            }
            ExprKind::Method(base, method, args) => {
                let base_hint = match method.text.as_str() {
                    "insert" | "remove" | "filter" | "remove_all"
                        if hint.is_some_and(|t| {
                            matches!(Applied::of(t, &self.applied), Some(Applied::Set(_)))
                        }) =>
                    {
                        hint
                    }
                    "push" | "concat" | "slice" | "sort" | "sort_by"
                        if hint.is_some_and(|t| {
                            matches!(Applied::of(t, &self.applied), Some(Applied::Array(_)))
                        }) =>
                    {
                        hint
                    }
                    _ => None,
                };
                let ty = self.expr(base, locals, base_hint)?;
                if let Type::Roblox(receiver) = ty {
                    let (op, result) = self.roblox_member(receiver, method, Some(args), locals)?;
                    let mut values = std::mem::take(args);
                    values.insert(0, *take_boxed(base));
                    rewrite = Some(ExprKind::Engine(engine::Operation::Native(op), values));
                    result
                } else if let Type::Ui(kind) = ty {
                    self.ui_method(kind, method, args, locals)?
                } else if let Some(result) = self.shared_method(ty, method, args, locals)? {
                    result
                } else if let Some(Applied::Array(item)) = Applied::of(ty, &self.applied) {
                    match method.text.as_str() {
                        "len" => {
                            self.arguments(args, &[], locals, method.span)?;
                            Type::Int
                        }
                        "get" => {
                            self.arguments(args, &[Type::Int], locals, method.span)?;
                            Applied::intern(&mut self.applied, Applied::Option(item))
                        }
                        "push" => {
                            self.arguments(args, &[item], locals, method.span)?;
                            ty
                        }
                        "concat" => {
                            self.arguments(args, &[ty], locals, method.span)?;
                            ty
                        }
                        "slice" => {
                            self.arguments(args, &[Type::Int, Type::Int], locals, method.span)?;
                            ty
                        }
                        "set" => {
                            self.arguments(args, &[Type::Int, item], locals, method.span)?;
                            Applied::intern(&mut self.applied, Applied::Option(ty))
                        }
                        "sort" => {
                            self.arguments(args, &[], locals, method.span)?;
                            if !matches!(
                                item,
                                Type::Int
                                    | Type::Number
                                    | Type::Refined(_)
                                    | Type::U32
                                    | Type::I32
                                    | Type::String
                                    | Type::Bool
                            ) {
                                return Err(error(
                                    "E0201",
                                    method.span,
                                    "sort requires an Array of scalar elements (use sort_by for records/enums)",
                                ));
                            }
                            ty
                        }
                        "sort_by" => {
                            let [cmp] = args.as_mut_slice() else {
                                return Err(error(
                                    "E0205",
                                    method.span,
                                    "sort_by requires a comparator function",
                                ));
                            };
                            let target = Callable {
                                params: vec![item, item],
                                result: Type::Int,
                                effects: EffectContract {
                                    invocation: Effects::from([Effect::Reads]),
                                    authority: Effects::from([Effect::Reads]),
                                    context: Context::NoYield,
                                },
                            };
                            let cmp_hint = matches!(cmp.kind, ExprKind::Closure(..)).then(|| {
                                let eff = if self.context.invocation.contains(&Effect::Reads) {
                                    EffectContract {
                                        invocation: target.effects.invocation.clone(),
                                        authority: target.effects.authority.clone(),
                                        context: self.context.context.max(Context::NoYield),
                                    }
                                } else {
                                    EffectContract {
                                        invocation: Effects::default(),
                                        authority: Effects::default(),
                                        context: Context::Frame,
                                    }
                                };
                                Applied::intern(
                                    &mut self.applied,
                                    Applied::Callable(Callable {
                                        params: vec![item, item],
                                        result: Type::Int,
                                        effects: eff,
                                    }),
                                )
                            });
                            let actual = self.expr(cmp, locals, cmp_hint)?;
                            let (bound, callable) =
                                self.callable_type(actual).ok_or_else(|| {
                                    error(
                                        "E0224",
                                        cmp.span,
                                        "sort_by requires a fn(T, T) -> int comparator",
                                    )
                                })?;
                            cmp.ty = Some(bound);
                            callable.fits(&target, cmp.span)?;
                            self.acquires |= self.may_acquire(cmp, locals);
                            self.charge(&callable.effects, locals, method.span)?;
                            ty
                        }
                        _ => {
                            let hint = suggest(
                                &method.text,
                                [
                                    "len", "get", "set", "push", "concat", "slice", "sort",
                                    "sort_by",
                                ],
                            );
                            return Err(error(
                                "E0205",
                                method.span,
                                with_hint(format!("unknown Array method '{}'", method.text), hint),
                            ));
                        }
                    }
                } else if let Some(Applied::Map(k, v)) = Applied::of(ty, &self.applied) {
                    match method.text.as_str() {
                        "len" => {
                            self.arguments(args, &[], locals, method.span)?;
                            Type::Int
                        }
                        "get" | "contains" => {
                            self.arguments(args, &[k], locals, method.span)?;
                            let paths = self.key_paths(k, method.span)?;
                            let receiver = take_boxed(base);
                            let key = Box::new(args.pop().unwrap());
                            if method.text == "get" {
                                rewrite = Some(ExprKind::MapOptionGet(receiver, key, paths));
                                Applied::intern(&mut self.applied, Applied::Option(v))
                            } else {
                                rewrite = Some(ExprKind::MapContains(receiver, key, paths));
                                Type::Bool
                            }
                        }
                        _ => {
                            let hint =
                                suggest(&method.text, ["len", "get", "contains", "set", "remove"]);
                            return Err(error(
                                "E0205",
                                method.span,
                                with_hint(format!("unknown Map method '{}'", method.text), hint),
                            ));
                        }
                    }
                } else if let Some((target, class)) = self.roblox_property_target(ty) {
                    let Some(prop_name) = method.text.strip_prefix("set").filter(|s| !s.is_empty())
                    else {
                        return Err(error(
                            "E0205",
                            method.span,
                            format!(
                                "unknown method '{}' on Roblox {} handle",
                                method.text, class
                            ),
                        ));
                    };
                    let spec = self.lookup_roblox_property(class, prop_name, method.span, true)?;
                    let value_ty = spec.ty.to_type();
                    self.arguments(args, &[value_ty], locals, method.span)?;
                    self.charge(
                        &EffectContract {
                            invocation: Effects::from([Effect::Writes]),
                            authority: Effects::from([Effect::Writes]),
                            context: Context::NoYield,
                        },
                        locals,
                        method.span,
                    )?;
                    if spec.ty.needs_spatial() {
                        self.uses_roblox_enum = true;
                    }
                    rewrite = Some(ExprKind::RobloxPropertyWrite(
                        take_boxed(base),
                        target,
                        spec.id,
                        Box::new(args.pop().unwrap()),
                    ));
                    Type::Unit
                } else {
                    return Err(error(
                        "E0205",
                        method.span,
                        format!("unknown method '{}'", method.text),
                    ));
                }
            }
            ExprKind::Signal(name, op, ty, args) => self.signal(name, *op, *ty, args, locals)?,
            ExprKind::Rebind(_) => unreachable!(),
            ExprKind::Instantiate(..) => unreachable!(),
            ExprKind::Array(items) => {
                let mut element = match hint.and_then(|t| Applied::of(t, &self.applied)) {
                    Some(Applied::Array(t)) => Some(t),
                    _ => None,
                };
                for item in items {
                    let actual = self.expr(item, locals, element)?;
                    if let Some(t) = element {
                        matches_type(actual, t, item.span)?;
                    }
                    element = Some(actual);
                }
                let t = element
                    .ok_or_else(|| error("E0201", e.span, "empty array needs an element type"))?;
                Applied::intern(&mut self.applied, Applied::Array(t))
            }
            ExprKind::ArrayRepeat(value, count) => {
                let element = match hint.and_then(|t| Applied::of(t, &self.applied)) {
                    Some(Applied::Array(t)) => Some(t),
                    _ => None,
                };
                let actual = self.expr(value, locals, element)?;
                if let Some(t) = element {
                    matches_type(actual, t, value.span)?;
                }
                matches_type(
                    self.expr(count, locals, Some(Type::Int))?,
                    Type::Int,
                    count.span,
                )?;
                Applied::intern(&mut self.applied, Applied::Array(actual))
            }
            ExprKind::ExtractOption(base) => {
                if locals.failure_depth == 0 {
                    return Err(error(
                        "E0209",
                        e.span,
                        "option extraction requires a failure context",
                    ));
                }
                let ty = self.expr(base, locals, None)?;
                let Some(Applied::Option(t)) = Applied::of(ty, &self.applied) else {
                    return Err(error("E0201", base.span, "expected Option"));
                };
                t
            }
            ExprKind::EmptyMap => hint
                .filter(|t| matches!(Applied::of(*t, &self.applied), Some(Applied::Map(..))))
                .ok_or_else(|| error("E0201", e.span, "Map.new() requires an expected Map type"))?,
            ExprKind::MapGet(base, key, paths) => {
                if locals.failure_depth == 0 {
                    return Err(error(
                        "E0209",
                        e.span,
                        "indexed lookup requires a failure context",
                    ));
                }
                let ty = self.expr(base, locals, None)?;
                match Applied::of(ty, &self.applied) {
                    Some(Applied::Map(k, v)) => {
                        *paths = self.key_paths(k, key.span)?;
                        matches_type(self.expr(key, locals, Some(k))?, k, key.span)?;
                        v
                    }
                    Some(Applied::Array(item)) => {
                        matches_type(
                            self.expr(key, locals, Some(Type::Int))?,
                            Type::Int,
                            key.span,
                        )?;
                        rewrite = Some(ExprKind::ArrayGet(take_boxed(base), take_boxed(key)));
                        item
                    }
                    _ => return Err(error("E0201", base.span, "lookup requires a map or array")),
                }
            }
            ExprKind::ArrayGet(base, index) => {
                if locals.failure_depth == 0 {
                    return Err(error(
                        "E0209",
                        e.span,
                        "array lookup requires a failure context",
                    ));
                }
                let ty = self.expr(base, locals, None)?;
                let Some(Applied::Array(item)) = Applied::of(ty, &self.applied) else {
                    return Err(error("E0201", base.span, "lookup requires an array"));
                };
                matches_type(
                    self.expr(index, locals, Some(Type::Int))?,
                    Type::Int,
                    index.span,
                )?;
                item
            }
            ExprKind::MapContains(..) | ExprKind::MapOptionGet(..) => unreachable!(),
            ExprKind::Tuple(fields) => {
                let hints = match hint.and_then(|t| Applied::of(t, &self.applied)) {
                    Some(Applied::Tuple(ts)) => ts,
                    _ => Vec::new(),
                };
                let ts = fields
                    .iter_mut()
                    .enumerate()
                    .map(|(i, f)| self.expr(f, locals, hints.get(i).copied()))
                    .collect::<Result<Vec<_>>>()?;
                Applied::intern(&mut self.applied, Applied::Tuple(ts))
            }
            ExprKind::Inout(_) => {
                return Err(error("E0213", e.span, "inout requires an inout parameter"))
            }
            ExprKind::Try(v) => {
                let operand = self.expr(v, locals, None)?;
                let Some(Applied::Result(ok, err)) = Applied::of(operand, &self.applied) else {
                    return Err(error("E0201", v.span, "try expects a Result"));
                };
                let Some(Applied::Result(_, target)) = self
                    .enclosing_result
                    .and_then(|t| Applied::of(t, &self.applied))
                else {
                    return Err(error(
                        "E0201",
                        e.span,
                        "try requires a Result-returning function",
                    ));
                };
                matches_type(err, target, v.span)?;
                self.propagates = true;
                ok
            }
            ExprKind::Variant(name, args) => {
                let tag = name.text.as_str();
                if args.len() != usize::from(tag != "None") {
                    return Err(error("E0205", e.span, "wrong constructor arity"));
                }
                let shape = hint.and_then(|t| Applied::of(t, &self.applied));
                let payload = match (tag, shape) {
                    ("Some" | "None", Some(Applied::Option(t))) => Some(t),
                    ("Ok", Some(Applied::Result(t, _))) | ("Err", Some(Applied::Result(_, t))) => {
                        Some(t)
                    }
                    ("Some", None) if hint.is_none() => None,
                    _ => {
                        return Err(error(
                            "E0201",
                            e.span,
                            "constructor requires a matching Option or Result type",
                        ))
                    }
                };
                if let Some(arg) = args.first_mut() {
                    let actual = self.expr(arg, locals, payload)?;
                    if let Some(expected) = payload {
                        matches_type(actual, expected, arg.span)?;
                    }
                    hint.unwrap_or_else(|| {
                        Applied::intern(&mut self.applied, Applied::Option(actual))
                    })
                } else {
                    hint.unwrap()
                }
            }
            ExprKind::Primitive(op, args) => {
                if locals.failure_depth == 0 {
                    return Err(error(
                        "E0209",
                        e.span,
                        "failable operation requires a failure context",
                    ));
                }
                self.arguments(args, op.params(), locals, e.span)?;
                op.result()
            }
            ExprKind::OptionBlock(body) => {
                let payload = match hint.and_then(|t| Applied::of(t, &self.applied)) {
                    Some(Applied::Option(inner)) => Some(inner),
                    _ => None,
                };
                let inner = self.expr(body, &locals.speculative(), payload)?;
                Applied::intern(&mut self.applied, Applied::Option(inner))
            }
            ExprKind::Block(b) => self.value_block(b, locals.clone(), hint)?,
            ExprKind::Default(a, b) if matches!(b.kind, ExprKind::LoopExit(_)) => {
                // Check the exit's loop and ownership obligations. Only success produces a value.
                let ty = self.expr(a, &locals.speculative(), hint)?;
                self.expr(b, locals, None)?;
                ty
            }
            ExprKind::Default(a, b) => {
                let ty = self.expr(
                    a,
                    &locals.speculative(),
                    hint.or_else(|| self.anchor(b, locals)),
                )?;
                matches_type(self.expr(b, locals, Some(ty))?, ty, b.span)?;
                ty
            }
            ExprKind::IfLet(n, init, a, b) => {
                self.check_if_expr(Some(n), init, a, b, locals, hint)?
            }
            ExprKind::Int(n) => {
                let ty = hint
                    .filter(|t| t.is_number() || matches!(t, Type::Int | Type::I32 | Type::U32))
                    .unwrap_or(Type::Int);
                if matches!(ty, Type::Refined(bounds) if !bounds.contains(*n as f64)) {
                    return Err(error(
                        "E0101",
                        e.span,
                        "literal outside refinement interval",
                    ));
                }
                if (ty == Type::I32 && i32::try_from(*n).is_err())
                    || (ty == Type::U32 && u32::try_from(*n).is_err())
                {
                    return Err(error(
                        "E0101",
                        e.span,
                        format!("integer literal outside {ty:?} range"),
                    ));
                }
                ty
            }
            ExprKind::Construct(t, variant, args, base) => {
                let Type::Nominal(id) = t else { unreachable!() };
                let shape = &self.declarations[id].shape;
                let fields = match (shape, variant) {
                    (Shape::Record(fs), None) => fs,
                    (Shape::Enum(vs), Some(n)) => {
                        &vs.iter()
                            .find(|v| v.0.text == n.text)
                            .ok_or_else(|| error("E0204", n.span, "unknown variant"))?
                            .1
                    }
                    _ => return Err(error("E0201", e.span, "invalid constructor")),
                }
                .clone();
                let mut seen = HashSet::new();
                for (i, (field, arg)) in args.iter_mut().enumerate() {
                    let (declared, ty) = if let Some(n) = field {
                        if !seen.insert(n.text.clone()) {
                            return Err(error("E0202", n.span, "duplicate field"));
                        }
                        fields
                            .iter()
                            .find(|f| f.0.text == n.text)
                            .ok_or_else(|| error("E0204", n.span, "unknown field"))?
                    } else {
                        fields
                            .get(i)
                            .ok_or_else(|| error("E0205", arg.span, "extra payload"))?
                    };
                    let ty = *ty;
                    let actual = self.expr(arg, locals, Some(ty))?;
                    if let Type::Refined(bounds) = ty {
                        if actual != ty && actual.unrefined() == Type::Number {
                            let inner = std::mem::replace(&mut arg.kind, ExprKind::Unit);
                            let operand = Expr {
                                kind: inner,
                                ty: Some(actual),
                                span: arg.span,
                            };
                            arg.kind = ExprKind::ConstructionBound(
                                bounds,
                                declared.text.clone(),
                                Box::new(operand),
                            );
                            arg.span = e.span;
                            arg.ty = Some(ty);
                            continue;
                        }
                    }
                    matches_type(actual, ty, arg.span)?;
                }
                if let Some(b) = base {
                    matches_type(self.expr(b, locals, Some(*t))?, *t, b.span)?;
                } else if args.len() != fields.len() {
                    return Err(error("E0205", e.span, "missing constructor fields"));
                }
                *t
            }
            ExprKind::Field(base, n) => {
                let t = self.expr(base, locals, None)?;
                if let Type::Roblox(receiver) = t {
                    let (op, result) = self.roblox_member(receiver, n, None, locals)?;
                    rewrite = Some(ExprKind::Engine(
                        engine::Operation::Native(op),
                        vec![*take_boxed(base)],
                    ));
                    result
                } else if let Some((target, class)) = self.roblox_property_target(t) {
                    let spec = self.lookup_roblox_property(class, &n.text, n.span, false)?;
                    self.charge(
                        &EffectContract {
                            invocation: Effects::from([Effect::Reads]),
                            authority: Effects::from([Effect::Reads]),
                            context: Context::NoYield,
                        },
                        locals,
                        n.span,
                    )?;
                    if spec.ty.needs_spatial() {
                        self.uses_roblox_enum = true;
                    }
                    rewrite = Some(ExprKind::RobloxPropertyRead(
                        take_boxed(base),
                        target,
                        spec.id,
                    ));
                    spec.ty.to_type()
                } else {
                    self.field_type(t, n, base.span)?
                }
            }
            ExprKind::RobloxPropertyRead(..) | ExprKind::RobloxPropertyWrite(..) => unreachable!(),
            ExprKind::Match(value, arms) => {
                let t = if let ExprKind::Realm(RealmExpr::Submit(owner, body, _, moved)) =
                    &mut value.kind
                {
                    let t = match value.ty {
                        Some(t) => t,
                        None => self.submission(owner, body, arms, locals, &[], moved)?,
                    };
                    value.ty = Some(t);
                    t
                } else if let ExprKind::Engine(engine::Operation::Clone, args) = &mut value.kind {
                    handles::check_clone_arms(arms, value.span)?;
                    let t =
                        self.engine(engine::Operation::Clone, args, locals, value.span, true)?;
                    value.ty = Some(t);
                    t
                } else {
                    // A lifted subject is assigned into an already live
                    // local. Nested subjects need one such slot per level.
                    let mut subject = locals.clone();
                    subject.reserve_slots(1, value.span)?;
                    self.expr(value, &subject, None)?
                };
                let vs = self
                    .variants(t, value.span)
                    .ok_or_else(|| error("E0201", value.span, "expected enum, Option or Result"))?;
                let mut seen = HashSet::new();
                let mut has_wildcard = false;
                let hint = hint.or_else(|| self.arm_anchor(arms, &vs, locals));
                let mut result = None;
                let total_arms = arms.len();
                for (arm_idx, arm) in arms.iter_mut().enumerate() {
                    let n = &arm.variant;
                    let is_wildcard = arm.owner.is_none() && n.text == "_";
                    let mut scope = locals.clone();
                    scope.reserve_slots(1, n.span)?;
                    if is_wildcard {
                        if arm_idx + 1 != total_arms {
                            return Err(error(
                                "E0204",
                                n.span,
                                "wildcard arm must be last in match",
                            ));
                        }
                        if !arm.bindings.is_empty() {
                            return Err(error("E0205", n.span, "wildcard arm cannot bind fields"));
                        }
                        for (vname, vfields) in &vs {
                            if seen.contains(&vname.text) {
                                continue;
                            }
                            if vfields.iter().any(|(_, ty)| {
                                resource::is_affine(*ty, &self.applied, &self.declarations)
                                    || matches!(ty, Type::Realm(RealmType::Work))
                            }) {
                                return Err(error(
                                    "E0230",
                                    n.span,
                                    "wildcard arm cannot discard affine resource payload",
                                ));
                            }
                        }
                        has_wildcard = true;
                    } else {
                        if let Some(owner) = arm.owner {
                            matches_type(owner, t, n.span)?;
                        }
                        let fs = &vs
                            .iter()
                            .find(|v| v.0.text == n.text)
                            .ok_or_else(|| error("E0204", n.span, "unknown variant"))?
                            .1;
                        if !seen.insert(n.text.clone()) {
                            return Err(error("E0202", n.span, "duplicate arm"));
                        }
                        if fs.len() != arm.bindings.len() {
                            return Err(error("E0205", n.span, "wrong pattern arity"));
                        }
                        for (b, (_, ty)) in arm.bindings.iter().zip(fs) {
                            if b.text == "_" {
                                if resource::is_affine(*ty, &self.applied, &self.declarations)
                                    || matches!(ty, Type::Realm(RealmType::Work))
                                {
                                    return Err(error(
                                        "E0230",
                                        b.span,
                                        "cannot discard affine resource in pattern",
                                    ));
                                }
                                continue;
                            }
                            bind(&mut scope, b, *ty)?;
                        }
                    }
                    let arm_returns = block_always_returns(&arm.body);
                    if arm.body.value.is_none()
                        && !arm_returns
                        && result.or(hint).is_none_or(|t| t == Type::Unit)
                    {
                        arm.body.value = Some(Box::new(Expr {
                            kind: ExprKind::Unit,
                            span: arm.body.span,
                            ty: None,
                        }));
                    }
                    let ty = self.value_block(&mut arm.body, scope, result.or(hint))?;
                    if !arm_returns {
                        if let Some(r) = result {
                            matches_type(ty, r, arm.body.span)?;
                        }
                        result = Some(ty);
                    }
                }
                if !has_wildcard && seen.len() != vs.len() {
                    return Err(error("E0208", e.span, "missing match arm"));
                }
                if total_arms == 0 {
                    return Err(error("E0208", e.span, "empty match"));
                }
                result.or(hint).unwrap_or(Type::Unit)
            }
            ExprKind::NumericUnary(op, arg) => {
                let (input, result) = op.types();
                matches_type(self.expr(arg, locals, Some(input))?, input, arg.span)?;
                result
            }
            ExprKind::MathOp(op, args) => {
                let expected = op.arity();
                if args.len() != expected {
                    return Err(error(
                        "E0205",
                        e.span,
                        format!("expected {expected} arguments, found {}", args.len()),
                    ));
                }
                match op {
                    numeric::MathOp::Pi => Type::Number,
                    numeric::MathOp::Atan2 | numeric::MathOp::Noise => {
                        for arg in args.iter_mut() {
                            matches_type(
                                self.expr(arg, locals, Some(Type::Number))?,
                                Type::Number,
                                arg.span,
                            )?;
                        }
                        Type::Number
                    }
                    numeric::MathOp::Abs
                    | numeric::MathOp::Sign
                    | numeric::MathOp::Min
                    | numeric::MathOp::Max
                    | numeric::MathOp::Clamp => self.math_arguments(*op, args, locals, hint)?,
                }
            }
            ExprKind::JsonEncode(arg) => {
                let arg_ty = self.expr(arg, locals, None)?;
                json_codec::validate_type(arg_ty, &self.applied, &self.declarations, arg.span)?;
                Type::String
            }
            ExprKind::JsonDecode(target_ty, ty_span, arg, _) => {
                let actual = self.expr(arg, locals, Some(Type::String))?;
                matches_type(actual, Type::String, arg.span)?;
                json_codec::validate_type(*target_ty, &self.applied, &self.declarations, *ty_span)?;
                Applied::intern(&mut self.applied, Applied::Result(*target_ty, Type::String))
            }
            ExprKind::StringOp(op, args) => {
                if matches!(op, strings::Op::AsciiLower) {
                    if args.len() != 1 {
                        return Err(error(
                            "E0205",
                            e.span,
                            format!("expected 1 arguments, found {}", args.len()),
                        ));
                    }
                    let expected = hint.filter(|t| matches!(t, Type::String | Type::Bytes));
                    let ty = self.expr(&mut args[0], locals, expected)?;
                    match ty {
                        Type::String => {
                            *op = strings::Op::AsciiLowerStr;
                            Type::String
                        }
                        Type::Bytes => Type::Bytes,
                        _ => {
                            return Err(error(
                                "E0201",
                                args[0].span,
                                "ascii_lower expects string or bytes",
                            ));
                        }
                    }
                } else {
                    let (params, result) = op.signature(&mut self.applied);
                    self.arguments(args, &params, locals, e.span)?;
                    result
                }
            }
            ExprKind::Number(n) => {
                let ty = hint.filter(|t| t.is_number()).unwrap_or(Type::Number);
                if matches!(ty, Type::Refined(bounds) if !bounds.contains(*n)) {
                    return Err(error(
                        "E0101",
                        e.span,
                        "literal outside refinement interval",
                    ));
                }
                ty
            }
            ExprKind::Scene(scene) => {
                scene.check(self.realm, e.span)?;
                scene.result
            }
            ExprKind::RobloxEnum(kind, _) => Type::Spatial(*kind),
            ExprKind::Asset(kind, ..) => Type::Asset(*kind),
            ExprKind::String(_) => Type::String,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Name(n) => *locals.types.get(&n.text).ok_or_else(|| {
                if self.leading_minus_refs.contains(&n.span.start) {
                    return error(
                        "E0204",
                        n.span,
                        format!(
                            "unknown binding '{}'. The leading '-' continues the initializer as subtraction. \
                             Use 'return -...' or end the initializer with ';'.",
                            n.text
                        ),
                    );
                }
                let hint = suggest(
                    &n.text,
                    locals
                        .types
                        .keys()
                        .chain(self.constants.keys())
                        .chain(self.functions.keys())
                        .map(String::as_str),
                );
                error(
                    "E0204",
                    n.span,
                    with_hint(format!("unknown binding '{}'", n.text), hint),
                )
            })?,
            ExprKind::Call(n, args) | ExprKind::Bracket(n, args) => {
                if locals.types.contains_key(&n.text) {
                    return Err(error("E0205", n.span, "scalar binding is not callable"));
                }
                const BUILTINS: &[&str] = &[
                    "concat",
                    "byte_len",
                    "ascii_lower",
                    "int_text",
                    "bool_text",
                    "str_contains",
                    "starts_with",
                    "ends_with",
                    "str_trim",
                    "str_slice",
                    "str_split",
                    "str_replace",
                    "str_join",
                    "as_bytes",
                    "bytes_len",
                    "bytes_concat",
                    "bytes_slice",
                    "json_encode",
                    "json_decode",
                    "json_decode_strict",
                    "abs",
                    "sign",
                    "min",
                    "max",
                    "clamp",
                    "sin",
                    "cos",
                    "atan",
                    "atan2",
                    "noise",
                    "rad",
                    "pi",
                    "low_u32",
                    "u32_to_int",
                    "low_i32",
                    "i32_to_int",
                    "to_number",
                    "div_floor",
                    "mod",
                    "checked_mul",
                    "pow",
                    "sqrt",
                    "ln",
                    "log10",
                    "exp",
                    "asin",
                    "acos",
                    "tan",
                    "deg",
                    "lerp",
                    "floor",
                    "round",
                    "trunc",
                    "parse_number",
                    "format_fixed",
                    "number_text",
                ];
                let sig = self.lookup_function(n, BUILTINS)?;
                if bracket != sig.effects.invocation.contains(&Effect::Fails) {
                    return Err(error(
                        "E0209",
                        e.span,
                        if sig.effects.invocation.contains(&Effect::Fails) {
                            "failable function requires a bracket call"
                        } else {
                            "ordinary function requires a parenthesized call"
                        },
                    ));
                }
                if sig.params.len() != args.len() {
                    return Err(error(
                        "E0205",
                        e.span,
                        format!(
                            "expected {} arguments, found {}",
                            sig.params.len(),
                            args.len()
                        ),
                    ));
                }
                let mut sig = self.ready_signature(n)?;
                self.acquires |= sig.acquires;
                n.text.clone_from(&sig.symbol);

                let mut scope = locals.clone();
                for (arg, required) in args.iter_mut().zip(&sig.inout) {
                    if let ExprKind::Inout(place) = &arg.kind {
                        if !required {
                            return Err(error("E0213", arg.span, "unexpected inout argument"));
                        }
                        scope.available(place, arg.span)?;
                        arg.ty = Some(self.writable_place(place, locals)?);
                        scope.loans.push(place.clone());
                    } else if *required {
                        return Err(error("E0213", arg.span, "expected explicit inout argument"));
                    }
                }
                let resolved = self.instantiate(&mut sig, explicit, args, hint, &scope, e.span)?;
                for (arg, t) in args.iter_mut().zip(sig.params) {
                    let actual = match arg.ty {
                        Some(t) => t,
                        None => self.expr(arg, &scope, Some(t))?,
                    };
                    if actual != t {
                        if let (Some((actual_ty, src)), Some(target)) =
                            (self.callable_type(actual), Callable::of(t, &self.applied))
                        {
                            // A borrowed slot must accept every callable the callee can write back.
                            if matches!(arg.kind, ExprKind::Inout(_)) {
                                return Err(error(
                                    "E0201",
                                    arg.span,
                                    "inout callable must match the parameter type and effects exactly",
                                ));
                            }
                            src.fits(&target, arg.span)?;
                            rebind_callable(arg, actual_ty);
                            arg.ty = Some(t);
                            continue;
                        }
                    }
                    matches_type(actual, t, arg.span)?;
                }
                self.charge(&sig.effects, locals, n.span)?;
                if sig.specialize {
                    // Preserve inferred arguments until all project packages are linked.
                    rewrite = Some(ExprKind::Instantiate(
                        n.clone(),
                        resolved.into_iter().map(|ty| (ty, e.span)).collect(),
                        e.span,
                        std::mem::take(args),
                    ));
                }
                sig.result
            }
            ExprKind::Neg(a) => {
                let ty = self.expr(a, locals, hint)?;
                if !ty.is_number() && !matches!(ty, Type::Int | Type::I32 | Type::U32) {
                    return Err(
                        error("E0201", a.span, "expected numeric operand").with_facts(
                            DiagnosticFacts::TypeMismatch {
                                expected: "numeric".into(),
                                actual: self.source_type(ty),
                            },
                        ),
                    );
                }
                ty.unrefined()
            }
            ExprKind::BitNot(a) => self.word_operand(a, locals, hint)?,
            ExprKind::Not(a) => {
                matches_type(self.expr(a, locals, None)?, Type::Bool, a.span)?;
                Type::Bool
            }
            ExprKind::Bin(..) => unreachable!("checked in expr_result"),
            ExprKind::If(c, a, b) => self.check_if_expr(None, c, a, b, locals, hint)?,
        };
        if let Some(kind) = rewrite {
            e.kind = kind;
        }
        self.finish_expr(e, locals, hint, accept_connection, ty)
    }

    fn finish_expr(
        &self,
        e: &mut Expr,
        locals: &Locals,
        hint: Option<Type>,
        accept_connection: bool,
        mut ty: Type,
    ) -> Result<Type> {
        if resource::is_affine(ty, &self.applied, &self.declarations) {
            let transfers_connection = accept_connection
                && ty == Type::Owner(OwnerKind::Connection)
                && locals.failure_depth == 0
                && matches!(
                    e.kind,
                    ExprKind::RemoteEvent(..)
                        | ExprKind::Signal(_, SignalOp::Connect, ..)
                        | ExprKind::Call(..)
                        | ExprKind::Instantiate(..)
                        | ExprKind::Invoke(..)
                        | ExprKind::Method(..)
                        | ExprKind::Engine(..)
                );
            if !transfers_connection && ty != Type::Engine(HandleClass::OwnedInstance) {
                return Err(error(
                    "E0232",
                    e.span,
                    "resource value requires a consuming operation",
                )
                .ownership("unconsumed"));
            }
        }
        Applied::check_array_depth(ty, &self.applied, e.span)?;
        if !generic::supported(ty, &self.applied) {
            return Err(error(
                "E0201",
                e.span,
                "unsupported open generic representation",
            ));
        }
        if let Some(want) = hint.filter(|want| *want != ty && !generic::open(*want, &self.applied))
        {
            if let (Some((actual_ty, actual)), Some(target)) =
                (self.callable_type(ty), Callable::of(want, &self.applied))
            {
                actual.fits(&target, e.span)?;
                rebind_callable(e, actual_ty);
                ty = want;
            }
        }
        e.ty = Some(ty);
        // Widen a by-value read. Inout places and callable signatures stay invariant.
        Ok(if hint == Some(Type::Number) {
            ty.unrefined()
        } else {
            ty
        })
    }
}
