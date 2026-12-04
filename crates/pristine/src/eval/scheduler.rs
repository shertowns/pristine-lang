//! FIFO turns for source tasks. A nonempty drain parks its caller, and the
//! last child queues the caller behind work already ready at publication.
use super::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::{poll_fn, Future};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

#[derive(Clone, Default)]
pub(super) struct Task {
    queue: Rc<RefCell<Queue>>,
    id: usize,
    stopping: Rc<Cell<bool>>,
    cleaning: Rc<Cell<bool>>,
}

#[derive(Default)]
struct Queue {
    ready: VecDeque<Turn>,
    last_id: usize,
}

enum Turn {
    Start(Scope, Block, Env),
    Resume(usize),
}

#[derive(Clone, Default)]
pub(super) struct Scope(Rc<RefCell<Children>>);

#[derive(Default)]
struct Children {
    live: HashMap<usize, Rc<Cell<bool>>>,
    waiter: Option<usize>,
    first: Option<Diagnostic>,
    consumed: bool,
}

impl Scope {
    pub(super) fn spawn(&self, n: &Name, body: &Block, env: &Env) -> Eval<()> {
        let mut children = self.0.borrow_mut();
        if children.first.is_some() || children.consumed {
            return Err(error("R0002", n.span, "TaskScope sealed").into());
        }
        let mut captures = env.clone();
        captures.scopes.clear();
        let mut queue = env.task.queue.borrow_mut();
        queue.last_id += 1;
        let task = Task {
            queue: env.task.queue.clone(),
            id: queue.last_id,
            ..Task::default()
        };
        children.live.insert(task.id, task.stopping.clone());
        captures.task = task;
        queue
            .ready
            .push_back(Turn::Start(self.clone(), body.clone(), captures));
        Ok(())
    }

    fn fault(&self, failure: Exit, source: &Option<Arc<SourceFile>>, id: usize) {
        if matches!(failure, Exit::Cancelled) {
            return;
        }
        let mut children = self.0.borrow_mut();
        if children.first.is_none() {
            children.first = Some(failure.diagnostic().at(source));
            for (sibling, flag) in &children.live {
                if *sibling != id {
                    flag.set(true);
                }
            }
        }
    }

    pub(super) async fn drain(&self, task: &Task, cancel: bool) -> Eval<()> {
        {
            let mut children = self.0.borrow_mut();
            children.consumed = true;
            if cancel {
                for flag in children.live.values() {
                    flag.set(true);
                }
            }
        }
        poll_fn(|_| {
            let mut children = self.0.borrow_mut();
            if children.live.is_empty() {
                Poll::Ready(())
            } else {
                children.waiter = Some(task.id);
                Poll::Pending
            }
        })
        .await;
        if let Some(first) = self.0.borrow_mut().first.take() {
            return Err(Exit::Diagnostic(first));
        }
        task.checkpoint()
    }

    fn settle(&self, task: &Task) {
        let mut children = self.0.borrow_mut();
        children.live.remove(&task.id);
        if children.live.is_empty() {
            if let Some(id) = children.waiter.take() {
                task.queue.borrow_mut().ready.push_back(Turn::Resume(id));
            }
        }
    }
}

impl Task {
    fn checkpoint(&self) -> Eval<()> {
        if self.stopping.get() && !self.cleaning.get() {
            Err(Exit::Cancelled)
        } else {
            Ok(())
        }
    }

    pub(super) fn run<T>(&self, module: &Module, root: impl Future<Output = T>) -> T {
        let mut root = std::pin::pin!(root);
        let mut cx = Context::from_waker(Waker::noop());
        let mut parked: HashMap<usize, Pin<Box<dyn Future<Output = ()> + '_>>> = HashMap::new();
        self.queue
            .borrow_mut()
            .ready
            .push_back(Turn::Resume(self.id));
        loop {
            let turn = self
                .queue
                .borrow_mut()
                .ready
                .pop_front()
                .expect("unsettled task scope");
            let (id, mut work) = match turn {
                Turn::Resume(id) if id == self.id => {
                    if let Poll::Ready(value) = root.as_mut().poll(&mut cx) {
                        return value;
                    }
                    continue;
                }
                Turn::Resume(id) => (id, parked.remove(&id).expect("missing suspended task")),
                Turn::Start(scope, body, env) => (
                    env.task.id,
                    Box::pin(run_child(module, scope, body, env))
                        as Pin<Box<dyn Future<Output = ()>>>,
                ),
            };
            if work.as_mut().poll(&mut cx).is_pending() {
                parked.insert(id, work);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Actions<'a> {
    pub(super) owners: Vec<Scope>,
    pub(super) defers: Vec<(&'a Block, Env)>,
}

async fn run_child(module: &Module, parent: Scope, body: Block, mut env: Env) {
    let mut actions = Actions::default();
    let task = env.task.clone();
    if task.checkpoint().is_ok() {
        let result = module.eval_statements(&body, &mut env, &mut actions).await;
        task.cleaning.set(true);
        if let Err(failure) = result {
            parent.fault(failure, &env.source, task.id);
        }
        for (cleanup, captures) in actions.defers.into_iter().rev() {
            if let Err(failure) = module.eval_block(cleanup, captures).await {
                parent.fault(failure, &env.source, task.id);
            }
        }
        for scope in actions.owners.into_iter().rev() {
            if !scope.0.borrow().consumed {
                if let Err(failure) = scope.drain(&task, true).await {
                    parent.fault(failure, &env.source, task.id);
                }
            }
        }
    }
    parent.settle(&task);
}

pub(super) async fn block(module: &Module, b: &Block, mut env: Env) -> Eval<Option<Value>> {
    let mut actions = Actions::default();
    let mut result = module.eval_statements(b, &mut env, &mut actions).await;
    debug_assert!(
        actions.defers.is_empty(),
        "only immediate task bodies can defer"
    );
    for scope in actions.owners.into_iter().rev() {
        if !scope.0.borrow().consumed {
            if let Err(failure) = scope.drain(&env.task, true).await {
                if !matches!(result, Err(Exit::Diagnostic(_))) {
                    result = Err(failure);
                }
            }
        }
    }
    result
}
