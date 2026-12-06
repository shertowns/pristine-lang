use super::*;

impl Checker {
    fn client_contract(effects: &[Effect]) -> EffectContract {
        let invocation: Effects = effects.iter().copied().collect();
        EffectContract {
            authority: invocation.clone(),
            invocation,
            context: Context::NoYield,
        }
    }

    pub(super) fn client_op(
        &mut self,
        op: Operation,
        args: &mut [Expr],
        locals: &Locals,
        span: Span,
    ) -> Result<Option<Type>> {
        use Operation::*;
        if !op.is_client() {
            return Ok(None);
        }
        if self.realm != packages::Realm::Client {
            return Err(error(
                "E0231",
                span,
                format!("Engine.{} requires a client crate", op.name()),
            ));
        }
        let reads = Self::client_contract(&[Effect::Reads]);
        let writes = Self::client_contract(&[Effect::Writes]);
        let rw = Self::client_contract(&[Effect::Reads, Effect::Writes]);
        let inst = Type::Engine(HandleClass::Instance);
        let model = Type::Engine(HandleClass::Model);
        let humanoid = Type::Engine(HandleClass::Humanoid);
        let camera = Type::Engine(HandleClass::Camera);
        let subject = Type::Engine(HandleClass::CameraSubject);
        let textbox = Type::Engine(HandleClass::TextBox);
        let conn = Type::Owner(OwnerKind::Connection);

        let result = match op {
            LocalGui => {
                self.arguments(args, &[], locals, span)?;
                self.charge(&reads, locals, span)?;
                Applied::intern(&mut self.applied, Applied::Option(inst))
            }
            LocalUserId => {
                self.arguments(args, &[], locals, span)?;
                self.charge(&reads, locals, span)?;
                Applied::intern(&mut self.applied, Applied::Option(Type::Int))
            }
            LocalCharacter => {
                self.arguments(args, &[], locals, span)?;
                self.charge(&reads, locals, span)?;
                Applied::intern(&mut self.applied, Applied::Option(model))
            }
            LocalHumanoid => {
                self.arguments(args, &[], locals, span)?;
                self.charge(&reads, locals, span)?;
                Applied::intern(&mut self.applied, Applied::Option(humanoid))
            }
            CurrentCamera => {
                self.arguments(args, &[], locals, span)?;
                self.charge(&reads, locals, span)?;
                Applied::intern(&mut self.applied, Applied::Option(camera))
            }
            CameraSubject => {
                self.arguments(args, &[camera], locals, span)?;
                self.charge(&reads, locals, span)?;
                Applied::intern(&mut self.applied, Applied::Option(subject))
            }
            PartSubject => {
                let [part] = args else {
                    return Err(error("E0205", span, "partSubject requires one BasePart"));
                };
                match self.expr(part, locals, None)? {
                    Type::Engine(c) if c.is_base_part() => {}
                    _ => {
                        return Err(error(
                            "E0201",
                            part.span,
                            "expected a BasePart, Part, or MeshPart handle",
                        ));
                    }
                }
                self.charge(&reads, locals, span)?;
                subject
            }
            HumanoidSubject => {
                self.arguments(args, &[humanoid], locals, span)?;
                self.charge(&reads, locals, span)?;
                subject
            }
            SetCameraSubject => {
                self.arguments(args, &[camera, subject], locals, span)?;
                self.charge(&writes, locals, span)?;
                Type::Unit
            }
            FollowCameraSubject => {
                self.acquires = true;
                self.arguments(args, &[subject], locals, span)?;
                self.charge(&rw, locals, span)?;
                conn
            }
            OnActivated | OnMouseButton1Down | OnMouseButton1Up => {
                let [gui, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        format!("{} requires a GuiButton and handler", op.name()),
                    ));
                };
                match self.expr(gui, locals, None)? {
                    Type::Engine(c) if c.is_gui_button() => {}
                    _ => {
                        return Err(error(
                            "E0201",
                            gui.span,
                            "expected a GuiButton, TextButton, or ImageButton handle",
                        ));
                    }
                }
                self.check_client_subscription(handler, vec![], locals, span)?
            }
            OnMouseEnter | OnMouseLeave => {
                let [gui, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        format!("{} requires a GuiObject and handler", op.name()),
                    ));
                };
                match self.expr(gui, locals, None)? {
                    Type::Engine(c) if c.is_gui_object() => {}
                    _ => {
                        return Err(error(
                            "E0201",
                            gui.span,
                            "expected a GuiObject handle",
                        ));
                    }
                }
                self.check_client_subscription(handler, vec![], locals, span)?
            }
            OnTextChanged => {
                let [box_arg, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "onTextChanged requires a TextBox and handler",
                    ));
                };
                matches_type(self.expr(box_arg, locals, Some(textbox))?, textbox, box_arg.span)?;
                self.check_client_subscription(handler, vec![Type::String], locals, span)?
            }
            OnFocusLost => {
                let [box_arg, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "onFocusLost requires a TextBox and handler",
                    ));
                };
                matches_type(self.expr(box_arg, locals, Some(textbox))?, textbox, box_arg.span)?;
                self.check_client_subscription(handler, vec![Type::Bool], locals, span)?
            }
            OnCameraChanged => {
                let [handler] = args else {
                    return Err(error("E0205", span, "onCameraChanged requires a handler"));
                };
                self.check_client_subscription(handler, vec![], locals, span)?
            }
            OnChildrenChanged => {
                let [parent, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "onChildrenChanged requires an Instance and handler",
                    ));
                };
                match self.expr(parent, locals, None)? {
                    Type::Engine(c) if c.is_instance_like() => {}
                    _ => {
                        return Err(error(
                            "E0201",
                            parent.span,
                            "expected an Instance handle",
                        ));
                    }
                }
                self.check_client_subscription(handler, vec![], locals, span)?
            }
            OnInputBegan | OnInputEnded => {
                let [handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        format!("{} requires a handler", op.name()),
                    ));
                };
                self.check_client_subscription(
                    handler,
                    vec![Type::String, Type::String, Type::Bool],
                    locals,
                    span,
                )?
            }
            _ => unreachable!(),
        };
        Ok(Some(result))
    }

    fn check_client_subscription(
        &mut self,
        handler: &mut Expr,
        params: Vec<Type>,
        locals: &Locals,
        span: Span,
    ) -> Result<Type> {
        self.acquires = true;
        let rw = Self::client_contract(&[Effect::Reads, Effect::Writes]);
        let target = Callable {
            params,
            result: Type::Unit,
            effects: Self::event_callback_contract(Context::NoYield),
        };
        let mut contract = rw;
        contract.authority.extend(self.handler(handler, &target, locals)?);
        self.charge(&contract, locals, span)?;
        Ok(Type::Owner(OwnerKind::Connection))
    }
}
