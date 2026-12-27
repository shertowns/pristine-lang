//! FIFO turns for source tasks. A nonempty drain parks its caller, and the
//! last child queues the caller behind work already ready at publication.
use super::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::{poll_fn, Future};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

#[derive(Clone, Default)]
pub(super) struct Task {
    queue: Rc<RefCell<Queue>>,
    id: usize,
    budget: Rc<Cell<usize>>,
    stopping: Rc<Cell<bool>>,
    cleaning: Rc<Cell<bool>>,
    completion: Option<Completion>,
    group: Rc<RefCell<Option<Scope>>>,
    timer: Rc<Cell<Option<usize>>>,
}

#[derive(Default)]
struct Queue {
    ready: VecDeque<Turn>,
    waiting: BTreeSet<usize>,
    last_id: usize,
    #[cfg(test)]
    abandoned_oneshots: usize,
    timer_sequence: usize,
    timers: BTreeMap<usize, (f64, Task)>,
    elections: Vec<Scope>,
}

impl Queue {
    fn wake_due_timers(&mut self) -> f64 {
        // Relative deadlines preserve subsecond waits even after a very long
        // earlier sleep. Equal deadlines wake in timer registration order.
        let elapsed = if self.ready.is_empty() {
            self.timers
                .values()
                .map(|(remaining, _)| *remaining)
                .reduce(f64::min)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        self.timers.retain(|_, (remaining, task)| {
            *remaining -= elapsed;
            if *remaining > 0.0 {
                return true;
            }
            task.timer.set(None);
            if self.waiting.remove(&task.id) {
                self.ready.push_back(Turn::Resume(task.id));
            }
            false
        });
        elapsed
    }
}

fn no_progress(span: Span) -> Exit {
    error(
        "R0007",
        span,
        "task cannot make progress: no runnable tasks",
    )
    .into()
}

enum Turn {
    Start(Scope, Block, Box<Env>),
    Resume(usize),
}

#[derive(Clone, Default)]
pub(super) struct Scope(Rc<RefCell<Children>>, Rc<Cell<bool>>);

#[derive(Default)]
struct Children {
    live: std::collections::BTreeMap<usize, Task>,
    results: Option<std::collections::BTreeMap<usize, Value>>,
    race: bool,
    decided: bool,
    winner: Option<usize>,
    waiter: Option<usize>,
    first: Option<Diagnostic>,
    consumed: bool,
    record: Option<(Type, Arc<()>)>,
    fields: Vec<(String, Value)>,
    entries: Vec<(Vec<maps::Component>, Value, Value)>,
    resources: Vec<Scope>,
    lifetime_depth: u8,
    parent: Option<std::rc::Weak<RefCell<Children>>>,
    on_cleanup: Option<players::Handler>,
    endpoint: Option<channel::Channel>,
    cleanup: Option<(String, Vec<Value>)>,
    lexical_deinit: Option<(Block, Env)>,
    connection: Option<usize>,
    signal: Option<(String, i64, Arc<()>)>,
}

mod submission;
use submission::Completion;
pub use submission::SourceTaskValue;

fn attach(first: &mut Option<Diagnostic>, next: Diagnostic) {
    if let Some(primary) = first {
        primary.attached.push(next);
    } else {
        *first = Some(next);
    }
}

async fn release(module: &Module, task: &Task, owners: Vec<Scope>, fault: &mut Option<Exit>) {
    for owner in owners.into_iter().rev() {
        if owner.needs_cleanup() {
            if let Err(next) = owner.drain(module, task, true).await {
                match fault {
                    Some(Exit::Diagnostic(first)) => first.attached.push(next.diagnostic()),
                    _ => *fault = Some(next),
                }
            }
        }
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

    pub(super) fn lexical_deinit(body: &Block, env: &Env) -> Self {
        let scope = Self::default();
        scope.0.borrow_mut().lexical_deinit = Some((body.clone(), env.clone()));
        scope
    }

    pub(super) fn token(cleanup: Option<&Name>, fields: Vec<Value>) -> Self {
        let scope = Self::default();
        scope.0.borrow_mut().cleanup = cleanup.map(|n| (n.text.clone(), fields));
        scope
    }

    pub(super) fn own(&self, child: &Scope) {
        self.0.borrow_mut().resources.push(child.move_handle());
    }

    // A transferred synchronous scope may already own lifetimes. Account for
    // their new ancestors before consuming the handle. Reject cycles even if
    // the parent is reached through several intermediate scopes.
    pub(super) fn transfer(&self, child: &Scope, span: Span) -> Eval<()> {
        let base = self.0.borrow().lifetime_depth;
        let mut pending = vec![child.clone()];
        let mut cursor = 0;
        while cursor < pending.len() {
            let item = pending[cursor].clone();
            if item.identical(self) {
                return Err(error("E0301", span, "cyclic lifetime ownership").into());
            }
            let state = item.0.borrow();
            if state.lifetime_depth + base > 64 {
                return Err(error("E0301", span, "lifetime nesting exceeds 64").into());
            }
            pending.extend(state.resources.iter().cloned());
            cursor += 1;
        }
        for item in pending {
            item.0.borrow_mut().lifetime_depth += base;
        }
        self.own(child);
        Ok(())
    }

    pub(super) fn signal_connection(name: String, id: i64, module: Arc<()>) -> Self {
        let handle = Self::default();
        handle.0.borrow_mut().signal = Some((name, id, module));
        handle
    }

    pub(super) fn valid_connection(&self, module: &Arc<()>) -> bool {
        self.needs_cleanup()
            && self
                .0
                .borrow()
                .signal
                .as_ref()
                .is_some_and(|(_, _, identity)| Arc::ptr_eq(identity, module))
    }

    pub(super) fn active(&self) -> bool {
        !self.0.borrow().consumed
    }

    pub(super) fn own_cleanup(&self, handler: players::Handler) {
        let token = Scope::default();
        token.0.borrow_mut().on_cleanup = Some(handler);
        self.own(&token);
    }

    pub(super) fn own_connection(&self, id: usize) {
        let token = Scope::default();
        token.0.borrow_mut().connection = Some(id);
        self.own(&token);
    }

    pub(super) fn move_handle(&self) -> Self {
        assert!(!self.1.replace(true), "owner already moved");
        Self(self.0.clone(), Default::default())
    }
    pub(super) fn record(ty: Type, module: Arc<()>, fields: Vec<(String, Value)>) -> Self {
        let handle = Self::default();
        {
            let mut data = handle.0.borrow_mut();
            data.record = Some((ty, module));
            data.fields = fields;
        }
        handle
    }
    pub(super) fn valid_record(&self, ty: Type, module: &Arc<()>) -> bool {
        self.needs_cleanup()
            && self
                .0
                .borrow()
                .record
                .as_ref()
                .is_some_and(|(t, m)| *t == ty && Arc::ptr_eq(m, module))
    }
    pub(super) fn field(&self, name: &str) -> Value {
        self.0
            .borrow()
            .fields
            .iter()
            .find(|(n, _)| n == name)
            .unwrap()
            .1
            .clone()
    }
    pub(super) fn contains_key(&self, key: &[maps::Component]) -> bool {
        self.0.borrow().entries.iter().any(|(k, _, _)| k == key)
    }
    pub(super) fn map_edit(
        &self,
        key: Vec<maps::Component>,
        raw: Value,
        value: Option<Value>,
        limit: Option<i64>,
    ) -> Option<Value> {
        let mut data = self.0.borrow_mut();
        let pos = data.entries.iter().position(|(k, _, _)| *k == key);
        if limit.is_some_and(|n| pos.is_some() || data.entries.len() as i64 >= n) {
            return value;
        }
        let old = pos.map(|i| data.entries.remove(i).2);
        if let Some(v) = value {
            data.entries.push((key, raw, v));
        }
        old
    }
    pub(super) fn drain_entries(&self) -> Vec<(Value, Value)> {
        std::mem::take(&mut self.0.borrow_mut().entries)
            .into_iter()
            .map(|(_, k, v)| (k, v))
            .collect()
    }
    fn needs_cleanup(&self) -> bool {
        let state = self.0.borrow();
        !state.consumed && !self.1.get()
    }

    fn sealed(&self) -> bool {
        let children = self.0.borrow();
        children.first.is_some() || children.consumed
    }

    fn capture(env: &Env, moved: &[Name]) -> Env {
        let mut captures = env.clone();
        captures.scopes.clear();
        captures.incoming.clear();
        for name in moved {
            if let Some(scope) = env.scopes.get(&name.text) {
                let owner = scope.move_handle();
                captures.incoming.push(owner.clone());
                captures.scopes.insert(name.text.clone(), owner);
            } else if let Some(Value::ChannelToken(record)) =
                env.slots.get(&name.text).map(Slot::read)
            {
                let owner = record.0.move_handle();
                captures.incoming.push(owner.clone());
                captures.insert(
                    name.text.clone(),
                    Value::ChannelToken(channel::Token(owner)),
                );
            } else {
                let endpoint = env.endpoint(name).move_owner();
                captures.incoming.push(Self::endpoint(endpoint.clone()));
                captures.channels.insert(name.text.clone(), endpoint);
            }
        }
        captures
    }

    pub(super) fn spawn(&self, span: Span, body: &Block, env: &Env, moved: &[Name]) -> Eval<()> {
        if self.sealed() {
            return Err(error("R0002", span, "TaskScope sealed").into());
        }
        self.start(body.clone(), Self::capture(env, moved), None);
        Ok(())
    }

    fn start(&self, body: Block, mut captures: Env, completion: Option<Completion>) {
        let queue = captures.task.queue.clone();
        let mut queue = queue.borrow_mut();
        queue.last_id += 1;
        let task = Task {
            queue: captures.task.queue.clone(),
            id: queue.last_id,
            completion,
            ..Task::default()
        };
        self.0.borrow_mut().live.insert(task.id, task.clone());
        captures.task = task;
        queue
            .ready
            .push_back(Turn::Start(self.clone(), body, Box::new(captures)));
    }

    pub(super) async fn group(
        module: &Module,
        env: &Env,
        race: bool,
        arms: &[(Block, Vec<Name>)],
    ) -> Eval<Vec<Value>> {
        let scope = Self::default();
        scope.0.borrow_mut().results = Some(Default::default());
        scope.0.borrow_mut().race = race;
        env.task.checkpoint()?;
        for (body, moved) in arms {
            scope.spawn(body.span, body, env, moved)?;
        }
        *env.task.group.borrow_mut() = Some(scope.clone());
        let joined = scope.drain(module, &env.task, false).await;
        env.task.group.borrow_mut().take();
        let (results, winner) = {
            let mut state = scope.0.borrow_mut();
            (state.results.take().unwrap(), state.winner)
        };
        let mut delivery = Vec::new();
        let mut abandoned = Vec::new();
        for (id, value) in results {
            if joined.is_ok() && (!race || winner == Some(id)) {
                delivery.push(value);
            } else {
                channel::track_payload(&value, &mut abandoned);
            }
        }
        let masked = env.task.cleaning.replace(true);
        let mut fault = joined.err();
        release(module, &env.task, abandoned, &mut fault).await;
        env.task.cleaning.set(masked);
        if fault.is_none() {
            fault = env.task.checkpoint().err();
        }
        if fault.is_some() {
            env.task.cleaning.set(true);
            let mut owners = Vec::new();
            for value in delivery.drain(..) {
                channel::track_payload(&value, &mut owners);
            }
            release(module, &env.task, owners, &mut fault).await;
            env.task.cleaning.set(masked);
        }
        match fault {
            Some(failure) => Err(failure),
            None => Ok(delivery),
        }
    }

    fn fault(&self, failure: Diagnostic, id: usize) {
        let mut children = self.0.borrow_mut();
        if children.first.is_none() {
            children.first = Some(failure);
            for (sibling, flag) in &children.live {
                if *sibling != id {
                    flag.cancel();
                }
            }
        } else {
            attach(&mut children.first, failure);
        }
    }

    pub(super) async fn drain(&self, module: &Module, task: &Task, cancel: bool) -> Eval<()> {
        let parent = self.0.borrow_mut().parent.take().and_then(|p| p.upgrade());
        if let Some(parent) = parent {
            parent
                .borrow_mut()
                .resources
                .retain(|child| !child.identical(self));
        }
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
            let mut owners = std::mem::take(&mut state.resources);
            for (_, v) in std::mem::take(&mut state.fields) {
                channel::track_payload(&v, &mut owners);
            }
            for (_, _, v) in std::mem::take(&mut state.entries) {
                channel::track_payload(&v, &mut owners);
            }
            (owners, state.cleanup.take(), state.first.take())
        };
        let signal = self.0.borrow_mut().signal.take();
        if let Some((name, id, _)) = signal {
            let registration = module
                .signal_handlers
                .borrow_mut()
                .get_mut(&name)
                .unwrap()
                .handlers
                .remove(&id);
            if let Some(registration) = registration {
                if let Err(failure) = registration.disconnect(module, task).await {
                    attach(&mut first, failure.diagnostic());
                }
            }
        }
        if let Some(id) = self.0.borrow_mut().connection.take() {
            module.player_handlers.borrow_mut().remove(id);
        }
        let was_cleaning = task.cleaning.replace(true);
        let endpoint = self.0.borrow_mut().endpoint.take();
        if let Some(endpoint) = endpoint {
            if let Err(failure) = Box::pin(endpoint.drop_owner(module, task)).await {
                attach(&mut first, failure.diagnostic());
            }
        }
        for child in owners.into_iter().rev().filter(|c| c.needs_cleanup()) {
            if let Err(failure) = Box::pin(child.drain(module, task, true)).await {
                attach(&mut first, failure.diagnostic());
            }
        }
        let callback = self.0.borrow_mut().on_cleanup.take();
        if let Some(callback) = callback {
            let frame = Env {
                task: task.clone(),
                ..Env::default()
            };
            if let Err(failure) = Box::pin(module.deliver_handler(callback, &[], &frame)).await {
                attach(&mut first, failure.diagnostic());
            }
        }
        let lexical = self.0.borrow_mut().lexical_deinit.take();
        if let Some((body, env)) = lexical {
            if let Err(failure) = Box::pin(module.eval_block(&body, env)).await {
                attach(&mut first, failure.diagnostic());
            }
        }
        if let Some((name, fields)) = cleanup {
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
            let mut frame = Env {
                task: task.clone(),
                ..Env::default()
            };
            for ((param, _), value) in f.params.iter().zip(fields) {
                frame.insert(param.text.clone(), value);
            }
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
    #[cfg(test)]
    pub(super) fn abandoned_oneshot(&self) {
        self.queue.borrow_mut().abandoned_oneshots += 1;
    }

    fn cancel(&self) {
        self.stopping.set(true);
        if !self.cleaning.get() {
            if let Some(group) = self.group.borrow().as_ref() {
                for child in group.0.borrow().live.values() {
                    child.cancel();
                }
            }
            if let Some(key) = self.timer.take() {
                self.queue.borrow_mut().timers.remove(&key);
            }
            self.wake_receive();
        }
    }

    pub(super) fn wake_receive(&self) {
        let mut queue = self.queue.borrow_mut();
        if queue.waiting.remove(&self.id) {
            queue.ready.push_back(Turn::Resume(self.id));
        }
    }

    pub(super) async fn engine_return(
        &self,
        module: &Module,
        call: impl Future<Output = Eval<Value>>,
    ) -> Eval<Value> {
        self.checkpoint()?;
        let value = call.await?;
        if let Err(failure) = self.checkpoint() {
            let mut owners = Vec::new();
            channel::track_payload(&value, &mut owners);
            let mut fault = Some(failure);
            self.cleaning.set(true);
            release(module, self, owners, &mut fault).await;
            self.cleaning.set(false);
            return Err(fault.unwrap());
        }
        Ok(value)
    }

    // The model's timeout returns on a host turn. Cancellation cannot queue a
    // second resumption while the engine owns this suspended task.
    pub(super) async fn engine_timeout(&self) {
        self.budget.set(0);
        let mut entered = false;
        poll_fn(|_| {
            if std::mem::replace(&mut entered, true) {
                Poll::Ready(())
            } else {
                self.queue
                    .borrow_mut()
                    .ready
                    .push_back(Turn::Resume(self.id));
                Poll::Pending
            }
        })
        .await
    }

    pub(super) async fn sleep(&self, seconds: f64, span: Span) -> Eval<()> {
        self.receive_turn(false, span, || {
            let mut queue = self.queue.borrow_mut();
            queue.timer_sequence += 1;
            let key = queue.timer_sequence;
            self.timer.set(Some(key));
            queue.timers.insert(key, (seconds, self.clone()));
        })
        .await
    }

    pub(super) async fn receive_turn(
        &self,
        ready: bool,
        span: Span,
        register: impl FnOnce(),
    ) -> Eval<()> {
        self.checkpoint()?;
        if ready && self.budget.get() < 63 {
            self.budget.set(self.budget.get() + 1);
            return Ok(());
        }
        self.budget.set(0);
        self.queue.borrow_mut().waiting.insert(self.id);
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
        // A notification or cancellation removes the wait before resuming.
        // A stalled scheduler instead resumes one blocked task to unwind it.
        if self.queue.borrow_mut().waiting.remove(&self.id) {
            return Err(no_progress(span));
        }
        self.checkpoint()
    }

    fn checkpoint(&self) -> Eval<()> {
        if self.stopping.get() && !self.cleaning.get() {
            Err(Exit::Cancelled)
        } else {
            Ok(())
        }
    }

    pub(super) fn run<T>(&self, module: &Module, root: impl Future<Output = Eval<T>>) -> Eval<T> {
        let mut root = std::pin::pin!(root);
        let mut cx = Context::from_waker(Waker::noop());
        let mut parked: HashMap<usize, Pin<Box<dyn Future<Output = ()> + '_>>> = HashMap::new();
        self.queue
            .borrow_mut()
            .ready
            .push_back(Turn::Resume(self.id));
        let mut batch = VecDeque::new();
        loop {
            // Anything made ready during this batch runs in the next one.
            // Returning from run leaves no boundary marker in a reused queue.
            std::mem::swap(&mut batch, &mut self.queue.borrow_mut().ready);
            if batch.len() > 1 {
                if let Some(driver) = module.test_schedule.borrow_mut().as_mut() {
                    driver.reorder(&mut batch);
                }
            }
            for turn in batch.drain(..) {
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
                        Box::pin(run_child(module, scope, body, *env))
                            as Pin<Box<dyn Future<Output = ()>>>,
                    ),
                };
                if work.as_mut().poll(&mut cx).is_pending() {
                    parked.insert(id, work);
                }
            }
            let elections = std::mem::take(&mut self.queue.borrow_mut().elections);
            for scope in elections {
                let mut state = scope.0.borrow_mut();
                state.decided = true;
                for (id, child) in &state.live {
                    if Some(*id) != state.winner {
                        child.cancel();
                    }
                }
            }
            let mut queue = self.queue.borrow_mut();
            let elapsed = queue.wake_due_timers();
            if elapsed > 0.0 {
                // All waiters share this interval, including cancelled races.
                let mut services = module.model_services.borrow_mut();
                if !services.fixed_clock {
                    services.clock_seconds += elapsed;
                }
            }
            if queue.ready.is_empty() {
                // Let one blocked task report its own source span, release its
                // owners and cancel siblings via the normal exit path.
                let Some(&id) = queue.waiting.first() else {
                    return Err(no_progress(Span { start: 0, end: 0 }));
                };
                queue.ready.push_back(Turn::Resume(id));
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
    let mut actions = Actions {
        owners: std::mem::take(&mut env.incoming),
        ..Actions::default()
    };
    let task = env.task.clone();
    let mut produced = None;
    let mut child_fault = None;
    let source = env.source.clone();
    let mut fault = |failure: Exit| {
        if !matches!(failure, Exit::Cancelled) {
            let diagnostic = failure.diagnostic().at(&source);
            if task.completion.is_some() {
                attach(&mut child_fault, diagnostic.clone());
            }
            parent.fault(diagnostic, task.id);
        }
    };
    if task.checkpoint().is_ok() {
        let result = module.eval_statements(&body, &mut env, &mut actions).await;
        task.cleaning.set(true);
        match result {
            Ok(value) => produced = Some(value.unwrap_or(Value::Unit)),
            Err(failure) => fault(failure),
        }
        for (cleanup, captures) in actions.defers.into_iter().rev() {
            if let Err(failure) = module.eval_block(cleanup, captures).await {
                fault(failure);
            }
        }
    }
    task.cleaning.set(true);
    for scope in actions.owners.into_iter().rev() {
        if scope.needs_cleanup() {
            if let Err(failure) = scope.drain(module, &task, true).await {
                fault(failure);
            }
        }
    }
    if let Some(cell) = &task.completion {
        submission::publish(cell, module, &task, child_fault, produced.clone());
    }
    if let Some(value) = produced {
        let mut state = parent.0.borrow_mut();
        if let Some(results) = &mut state.results {
            results.insert(task.id, value);
            if state.race && !state.decided && !task.stopping.get() && state.first.is_none() {
                if state.winner.is_none() {
                    task.queue.borrow_mut().elections.push(parent.clone());
                }
                state.winner = Some(state.winner.map_or(task.id, |id| id.min(task.id)));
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
                if let Ok(Some(value)) = &result {
                    let mut owners = Vec::new();
                    channel::track_payload(value, &mut owners);
                    let masked = env.task.cleaning.replace(true);
                    let mut fault = Some(failure);
                    release(module, &env.task, owners, &mut fault).await;
                    env.task.cleaning.set(masked);
                    result = Err(fault.unwrap());
                    continue;
                }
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
    fn reused_queue_detects_an_unwakeable_root() {
        let module = crate::compile("fn noop() {}").unwrap();
        let task = Task::default();
        assert!(task.run(&module, async { Ok(()) }).is_ok());
        let failure = task
            .run(&module, std::future::pending::<Eval<()>>())
            .unwrap_err();
        assert_eq!(failure.diagnostic().code, "R0007");
    }

    #[test]
    fn cancelled_engine_owner_waits_for_return_and_disposes_it_once() {
        let module = crate::compile("resource Lease { async close {} } resource record Reply { lease: Lease } fn read() -> Reply uses yields { let lease = Lease.new(); Reply { lease } }").unwrap();
        let task = Task::default();
        let returned = Cell::new(false);
        let mut call = std::pin::pin!(task.engine_return(&module, async {
            poll_fn(|_| {
                if returned.get() {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
            Ok(module.run("read", &[])?)
        }));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(call.as_mut().poll(&mut cx).is_pending());
        task.cancel();
        assert!(task.queue.borrow().ready.is_empty());
        assert!(call.as_mut().poll(&mut cx).is_pending());
        assert!(module.resource_counts().is_empty());
        returned.set(true);
        assert!(matches!(
            call.as_mut().poll(&mut cx),
            Poll::Ready(Err(Exit::Cancelled))
        ));
        let counts = module.resource_counts()["__release_Lease"];
        assert_eq!((counts.acquired, counts.released), (1, 1));
    }

    #[test]
    fn cancelled_receiver_keeps_its_notification_payload() {
        for cancel_first in [false, true] {
            let (tx, rx) = Channel::pair(false);
            let task = Task::default();
            let mut receive = std::pin::pin!(rx.receive(&task, Span { start: 0, end: 0 }));
            let mut cx = Context::from_waker(Waker::noop());
            assert!(receive.as_mut().poll(&mut cx).is_pending());
            if cancel_first {
                task.cancel();
            }
            tx.send(Value::Int(7)).unwrap();
            if !cancel_first {
                task.cancel();
            }
            assert!(matches!(
                receive.as_mut().poll(&mut cx),
                Poll::Ready(Err(Exit::Cancelled))
            ));
            assert_eq!(task.queue.borrow().ready.len(), 1);
            assert_eq!(rx.finish(), [Value::Int(7)]);
        }
    }
}
