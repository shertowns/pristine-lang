use super::*;
use crate::explore::Model;

impl Checker {
    fn model_function(&self, name: &mut Name, params: &[Type], expected: &str) -> Result<Type> {
        let sig = self.lookup_function(name, &[])?;
        if sig.type_params != 0 || sig.inout.contains(&true) || sig.params != params {
            return Err(error(
                "E0253",
                name.span,
                format!("expected a concrete {expected} function with value parameters"),
            ));
        }
        if sig.acquires || !sig.effects.invocation.is_empty() || !sig.effects.authority.is_empty() {
            return Err(error(
                "E0253",
                name.span,
                "model functions must be pure, without resource acquisition or latent authority",
            ));
        }
        name.text.clone_from(&sig.symbol);
        Ok(sig.result)
    }

    pub(super) fn model(&self, model: &mut Model) -> Result<()> {
        let state = self.model_function(&mut model.initial, &[], "initial() -> State")?;
        self.model_data(state, model.initial.span)?;
        let choices = self.model_function(
            &mut model.actions,
            &[state],
            "actions(State) -> Array<Action>",
        )?;
        let Some(Applied::Array(action)) = Applied::of(choices, &self.applied) else {
            return Err(error(
                "E0253",
                model.actions.span,
                "actions must return Array<Action>",
            ));
        };
        self.model_data(action, model.actions.span)?;
        if self.model_function(
            &mut model.step,
            &[state, action],
            "step(State,Action) -> State",
        )? != state
        {
            return Err(error(
                "E0253",
                model.step.span,
                "step must return the initial state type",
            ));
        }
        let check = self.model_function(&mut model.invariant, &[state], "invariant(State)")?;
        if check != Type::Bool
            && !matches!(
                Applied::of(check, &self.applied),
                Some(Applied::Result(Type::Unit, Type::String))
            )
        {
            return Err(error(
                "E0253",
                model.invariant.span,
                "invariant must return bool or Result<(),string>",
            ));
        }
        Ok(())
    }
}
