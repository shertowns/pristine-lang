use super::*;
use bindings::api::Access;
use bindings::native::Op as NativeOp;
use strings::luau_literal as quote;

impl Emitter<'_> {
    // The tags keep Luau calls small. All names originate in the validated
    // catalog. Optionality is preserved even in non-final tuple slots.
    fn native_tag(&self, ty: Type) -> String {
        match ty {
            Type::Unit => ":unit".into(),
            Type::Bool => ":bool".into(),
            Type::String => ":string".into(),
            Type::Bytes => ":bytes".into(),
            Type::Int => ":int".into(),
            Type::Number => ":number".into(),
            Type::Owner(OwnerKind::Connection) => ":connection".into(),
            Type::Roblox(t) => format!("@{}", t.name()),
            Type::Spatial(k) if k.is_enum() => format!("#{}", k.name()),
            Type::Spatial(k) => format!(":{}", k.name()),
            Type::Applied(id) => match &self.applied[id] {
                Applied::Option(inner) => format!("?{}", self.native_tag(*inner)),
                Applied::Array(_) => ":Instances".into(),
                _ => unreachable!("checked native ABI"),
            },
            _ => unreachable!("checked native type {ty:?}"),
        }
    }

    fn native_tags(&self, params: &[Type]) -> String {
        let tags = params
            .iter()
            .map(|t| quote(&self.native_tag(*t)))
            .collect::<Vec<_>>()
            .join(",");
        format!("{{{tags}}}")
    }

    fn native_return(&self, ty: Type) -> (String, Option<usize>) {
        if let Type::Applied(id) = ty {
            if let Applied::Tuple(fields) = &self.applied[id] {
                return (self.native_tags(fields), Some(id));
            }
        }
        (quote(&self.native_tag(ty)), None)
    }

    fn native_arg(&self, ty: Type, value: &str) -> String {
        match ty {
            Type::Spatial(_) | Type::Applied(_) => {
                format!(
                    "engine.native.toNative({}, {value})",
                    quote(&self.native_tag(ty))
                )
            }
            Type::Roblox(t) if t.name() == "Variant" => format!("({value}).value"),
            _ => value.to_owned(),
        }
    }

    pub(super) fn emit_native(&mut self, op: NativeOp, args: &[Expr], result: Type) -> String {
        if matches!(op, NativeOp::Function | NativeOp::TypedFunction) {
            let handler = self.without_vec3_pre(|this| this.emit_handler(&args[0]));
            if op == NativeOp::TypedFunction {
                let signature = Callable::of(args[0].ty.unwrap(), self.applied).unwrap();
                let kinds = self.native_tags(&signature.params);
                let ret = self.native_return(signature.result).0;
                return format!("engine.native.typedCallback({kinds}, {ret}, {handler})");
            }
            return format!("engine.native.callback({handler})");
        }
        if op == NativeOp::SignalConnect {
            let recv = self.expr(&args[0]);
            let handler = self.without_vec3_pre(|this| this.emit_handler(&args[1]));
            return format!("task_state.connection(engine.native.signal({recv}, {handler}))");
        }
        if let NativeOp::Access(slot, mode @ (Access::Connect | Access::Install)) = op {
            let handler = &args[1];
            let recv = self.expr(&args[0]);
            let signature = Callable::of(handler.ty.unwrap(), self.applied).unwrap();
            let kinds = self.native_tags(&signature.params);
            let ret = if mode == Access::Install {
                format!("{}, ", self.native_return(signature.result).0)
            } else {
                String::new()
            };
            let callback = self.without_vec3_pre(|this| this.emit_handler(handler));
            return format!(
                "task_state.connection(engine.native.{}({recv}, {}, {kinds}, {ret}{callback}))",
                mode.name(),
                quote(&slot.member().name)
            );
        }
        let values = self.emit_exprs_ordered(args);
        let arg = |i: usize| self.native_arg(args[i].ty.unwrap(), &values[i]);
        match op {
            NativeOp::Game => "engine.native.game()".into(),
            NativeOp::SignalWait => format!(
                "engine.native.yielding({}, \"Wait\", \"@Tuple\")",
                values[0]
            ),
            NativeOp::Connected => format!(
                "engine.native.read({}, \"Connected\", \":bool\")",
                values[0]
            ),
            NativeOp::Disconnect => format!(
                "engine.native.call({}, \"Disconnect\", \":unit\")",
                values[0]
            ),
            NativeOp::Function | NativeOp::TypedFunction | NativeOp::SignalConnect => {
                unreachable!()
            }
            NativeOp::New(class) => format!("engine.native.new({})", quote(class.name())),
            NativeOp::PhysicalProperties => {
                let joined = (0..args.len()).map(arg).collect::<Vec<_>>().join(", ");
                format!("engine.native.physicalProperties({joined})")
            }
            NativeOp::PhysicalField(field) => format!(
                "engine.native.read({}, {}, \":number\")",
                values[0],
                quote(field)
            ),
            NativeOp::NewIn(class) => format!(
                "engine.native.newIn({}, {})",
                values[0],
                quote(class.name())
            ),
            NativeOp::CloneIn => format!("engine.native.cloneIn({}, {})", values[0], values[1]),
            NativeOp::GetService(class) => {
                format!("engine.native.getService({})", quote(class.name()))
            }
            NativeOp::Cast(class) => {
                format!("engine.native.cast({}, {})", arg(0), quote(class.name()))
            }
            NativeOp::FromHandle => {
                let Type::Engine(class) = args[0].ty.unwrap() else {
                    unreachable!()
                };
                format!(
                    "engine.native.borrow(engine.propRaw({}, {}))",
                    values[0],
                    quote(class.name())
                )
            }
            NativeOp::Pack(kind) => {
                let joined = (0..args.len()).map(arg).collect::<Vec<_>>().join(", ");
                match kind.name() {
                    "Dictionary" => format!("engine.native.dictionary({joined})"),
                    "Array" => format!("engine.native.array({joined})"),
                    "Tuple" => format!("table.pack({joined})"),
                    "Variant" => format!("engine.native.variant({joined})"),
                    _ => unreachable!(),
                }
            }
            NativeOp::Len => {
                if matches!(args[0].ty, Some(Type::Roblox(t)) if t.name()=="Tuple") {
                    format!("({}).n", values[0])
                } else {
                    format!("(#({}))", values[0])
                }
            }
            NativeOp::Get => {
                let offset = if args[1].ty == Some(Type::Int) {
                    " + 1"
                } else {
                    ""
                };
                format!(
                    "engine.native.variant(rawget({}, {}{}))",
                    values[0], values[1], offset
                )
            }
            NativeOp::Unbox => {
                let Type::Applied(id) = result else {
                    unreachable!()
                };
                let Applied::Option(ty) = self.applied[id] else {
                    unreachable!()
                };
                format!(
                    "engine.native.unbox({}, {})",
                    values[0],
                    quote(&self.native_tag(ty))
                )
            }
            NativeOp::Access(slot, mode) => {
                let m = slot.member();
                let raw = &values[0];
                let member = quote(&m.name);
                match mode {
                    Access::Write => format!("engine.native.write({raw}, {member}, {})", arg(1)),
                    Access::Read => format!(
                        "engine.native.read({raw}, {member}, {})",
                        quote(&self.native_tag(result))
                    ),
                    Access::Call => {
                        if m.render_binding(slot.owner()) {
                            return format!(
                                "task_state.connection(engine.native.render({raw}, {}, {}, {}))",
                                arg(1),
                                arg(2),
                                arg(3)
                            );
                        }
                        if m.render_unbinding(slot.owner()) {
                            return format!("engine.native.unbindRender({raw}, {})", arg(1));
                        }
                        if slot.owner() == "Instance" && args.len() == 1 && !m.yields() {
                            if matches!(m.name.as_str(), "Destroy" | "destroy")
                                && result == Type::Unit
                            {
                                return format!("engine.native.destroy({raw})");
                            }
                            if m.name == "ClearAllChildren" && result == Type::Unit {
                                return format!("engine.native.destroy({raw}, true)");
                            }
                            if matches!(m.name.as_str(), "Clone" | "clone")
                                && m.returns.len() == 1
                                && m.returns[0].name == "Instance"
                            {
                                return format!("engine.native.clone({raw})");
                            }
                        }
                        let (ret, tuple) = self.native_return(result);
                        let method = if m.yields() { "yielding" } else { "call" };
                        let mut call = format!("engine.native.{method}({raw}, {member}, {ret}");
                        for i in 1..args.len() {
                            call.push_str(", ");
                            if m.variadic()
                                && i >= m.parameters.len()
                                && i == args.len() - 1
                                && matches!(args[i].ty,Some(Type::Roblox(t)) if t.name()=="Tuple")
                            {
                                write!(call, "engine.native.unpack({})", values[i]).unwrap();
                            } else {
                                call.push_str(&arg(i));
                            }
                        }
                        call.push(')');
                        if m.returns_connection() {
                            format!("task_state.connection({call})")
                        } else if let Some(i) = tuple.filter(|_| self.needs_seal(result)) {
                            format!("seal(-{}, {call})", i + 1)
                        } else {
                            call
                        }
                    }
                    Access::Install | Access::Connect => unreachable!(),
                }
            }
        }
    }
}
