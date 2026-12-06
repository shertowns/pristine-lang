use super::*;

impl Checker {
    pub(super) fn ui_method(
        &mut self,
        receiver: UiType,
        op: &Name,
        args: &mut [Expr],
        locals: &Locals,
    ) -> Result<Type> {
        use spatial::Kind;
        use UiType::*;
        let view = Type::Ui(View);
        let surface = Type::Ui(Surface);
        let (params, result): (&[Type], _) = match (receiver, op.text.as_str()) {
            (Builder, "box" | "row" | "column" | "scroll" | "canvas") => (&[], view),
            (Builder, "text" | "button" | "text_input" | "image_url") => (&[Type::String], view),
            (Builder, "image" | "image_button") => (&[Type::Asset(AssetKind::ImageAsset)], view),
            (Builder, "spacer") => (&[Type::Int, Type::Int], view),
            (Builder, "surface") => (&[], surface),
            (Builder, "surface_named") => (&[Type::String], surface),
            (View, "child") => (&[view], view),
            (View, "name" | "stroke_name" | "value") => (&[Type::String], view),
            (View, "padding" | "gap" | "z_index" | "text_size") => (&[Type::Int], view),
            (View, "padding_xy") => (&[Type::Int, Type::Int], view),
            (View, "padding_edges") => (&[Type::Int, Type::Int, Type::Int, Type::Int], view),
            (View, "size" | "position") => (&[Type::Spatial(Kind::UDim2)], view),
            (View, "anchor") => (&[Type::Spatial(Kind::Vector2)], view),
            (View, "visible" | "clips" | "text_wrapped" | "text_scaled" | "clear_on_focus") => {
                (&[Type::Bool], view)
            }
            (View, "background") => (&[Type::Spatial(Kind::Color), Type::Number], view),
            (View, "corner") => (&[Type::Spatial(Kind::UDim)], view),
            (View, "stroke") => (
                &[
                    Type::Spatial(Kind::Color),
                    Type::Number,
                    Type::Number,
                    Type::Spatial(Kind::ApplyStrokeMode),
                    Type::Spatial(Kind::BorderStrokePosition),
                ],
                view,
            ),
            (View, "rim") => {
                self.uses_roblox_enum = true;
                (
                    &[
                        Type::String,
                        Type::Spatial(Kind::Color),
                        Type::Number,
                        Type::Number,
                    ],
                    view,
                )
            }
            (View, "text_color" | "image_color") => (&[Type::Spatial(Kind::Color)], view),
            (View, "font") => (&[Type::Spatial(Kind::Font)], view),
            (View, "text_align") => (&[Type::Spatial(Kind::TextXAlignment)], view),
            (View, "text_y_align") => (&[Type::Spatial(Kind::TextYAlignment)], view),
            (View, "align_h") => (&[Type::Spatial(Kind::HorizontalAlignment)], view),
            (View, "align_v") => (&[Type::Spatial(Kind::VerticalAlignment)], view),
            (View, "scale_type") => (&[Type::Spatial(Kind::ScaleType)], view),
            (View, "text_transparency" | "image_transparency" | "group_transparency") => {
                (&[Type::Number], view)
            }
            (
                View,
                event @ ("on_input"
                | "on_click"
                | "on_hover"
                | "on_press"
                | "on_text_change"
                | "on_submit"),
            ) => {
                let [handler] = args else {
                    return Err(error("E0205", op.span, format!("{event} requires a handler")));
                };
                let params = match event {
                    "on_hover" | "on_press" | "on_submit" => vec![Type::Bool],
                    "on_text_change" => vec![Type::String],
                    _ => vec![],
                };
                let effects = Effects::from([Effect::Reads, Effect::Writes]);
                let target = Callable {
                    params,
                    result: Type::Unit,
                    effects: EffectContract {
                        context: Context::NoYield,
                        invocation: effects.clone(),
                        authority: effects,
                    },
                };
                let authority = self.handler(handler, &target, locals)?;
                self.authority.extend(authority);
                return Ok(view);
            }
            (Surface, "display_order") => (&[Type::Int], surface),
            (Surface, "reset_on_spawn") => (&[Type::Bool], surface),
            (Surface, "update") => (&[view], Type::Bool),
            (Surface, "mount") => (&[], Type::Owner(OwnerKind::Connection)),
            (Surface, "is_mounted") => (&[], Type::Bool),
            (Surface, "mount_state") => {
                let [state_arg, render] = args else {
                    return Err(error(
                        "E0205",
                        op.span,
                        "mount_state requires an atom and a render function",
                    ));
                };
                let state_ty = self.expr(state_arg, locals, None)?;
                let Some(Applied::Atom(item)) = Applied::of(state_ty, &self.applied) else {
                    return Err(error("E0201", state_arg.span, "mount_state requires an atom"));
                };
                matches_type(
                    self.ui_callback(render, item, Some(view), locals)?,
                    view,
                    render.span,
                )?;
                self.acquires = true;
                self.charge(
                    &EffectContract {
                        invocation: [Effect::Reads, Effect::Writes].into(),
                        authority: [Effect::Reads, Effect::Writes].into(),
                        context: Context::NoYield,
                    },
                    locals,
                    op.span,
                )?;
                return Ok(Type::Owner(OwnerKind::Connection));
            }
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
        if op.text == "is_mounted" {
            self.charge(
                &EffectContract {
                    invocation: [Effect::Reads].into(),
                    authority: [Effect::Reads].into(),
                    context: Context::NoYield,
                },
                locals,
                op.span,
            )?;
        } else if matches!(
            op.text.as_str(),
            "mount" | "update" | "surface" | "surface_named" | "display_order" | "reset_on_spawn"
        ) {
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
        let authority = Effects::from([Effect::Reads, Effect::Writes]);
        if let ExprKind::Transform(param, body) = &mut expr.kind {
            let contract = EffectContract {
                context: Context::NoYield.max(self.context.context),
                authority,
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
        if callback.params != [item] {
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
                authority,
                ..Default::default()
            })
            .map_err(|why| error("E0222", expr.span, why))?;
        self.charge(&callback.effects, locals, expr.span)?;
        Ok(callback.result)
    }
}
