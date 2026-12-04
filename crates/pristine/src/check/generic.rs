use super::*;

impl Checker {
    pub(super) fn instantiate(
        &mut self,
        sig: &mut Signature,
        explicit: Option<(Type, Span)>,
        args: &mut [Expr],
        hint: Option<Type>,
        scope: &Locals,
        span: Span,
    ) -> Result<()> {
        if !sig.generic {
            return match explicit {
                Some((_, span)) => Err(error("E0201", span, "function takes no type argument")),
                None => Ok(()),
            };
        }
        let mut binding = explicit;
        if binding.is_none() {
            binding = args.iter().zip(&sig.params).find_map(|(arg, pattern)| {
                let actual = arg.ty.or_else(|| self.anchor(arg, scope))?;
                Some((
                    generic::argument(*pattern, actual, &self.applied)?,
                    arg.span,
                ))
            });
        }
        if binding.is_none() {
            binding = hint
                .and_then(|expected| generic::argument(sig.result, expected, &self.applied))
                .map(|t| (t, span));
        }
        if binding.is_none() {
            // Visit the concrete prefix in evaluation order. A preceding
            // argument may invalidate a fact used by the inference argument.
            for (arg, pattern) in args.iter_mut().zip(&sig.params) {
                let open = generic::open(*pattern, &self.applied);
                let actual = match arg.ty {
                    Some(t) => t,
                    None => self.expr(arg, scope, (!open).then_some(*pattern))?,
                };
                if open {
                    binding =
                        generic::argument(*pattern, actual, &self.applied).map(|t| (t, arg.span));
                    break;
                }
                matches_type(actual, *pattern, arg.span)?;
            }
        }
        let (arg, span) = binding.ok_or_else(|| error("E0201", span, "supply a type argument"))?;
        if let Some(bound) = sig.bound {
            let (_, actual) = self.callable_type(arg).ok_or_else(|| {
                error("E0224", span, "type argument does not meet callable bound")
            })?;
            actual.fits(&Callable::of(bound, &self.applied).unwrap(), span)?;
        }
        if sig.dense {
            generic::element(arg, &self.applied, span)?;
            self.dense |= arg == Type::Param;
        }
        for t in &mut sig.params {
            *t = generic::substitute(*t, arg, &mut self.applied, span)?;
        }
        sig.result = generic::substitute(sig.result, arg, &mut self.applied, span)?;
        Ok(())
    }
}
