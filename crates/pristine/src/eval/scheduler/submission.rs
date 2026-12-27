use super::*;

pub(super) type Completion = Rc<RefCell<(Option<Outcome>, Vec<Task>)>>;

pub(super) enum Outcome {
    Done(Value),
    Cancelled,
    Panicked(Value),
}

impl Outcome {
    fn value(&self, module: &Module, ty: Type) -> Value {
        let (tag, payload) = match self {
            Self::Done(value) => ("Done", Some(value.clone())),
            Self::Cancelled => ("Cancelled", None),
            Self::Panicked(panic) => ("Panicked", Some(panic.clone())),
        };
        module.variant_value(ty, tag, payload)
    }
}

#[derive(Clone)]
pub struct SourceTaskValue {
    module: Arc<()>,
    inner: Rc<SourceTask>,
}

enum SourceTask {
    Lifetime(std::rc::Weak<RefCell<Children>>),
    Spawner(std::rc::Weak<RefCell<Children>>, u16),
    Work(Box<RefCell<Option<(Block, Env)>>>),
    Completion(Type, Completion),
    Panic(Diagnostic),
}

impl std::fmt::Debug for SourceTaskValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &*self.inner {
            SourceTask::Panic(d) => d.fmt(f),
            _ => f.write_str("<task handle>"),
        }
    }
}

impl PartialEq for SourceTaskValue {
    fn eq(&self, other: &Self) -> bool {
        match (&*self.inner, &*other.inner) {
            (SourceTask::Spawner(a, _), SourceTask::Spawner(b, _)) => a.ptr_eq(b),
            _ => Rc::ptr_eq(&self.inner, &other.inner),
        }
    }
}

impl SourceTaskValue {
    fn into_value(module: &Module, inner: SourceTask) -> Value {
        Value::SourceTask(Self {
            module: module.identity.clone(),
            inner: Rc::new(inner),
        })
    }

    pub(in crate::eval) fn valid(&self, module: &Module, ty: Type) -> bool {
        Arc::ptr_eq(&self.module, &module.identity)
            && match &*self.inner {
                SourceTask::Lifetime(_) => ty == Type::Realm(RealmType::Lifetime),
                SourceTask::Spawner(_, mask) => ty == Type::Realm(RealmType::Spawner(*mask)),
                SourceTask::Completion(expected, _) => ty == *expected,
                SourceTask::Work(_) => false,
                SourceTask::Panic(_) => ty == Type::Realm(RealmType::Panic),
            }
    }

    pub(in crate::eval) fn lifetime(
        module: &Module,
        parent: Option<Scope>,
        span: Span,
    ) -> Eval<Value> {
        let child = Scope::default();
        if let Some(parent) = parent {
            let depth = parent.0.borrow().lifetime_depth + 1;
            if depth > 64 {
                return Err(error("E0301", span, "lifetime nesting exceeds 64").into());
            }
            child.0.borrow_mut().lifetime_depth = depth;
            child.0.borrow_mut().parent = Some(Rc::downgrade(&parent.0));
            parent.own(&child);
        }
        Ok(Self::into_value(
            module,
            SourceTask::Lifetime(Rc::downgrade(&child.0)),
        ))
    }

    pub(in crate::eval) fn live_scope(&self) -> Option<Scope> {
        let SourceTask::Lifetime(link) = &*self.inner else {
            return None;
        };
        let state = link.upgrade()?;
        if state.borrow().consumed {
            return None;
        }
        Some(Scope(state, Default::default()))
    }

    pub(in crate::eval) fn submit(
        &self,
        module: &Module,
        admission: Type,
        body: &Block,
        env: &Env,
        moved: &[Name],
    ) -> Value {
        let SourceTask::Spawner(scope, _) = &*self.inner else {
            unreachable!()
        };
        let work = (body.clone(), Scope::capture(env, moved));
        let Some(Applied::Admission(ty)) = Applied::of(admission, &module.applied) else {
            unreachable!()
        };
        if let Some(scope) = scope
            .upgrade()
            .map(|state| Scope(state, Default::default()))
            .filter(|scope| !scope.sealed())
        {
            let completion = Completion::default();
            scope.start(work.0, work.1, Some(completion.clone()));
            module.variant_value(
                admission,
                "Ok",
                Some(Self::into_value(
                    module,
                    SourceTask::Completion(ty, completion),
                )),
            )
        } else {
            module.variant_value(
                admission,
                "Err",
                Some(Self::into_value(
                    module,
                    SourceTask::Work(Box::new(RefCell::new(Some(work)))),
                )),
            )
        }
    }

