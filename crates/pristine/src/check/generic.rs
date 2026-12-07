use super::*;

impl Checker {
    pub(super) fn instantiate(
        &mut self,
        sig: &mut Signature,
        explicit: Option<(Vec<(Type, Span)>, Span)>,
        args: &mut [Expr],
        hint: Option<Type>,
        scope: &Locals,
        span: Span,
    ) -> Result<()> {
        let count = sig.type_params as usize;
        if count == 0 {
            return match explicit {
                Some((_, span)) => Err(error("E0201", span, "function takes no type argument")),
                None => Ok(()),
            };
        }
        let mut bindings: Vec<Option<(Type, Span)>> = vec![None; count];
        if let Some((explicit_args, explicit_span)) = explicit {
            if explicit_args.len() != count {
                return Err(error(
                    "E0201",
                    explicit_span,
                    format!(
                        "function expects {count} type argument(s), found {}",
                        explicit_args.len()
                    ),
                ));
            }
            for (slot, (ty, s)) in bindings.iter_mut().zip(explicit_args) {
                *slot = Some((ty, s));
            }
        } else {
            for (arg, pattern) in args.iter().zip(&sig.params) {
                if let Some(actual) = arg.ty.or_else(|| self.anchor(arg, scope)) {
                    generic::unify(*pattern, actual, &self.applied, &mut bindings, arg.span);
                }
            }
            if bindings.iter().any(Option::is_none) {
                for i in 0..count {
                    if let (Some(bound), Some((actual, arg_span))) =
                        (sig.bounds.get(i).copied().flatten(), bindings[i])
                    {
                        if let Some((_, callable)) = self.callable_type(actual) {
                            let actual_ty =
                                Applied::intern(&mut self.applied, Applied::Callable(callable));
                            generic::unify(bound, actual_ty, &self.applied, &mut bindings, arg_span);
                        }
                    }
                }
            }
            if bindings.iter().any(Option::is_none) {
                if let Some(expected) = hint {
                    generic::unify(sig.result, expected, &self.applied, &mut bindings, span);
                }
            }
            if bindings.iter().any(Option::is_none) {
                // Visit arguments in evaluation order. A preceding argument
                // may invalidate a fact used by an inference argument.
                for (arg, pattern) in args.iter_mut().zip(&sig.params) {
                    if !bindings.iter().any(Option::is_none) {
                        break;
                    }
                    let known: Vec<Option<Type>> =
                        bindings.iter().map(|b| b.map(|(t, _)| t)).collect();
                    let partial = generic::partial_substitute(*pattern, &known, &mut self.applied);
                    let open = generic::open(partial, &self.applied);
                    let closure_hint = if matches!(arg.kind, ExprKind::Closure(..)) && open {
                        let candidate = match partial {
                            Type::Param(i) => sig
                                .bounds
                                .get(i as usize)
                                .copied()
                                .flatten()
                                .map(|b| generic::partial_substitute(b, &known, &mut self.applied)),
                            _ => Some(partial),
                        };
                        candidate.filter(|t| {
                            Callable::of(*t, &self.applied)
                                .is_some_and(|c| c.params.iter().all(|p| !generic::open(*p, &self.applied)))
                        })
                    } else {
                        None
                    };
                    let arg_hint = if !open { Some(partial) } else { closure_hint };
                    let actual = match arg.ty {
                        Some(t) => t,
                        None => self.expr(arg, scope, arg_hint)?,
                    };
                    if open {
                        generic::unify(*pattern, actual, &self.applied, &mut bindings, arg.span);
                    } else {
                        matches_type(actual, partial, arg.span)?;
                    }
                }
            }
            if bindings.iter().any(Option::is_none) {
                for i in 0..count {
                    if let (Some(bound), Some((actual, arg_span))) =
                        (sig.bounds.get(i).copied().flatten(), bindings[i])
                    {
                        if let Some((_, callable)) = self.callable_type(actual) {
                            let actual_ty =
                                Applied::intern(&mut self.applied, Applied::Callable(callable));
                            generic::unify(bound, actual_ty, &self.applied, &mut bindings, arg_span);
                        }
                    }
                }
            }
            if bindings.iter().any(Option::is_none) {
                if let Some(expected) = hint {
                    generic::unify(sig.result, expected, &self.applied, &mut bindings, span);
                }
            }
        }
        let mut resolved = Vec::with_capacity(count);
        let mut spans = Vec::with_capacity(count);
        for slot in bindings {
            let (ty, s) = slot.ok_or_else(|| error("E0201", span, "supply a type argument"))?;
            resolved.push(ty);
            spans.push(s);
        }
        for i in 0..count {
            if let Some(bound) = sig.bounds.get(i).copied().flatten() {
                let bound = generic::substitute(bound, &resolved, &mut self.applied, spans[i])?;
                let (_, actual) = self.callable_type(resolved[i]).ok_or_else(|| {
                    error(
                        "E0224",
                        spans[i],
                        "type argument does not meet callable bound",
                    )
                })?;
                actual.fits(&Callable::of(bound, &self.applied).unwrap(), spans[i])?;
            }
            if (sig.dense & (1u8 << i)) != 0 {
                generic::element(resolved[i], &self.applied, spans[i])?;
                if let Type::Param(j) = resolved[i] {
                    self.dense |= 1u8 << j;
                }
            }
        }
        for t in &mut sig.params {
            *t = generic::substitute(*t, &resolved, &mut self.applied, span)?;
        }
        sig.result = generic::substitute(sig.result, &resolved, &mut self.applied, span)?;
        Ok(())
    }
}
