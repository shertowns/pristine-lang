use super::*;

impl Checker {
    pub(super) fn ui_method(
        &mut self,
        receiver: UiType,
        op: &Name,
        args: &mut [Expr],
        locals: &Locals,
    ) -> Result<Type> {
        use UiType::*;
        let view = Type::Ui(View);
        let (params, result): (&[Type], _) = match (receiver, op.text.as_str()) {
            (Builder, "row" | "column") => (&[], view),
            (Builder, "text") => (&[Type::String], view),
            (Builder, "surface") => (&[], Type::Ui(Surface)),
            (View, "child") => (&[Type::Ui(View)], view),
            (View, "on_input") => {
                let [handler] = args else {
                    return Err(error("E0205", op.span, "on_input requires a handler"));
                };
                let effects = Effects::from([Effect::Writes]);
                let ty = Applied::intern(
                    &mut self.applied,
                    Applied::Callable(Callable {
                        params: vec![],
                        result: Type::Unit,
                        slot: None,
                        effects: EffectContract {
                            context: Context::NoYield,
                            invocation: effects.clone(),
                            authority: effects.clone(),
                        },
                    }),
                );
                matches_type(self.expr(handler, locals, Some(ty))?, ty, handler.span)?;
                self.authority.extend(effects);
                return Ok(view);
            }
            (View, "padding") => (&[Type::Int], view),
            (Surface, "update") => (&[Type::Ui(View)], Type::Bool),
            (Surface, "mount") => (&[], Type::Owner(OwnerKind::Connection)),
            (View, "keyed_rows") => {
                let [items, key, render] = args else {
                    return Err(error(
                        "E0205",
                        op.span,
                        "keyed_rows requires items, key and view",
                    ));
                };
                let ty = self.expr(items, locals, None)?;
                let Some(Applied::Array(item)) = Applied::of(ty, &self.applied) else {
                    return Err(error("E0201", items.span, "expected an Array"));
                };
                let key_type = self.ui_callback(key, item, None, locals)?;
                if !matches!(key_type, Type::String | Type::Int) {
                    return Err(error("E0201", key.span, "UI key must be string or int"));
                }
                matches_type(
                    self.ui_callback(render, item, Some(view), locals)?,
                    view,
                    render.span,
                )?;
                return Ok(view);
            }
            _ => return Err(error("E0205", op.span, "unknown UI builder method")),
        };
        self.arguments(args, params, locals, op.span)?;
        if matches!(op.text.as_str(), "mount" | "update" | "surface") {
            self.realm_write(op.span, locals)?;
        }
        Ok(result)
    }

    fn ui_callback(
        &mut self,
        expr: &mut Expr,
        item: Type,
        expected: Option<Type>,
        locals: &Locals,
    ) -> Result<Type> {
        if let ExprKind::Transform(param, body) = &mut expr.kind {
            let contract = EffectContract {
                context: Context::NoYield.max(self.context.context),
                authority: Effects::from([Effect::Writes]),
                ..Default::default()
            };
            return self.transform_body(param, body, item, expected, locals, contract);
        }
        let ty = self.expr(expr, locals, None)?;
        let Some(callback) = Callable::of(ty, &self.applied) else {
            return Err(error(
                "E0224",
                expr.span,
                "expected a typed key or view function",
            ));
        };
        if callback.params != [item] || callback.slot.is_some() {
            return Err(error(
                "E0224",
                expr.span,
                "UI callback must accept one array element",
            ));
        }
        callback
            .effects
            .fits(&EffectContract {
                context: Context::NoYield,
                authority: Effects::from([Effect::Writes]),
                ..Default::default()
            })
            .map_err(|why| error("E0222", expr.span, why))?;
        self.charge(&callback.effects, locals, expr.span)?;
        Ok(callback.result)
    }
}
