use super::*;

pub(super) type Completion = Rc<RefCell<(Option<Value>, Vec<Task>)>>;

#[derive(Clone)]
pub struct SourceTaskValue {
    module: Arc<()>,
    inner: Rc<SourceTask>,
}

enum SourceTask {
    Spawner(std::rc::Weak<RefCell<Children>>, u16),
    Work(RefCell<Option<(Block, Env)>>),
    Completion(Completion),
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
    fn new(module: &Module, inner: SourceTask) -> Value {
        Value::SourceTask(Self {
            module: module.identity.clone(),
            inner: Rc::new(inner),
        })
    }

    pub(in crate::eval) fn valid(&self, module: &Module, ty: Type) -> bool {
        Arc::ptr_eq(&self.module, &module.identity)
            && match &*self.inner {
                SourceTask::Spawner(_, mask) => ty == Type::Realm(RealmType::Spawner(*mask)),
                SourceTask::Completion(_) => ty == Type::Realm(RealmType::Completion),
                SourceTask::Work(_) => false,
                SourceTask::Panic(_) => ty == Type::Realm(RealmType::Panic),
            }
    }

    pub(in crate::eval) fn submit(
        &self,
        module: &Module,
        body: &Block,
        env: &Env,
        moved: &[Name],
    ) -> Value {
        let SourceTask::Spawner(scope, _) = &*self.inner else {
            unreachable!()
        };
        let work = (body.clone(), Scope::capture(env, moved));
        let admission = Type::Realm(RealmType::Admission);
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
                Some(Self::new(module, SourceTask::Completion(completion))),
            )
        } else {
            module.variant_value(
                admission,
                "Err",
                Some(Self::new(
                    module,
                    SourceTask::Work(RefCell::new(Some(work))),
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

    pub(in crate::eval) async fn observe(&self, task: &Task) -> Value {
        let SourceTask::Completion(cell) = &*self.inner else {
            unreachable!()
        };
        poll_fn(|_| {
            let mut cell = cell.borrow_mut();
            if let Some(value) = &cell.0 {
                return Poll::Ready(value.clone());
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
) {
    let (tag, value) = match failure {
        Some(diagnostic) => (
            "Panicked",
            Some(SourceTaskValue::new(module, SourceTask::Panic(diagnostic))),
        ),
        None if task.stopping.get() => ("Cancelled", None),
        None => ("Done", Some(Value::Unit)),
    };
    let mut cell = cell.borrow_mut();
    cell.0 = Some(module.variant_value(Type::Realm(RealmType::Outcome), tag, value));
    for reader in cell.1.drain(..) {
        reader
            .queue
            .borrow_mut()
            .ready
            .push_back(Turn::Resume(reader.id));
    }
}

impl Scope {
    pub(in crate::eval) fn spawner(&self, module: &Module, mask: u16) -> Value {
        SourceTaskValue::new(module, SourceTask::Spawner(Rc::downgrade(&self.0), mask))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
