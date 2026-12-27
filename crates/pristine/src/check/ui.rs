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
            (View, "aspect_ratio") => (&[Type::Number], view),
            (View, "padding_xy" | "max_size" | "text_limits") => (&[Type::Int, Type::Int], view),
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
            (View, "text_transparency" | "image_transparency" | "group_transparency" | "fade") => {
                (&[Type::Number], view)
            }
            (
                View,
                event @ ("on_input" | "on_click" | "on_hover" | "on_press" | "on_text_change"
                | "on_submit"),
            ) => {
                let [handler] = args else {
                    return Err(error(
                        "E0205",
                        op.span,
                        format!("{event} requires a handler"),
                    ));
                };
                let params = match event {
                    "on_hover" | "on_press" | "on_submit" => vec![Type::Bool],
                    "on_text_change" => vec![Type::String],
                    _ => vec![],
                };
                let target = Callable {
                    params,
                    result: Type::Unit,
                    effects: Self::event_callback_contract(Context::NoYield),
                };
                let authority = self.handler(handler, &target, locals)?;
                self.authority.extend(authority);
                return Ok(view);
            }
            (Surface, "display_order") => (&[Type::Int], surface),
            (Surface, "reset_on_spawn" | "full_bleed") => (&[Type::Bool], surface),
            (Surface, "update") => (&[view], Type::Bool),
            (Surface, "mount") => (&[], Type::Owner(OwnerKind::Connection)),
            (Surface, "is_mounted" | "is_current") => (&[], Type::Bool),
            (Surface, "mount_state" | "mount_sized") => {
                let [state_arg, render] = args else {
                    return Err(error(
                        "E0205",
                        op.span,
                        format!("{} requires an atom and a render function", op.text),
                    ));
                };
                let state_ty = self.expr(state_arg, locals, None)?;
                let Some(Applied::Atom(item)) = Applied::of(state_ty, &self.applied) else {
                    return Err(error(
                        "E0201",
                        state_arg.span,
                        format!("{} requires an atom", op.text),
                    ));
                };
                let sized = [item, Type::Int, Type::Int];
                let params = if op.text == "mount_sized" {
                    &sized[..]
                } else {
                    &sized[..1]
                };
                matches_type(
                    self.ui_callback(render, params, Some(view), locals)?,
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
                let key_type = self.ui_callback(key, &[item], None, locals)?;
                if !matches!(key_type, Type::String | Type::Int) {
                    return Err(error("E0201", key.span, "UI key must be string or int"));
                }
                matches_type(
                    self.ui_callback(render, &[item], Some(view), locals)?,
                    view,
                    render.span,
                )?;
                return Ok(view);
            }
            _ => return Err(error("E0205", op.span, "unknown UI builder method")),
        };
        self.arguments(args, params, locals, op.span)?;
        if matches!(op.text.as_str(), "is_mounted" | "is_current") {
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
            "mount"
                | "update"
                | "surface"
                | "surface_named"
                | "display_order"
                | "reset_on_spawn"
                | "full_bleed"
        ) {
            self.realm_write(op.span, locals)?;
        }
        Ok(result)
    }

    fn ui_callback(
        &mut self,
        expr: &mut Expr,
        params: &[Type],
        expected: Option<Type>,
        locals: &Locals,
    ) -> Result<Type> {
        let authority: Effects = Effect::ALL.into_iter().collect();
        if let ExprKind::Transform(param, body) = &mut expr.kind {
            let contract = EffectContract {
                context: Context::NoYield.max(self.context.context),
                authority,
                ..Default::default()
            };
            // Match named renderers. UI invokes these callbacks in the
            // caller's acquisition context. Atom and DataStore transforms
            // separately require a proof of no acquisition.
            let (ty, acquired) =
                self.callback_body(param, body, params[0], expected, locals, contract)?;
            self.acquires |= acquired;
            return Ok(ty);
        }
        // Multi-argument renderers use ordinary closure syntax. The body
        // is pure, but a button in the returned tree may own a callback.
        if matches!(expr.kind, ExprKind::Closure(..)) {
            let result =
                expected.ok_or_else(|| error("E0224", expr.span, "expected a view function"))?;
            let ty = Applied::intern(
                &mut self.applied,
                Applied::Callable(Callable {
                    params: params.to_vec(),
                    result,
                    effects: EffectContract {
                        context: Context::NoYield.max(self.context.context),
                        authority,
                        ..Default::default()
                    },
                }),
            );
            self.expr(expr, locals, Some(ty))?;
            self.acquires |= self.may_acquire(expr, locals);
            return Ok(result);
        }
        let ty = self.expr(expr, locals, None)?;
        let Some((bound, callback)) = self.callable_type(ty) else {
            return Err(error(
                "E0224",
                expr.span,
                "expected a typed key or view function",
            ));
        };
        expr.ty = Some(bound);
        if callback.params != params {
            return Err(error(
                "E0224",
                expr.span,
                if params.len() == 3 {
                    "sized renderer must accept state, width and height"
                } else {
                    "UI callback must accept one array element"
                },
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
        self.acquires |= self.may_acquire(expr, locals);
        self.charge(&callback.effects, locals, expr.span)?;
        Ok(callback.result)
    }
}