    pub(in crate::eval) async fn dispose(&self, module: &Module, task: &Task) -> Eval<Value> {
        let SourceTask::Work(work) = &*self.inner else {
            unreachable!()
        };
        let (_, captures) = work.borrow_mut().take().expect("work already disposed");
        let mut fault = None;
        release(module, task, captures.incoming, &mut fault).await;
        fault.map_or(Ok(Value::Unit), Err)
    }

    pub(in crate::eval) async fn observe(
        &self,
        module: &Module,
        outcome: Type,
        task: &Task,
    ) -> Value {
        let SourceTask::Completion(_, cell) = &*self.inner else {
            unreachable!()
        };
        poll_fn(|_| {
            let mut cell = cell.borrow_mut();
            if let Some(settled) = &cell.0 {
                return Poll::Ready(settled.value(module, outcome));
            }
            task.budget.set(0);
            cell.1.push(task.clone());
            Poll::Pending
        })
        .await
    }
}

pub(super) fn publish(
    cell: &Completion,
    module: &Module,
    task: &Task,
    failure: Option<Diagnostic>,
    produced: Option<Value>,
) {
    let outcome = match failure {
        Some(diagnostic) => Outcome::Panicked(SourceTaskValue::into_value(
            module,
            SourceTask::Panic(diagnostic),
        )),
        None if task.stopping.get() => Outcome::Cancelled,
        None => Outcome::Done(produced.expect("successful task returned a value")),
    };
    let mut cell = cell.borrow_mut();
    cell.0 = Some(outcome);
    for reader in cell.1.drain(..) {
        reader
            .queue
            .borrow_mut()
            .ready
            .push_back(Turn::Resume(reader.id));
    }
}

impl Scope {
    pub(in crate::eval) fn spawn_completion(
        &self,
        module: &Module,
        ty: Type,
        body: &Block,
        env: &Env,
        moved: &[Name],
    ) -> Eval<Value> {
        if self.sealed() {
            return Err(error("R0002", body.span, "TaskScope sealed").into());
        }
        let cell = Completion::default();
        self.start(body.clone(), Scope::capture(env, moved), Some(cell.clone()));
        Ok(SourceTaskValue::into_value(
            module,
            SourceTask::Completion(ty, cell),
        ))
    }

    pub(in crate::eval) fn spawner(&self, module: &Module, mask: u16) -> Value {
        SourceTaskValue::into_value(module, SourceTask::Spawner(Rc::downgrade(&self.0), mask))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_outcomes_in_handler_context() {
        let module = crate::compile(include_str!(
            "../../../tests/fixtures/tasks/typed_completion.pr"
        ))
        .unwrap();
        for name in ["owned", "cancelled", "admitted"] {
            let f = module.function(name, 0).unwrap();
            assert_eq!(module.invoke(f, &[]).unwrap(), Value::Bool(true), "{name}");
        }
        let failure = module
            .invoke(module.function("failed", 0).unwrap(), &[])
            .unwrap_err();
        assert_eq!(failure.message, "assertion failed");
    }

    #[test]
    fn source_admission_allocations_and_disposals() {
        let module =
            crate::compile(include_str!("../../../tests/fixtures/tasks/spawner.pr")).unwrap();
        for (name, expected, created, abandoned) in [
            ("accepted", Value::Int(42), 1, 0),
            ("joined", Value::Bool(true), 0, 1),
            ("closed", Value::Bool(true), 0, 1),
            ("joining", Value::Bool(true), 2, 1),
        ] {
            let f = module.entry(name, &[]).unwrap();
            let env = Env::default();
            let task = env.task.clone();
            let value = task
                .run(&module, module.call_env(f, env))
                .map_err(Exit::diagnostic)
                .unwrap();
            let queue = task.queue.borrow();
            assert_eq!(value, expected, "{name}");
            assert_eq!(
                (queue.last_id, queue.abandoned_oneshots),
                (created, abandoned),
                "{name}"
            );
        }
    }
}
