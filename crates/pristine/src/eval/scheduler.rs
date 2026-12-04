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
    budget: Rc<Cell<usize>>,
    waiting: Rc<Cell<bool>>,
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
    live: HashMap<usize, Task>,
    waiter: Option<usize>,
    first: Option<Diagnostic>,
    consumed: bool,
    moved: bool,
    resources: Vec<Scope>,
    endpoint: Option<channel::Channel>,
    cleanup: Option<String>,
    connection: Option<usize>,
}

fn attach(first: &mut Option<Diagnostic>, next: Diagnostic) {
    if let Some(primary) = first {
        primary.attached.push(next);
    } else {
        *first = Some(next);
    }
}

impl Scope {
    pub(super) fn identical(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
    pub(super) fn endpoint(endpoint: channel::Channel) -> Self {
        let scope = Self::default();
        scope.0.borrow_mut().endpoint = Some(endpoint);
        scope
    }

    pub(super) fn token(cleanup: Option<&Name>) -> Self {
        let scope = Self::default();
        scope.0.borrow_mut().cleanup = cleanup.map(|n| n.text.clone());
        scope
    }

    pub(super) fn own(&self, child: &Scope) {
        child.0.borrow_mut().moved = true;
        self.0.borrow_mut().resources.push(child.clone());
    }

    pub(super) fn own_connection(&self, id: usize) {
        let token = Scope::default();
        token.0.borrow_mut().connection = Some(id);
        self.own(&token);
    }

    fn needs_cleanup(&self) -> bool {
        let state = self.0.borrow();
        !state.consumed && !state.moved
    }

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
        children.live.insert(task.id, task.clone());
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
                    flag.cancel();
                }
            }
        } else {
            attach(&mut children.first, failure.diagnostic().at(source));
        }
    }

    pub(super) async fn drain(&self, module: &Module, task: &Task, cancel: bool) -> Eval<()> {
        {
            let mut children = self.0.borrow_mut();
            children.consumed = true;
            if cancel {
                for flag in children.live.values() {
                    flag.cancel();
                }
            }
        }
        poll_fn(|_| {
            let mut children = self.0.borrow_mut();
            if children.live.is_empty() {
                Poll::Ready(())
            } else {
                task.budget.set(0);
                children.waiter = Some(task.id);
                Poll::Pending
            }
        })
        .await;
        let (owners, cleanup, mut first) = {
            let mut state = self.0.borrow_mut();
            (
                std::mem::take(&mut state.resources),
                state.cleanup.take(),
                state.first.take(),
            )
        };
        if let Some(id) = self.0.borrow_mut().connection.take() {
            module.player_handlers.borrow_mut().remove(id);
        }
        let was_cleaning = task.cleaning.replace(true);
        let endpoint=self.0.borrow_mut().endpoint.take();
        if let Some(endpoint)=endpoint {
            if let Err(failure)=Box::pin(endpoint.drop_owner(module,task)).await {attach(&mut first,failure.diagnostic());}
        }
        for child in owners.into_iter().rev() {
            if let Err(failure) = Box::pin(child.drain(module, task, true)).await {
                attach(&mut first, failure.diagnostic());
            }
        }
        if let Some(name) = cleanup {
            module
                .resource_counts
                .borrow_mut()
                .entry(name.clone())
                .or_default()
                .released += 1;
            let f = module
                .functions
                .iter()
                .find(|f| f.name.text == name)
                .unwrap();
            let frame = Env {
                task: task.clone(),
                ..Env::default()
            };
            if let Err(failure) = module.call_env(f, frame).await {
                attach(&mut first, failure.diagnostic());
            }
        }
        task.cleaning.set(was_cleaning);
        if let Some(first) = first {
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
    fn cancel(&self) {
        self.stopping.set(true);
        if !self.cleaning.get() {
            self.wake_receive();
        }
    }

    pub(super) fn wake_receive(&self) {
        if self.waiting.replace(false) {
            self.queue
                .borrow_mut()
                .ready
                .push_back(Turn::Resume(self.id));
        }
    }

    pub(super) async fn receive_turn(&self, ready: bool, register: impl FnOnce()) -> Eval<()> {
        self.checkpoint()?;
        if ready && self.budget.get() < 63 {
            self.budget.set(self.budget.get() + 1);
            return Ok(());
        }
        self.budget.set(0);
        self.waiting.set(true);
        if ready {
            self.wake_receive();
        } else {
            register();
        }
        let mut first = true;
        poll_fn(|_| {
            if std::mem::take(&mut first) {
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await;
        self.checkpoint()
    }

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
            if scope.needs_cleanup() {
                if let Err(failure) = scope.drain(module, &task, true).await {
                    parent.fault(failure, &env.source, task.id);
                }
            }
        }
    }
    parent.settle(&task);
}

pub(super) async fn block(module: &Module, b: &Block, mut env: Env) -> Eval<Option<Value>> {
    let mut actions = Actions {
        owners: std::mem::take(&mut env.incoming),
        ..Actions::default()
    };
    let mut result = module.eval_statements(b, &mut env, &mut actions).await;
    debug_assert!(
        actions.defers.is_empty(),
        "only immediate task bodies can defer"
    );
    for scope in actions.owners.into_iter().rev() {
        if scope.needs_cleanup() {
            if let Err(failure) = scope.drain(module, &env.task, true).await {
                match (&mut result, failure) {
                    (Err(Exit::Diagnostic(first)), Exit::Diagnostic(next)) => {
                        first.attached.push(next)
                    }
                    (Err(Exit::Diagnostic(_)), _) => {}
                    (_, next) => result = Err(next),
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod channel_schedules {
    use super::*;
    use crate::eval::channel::Channel;

    #[test]
    fn cancelled_receiver_keeps_its_notification_payload() {
        for cancel_first in [false, true] {
            let (tx,rx) = Channel::pair(false);
            let task = Task::default();
            let mut receive = std::pin::pin!(rx.receive(&task));
            let mut cx = Context::from_waker(Waker::noop());
            assert!(receive.as_mut().poll(&mut cx).is_pending());
            if cancel_first { task.cancel(); }
            tx.send(Value::Int(7)).unwrap();
            if !cancel_first { task.cancel(); }
            assert!(matches!(receive.as_mut().poll(&mut cx),Poll::Ready(Err(Exit::Cancelled))));
            assert_eq!(task.queue.borrow().ready.len(),1);
            assert_eq!(rx.finish(),[Value::Int(7)]);
        }
    }
}
