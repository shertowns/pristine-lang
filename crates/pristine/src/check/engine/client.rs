use super::*;

impl Checker {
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
        let inst = Type::Engine(HandleClass::Instance);
        let model = Type::Engine(HandleClass::Model);
        let humanoid = Type::Engine(HandleClass::Humanoid);
        let camera = Type::Engine(HandleClass::Camera);
        let subject = Type::Engine(HandleClass::CameraSubject);
        let textbox = Type::Engine(HandleClass::TextBox);
        let conn = Type::Owner(OwnerKind::Connection);
        let opt = |applied: &mut Vec<Applied>, t| Applied::intern(applied, Applied::Option(t));

        let result = match op {
            LocalGui | LocalUserId | LocalCharacter | LocalHumanoid | CurrentCamera
            | CameraSubject | HumanoidSubject | SetCameraSubject | FollowCameraSubject => {
                let (params, effects, ret): (&[Type], &[Effect], Type) = match op {
                    LocalGui => (&[], &[Effect::Reads], opt(&mut self.applied, inst)),
                    LocalUserId => (&[], &[Effect::Reads], opt(&mut self.applied, Type::Int)),
                    LocalCharacter => (&[], &[Effect::Reads], opt(&mut self.applied, model)),
                    LocalHumanoid => (&[], &[Effect::Reads], opt(&mut self.applied, humanoid)),
                    CurrentCamera => (&[], &[Effect::Reads], opt(&mut self.applied, camera)),
                    CameraSubject => (&[camera], &[Effect::Reads], opt(&mut self.applied, subject)),
                    HumanoidSubject => (&[humanoid], &[Effect::Reads], subject),
                    SetCameraSubject => (&[camera, subject], &[Effect::Writes], Type::Unit),
                    FollowCameraSubject => {
                        self.acquires = true;
                        (&[subject], &[Effect::Reads, Effect::Writes], conn)
                    }
                    _ => unreachable!(),
                };
                self.arguments(args, params, locals, span)?;
                self.charge_effects(effects, Context::NoYield, locals, span)?;
                ret
            }
            PartSubject => {
                let [part] = args else {
                    return Err(error("E0205", span, "partSubject requires one BasePart"));
                };
                self.check_handle_class(
                    part,
                    locals,
                    HandleClass::is_base_part,
                    "E0201",
                    "expected a BasePart, Part, or MeshPart handle",
                )?;
                self.charge_effects(&[Effect::Reads], Context::NoYield, locals, span)?;
                subject
            }
            BindAction | BindDirection => {
                let (params, handler, lost) =
                    match args {
                        [params @ .., handler, lost] if params.len() == 6 => {
                            (params, handler, Some(lost))
                        }
                        [params @ .., handler] if params.len() == 6 => (params, handler, None),
                        _ => return Err(error(
                            "E0205",
                            span,
                            "expected action configuration, handler and optional detach handler",
                        )),
                    };
                let key = Type::Spatial(crate::spatial::Kind::KeyCode);
                let keys = Applied::intern(&mut self.applied, Applied::Array(key));
                let direction = op == BindDirection;
                let other = if direction {
                    key
                } else {
                    Type::Engine(HandleClass::GuiButton)
                };
                let extra = opt(&mut self.applied, other);
                self.arguments(
                    params,
                    &[
                        Type::Realm(RealmType::Lifetime),
                        Type::String,
                        Type::Int,
                        Type::Bool,
                        keys,
                        extra,
                    ],
                    locals,
                    span,
                )?;
                for (class, member, access) in [
                    ("InputContext", "Priority", "write"),
                    ("InputContext", "Enabled", "write"),
                    ("InputContext", "Sink", "write"),
                    ("InputAction", "Type", "write"),
                    ("InputBinding", "KeyCode", "write"),
                    ("UserInputService", "GetFocusedTextBox", "call"),
                    ("UserInputService", "WindowFocused", "connect"),
                    ("UserInputService", "WindowFocusReleased", "connect"),
                    ("UserInputService", "GamepadDisconnected", "connect"),
                    ("UserInputService", "TextBoxFocused", "connect"),
                    ("UserInputService", "TextBoxFocusReleased", "connect"),
                    ("Instance", "Destroying", "connect"),
                    ("Instance", "AncestryChanged", "connect"),
                ] {
                    self.charge_binding(class, member, access, locals, span)?;
                }
                let callback = if direction {
                    self.charge_binding("InputAction", "StateChanged", "connect", locals, span)?;
                    for prop in ["Up", "Down", "Left", "Right"] {
                        self.charge_binding("InputBinding", prop, "write", locals, span)?;
                    }
                    vec![Type::Number, Type::Number]
                } else {
                    self.charge_binding("InputBinding", "UIButton", "write", locals, span)?;
                    for event in ["Pressed", "Released"] {
                        self.charge_binding("InputAction", event, "connect", locals, span)?;
                    }
                    vec![Type::Bool]
                };
                self.check_client_subscription(handler, callback, locals, span)?;
                if let Some(lost) = lost {
                    self.check_client_subscription(lost, vec![], locals, span)?;
                }
                Applied::intern(&mut self.applied, Applied::Result(Type::Unit, Type::String))
            }
            OnActivated | OnMouseButton1Down | OnMouseButton1Up => {
                let [gui, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        format!("{} requires a GuiButton and handler", op.name()),
                    ));
                };
                self.check_handle_class(
                    gui,
                    locals,
                    HandleClass::is_gui_button,
                    "E0201",
                    "expected a GuiButton, TextButton, or ImageButton handle",
                )?;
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
                self.check_handle_class(
                    gui,
                    locals,
                    HandleClass::is_gui_object,
                    "E0201",
                    "expected a GuiObject handle",
                )?;
                self.check_client_subscription(handler, vec![], locals, span)?
            }
            OnTextChanged | OnFocusLost => {
                let [box_arg, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        format!("{} requires a TextBox and handler", op.name()),
                    ));
                };
                self.check_arg(box_arg, textbox, locals)?;
                let param = if op == OnTextChanged {
                    Type::String
                } else {
                    Type::Bool
                };
                self.check_client_subscription(handler, vec![param], locals, span)?
            }
            OnChildrenChanged => {
                let [parent, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "onChildrenChanged requires an Instance and handler",
                    ));
                };
                self.check_handle_class(
                    parent,
                    locals,
                    HandleClass::is_instance_like,
                    "E0201",
                    "expected an Instance handle",
                )?;
                self.check_client_subscription(handler, vec![], locals, span)?
            }
            OnCameraChanged | OnInputBegan | OnInputEnded => {
                let [handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        format!("{} requires a handler", op.name()),
                    ));
                };
                let params = if op == OnCameraChanged {
                    vec![]
                } else {
                    vec![Type::String, Type::String, Type::Bool]
                };
                self.check_client_subscription(handler, params, locals, span)?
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
        let rw: Effects = [Effect::Reads, Effect::Writes].into();
        let target = Callable {
            params,
            result: Type::Unit,
            effects: Self::event_callback_contract(Context::NoYield),
        };
        let mut contract = EffectContract {
            authority: rw.clone(),
            invocation: rw,
            context: Context::NoYield,
        };
        contract
            .authority
            .extend(self.handler(handler, &target, locals)?);
        self.charge(&contract, locals, span)?;
        Ok(Type::Owner(OwnerKind::Connection))
    }
}
