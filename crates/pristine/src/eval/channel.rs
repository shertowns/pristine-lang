use super::*;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};

#[derive(Clone)]
pub struct Sender {
    pub(super) channel: Channel,
    pub(super) module: Arc<()>,
    pub(super) ty: Type,
}
impl std::fmt::Debug for Sender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sender")
    }
}
impl PartialEq for Sender {
    fn eq(&self, rhs: &Self) -> bool {
        Rc::ptr_eq(&self.channel.state, &rhs.channel.state)
    }
}
#[derive(Clone)]
pub struct Token(pub(super) Scope);
impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ChannelToken")
    }
}
impl PartialEq for Token {
    fn eq(&self, rhs: &Self) -> bool {
        self.0.identical(&rhs.0)
    }
}

#[derive(Clone)]
pub(super) struct Channel {
    state: Rc<RefCell<State>>,
    sender: bool,
    live: Rc<Cell<bool>>,
}

#[derive(Default)]
struct State {
    one: bool,
    sent: bool,
    sealed: bool,
    items: VecDeque<Value>,
    reader: Option<Task>,
}

impl State {
    fn notify(&mut self) {
        if let Some(reader) = self.reader.take() {
            reader.wake_receive();
        }
    }
}

impl Channel {
    pub fn transfer(&self, token: &Scope) -> Value {
        let owner = Scope::default();
        owner.own(token);
        Value::ChannelToken(Token(owner))
    }

    pub fn pair(one: bool) -> (Self, Self) {
        let state = Rc::new(RefCell::new(State {
            one,
            ..State::default()
        }));
        let issue = |sender| Self {
            state: state.clone(),
            sender,
            live: Rc::new(Cell::new(true)),
        };
        (issue(true), issue(false))
    }
    pub fn move_owner(&self) -> Self {
        assert!(self.live.get(), "channel endpoint moved or dropped");
        let s = self.state.borrow();
        if self.sender && !s.one {
            return self.clone();
        }
        assert!(
            if self.sender { !s.sent } else { !s.sealed },
            "channel endpoint consumed"
        );
        self.live.set(false);
        Self {
            state: self.state.clone(),
            sender: self.sender,
            live: Rc::new(Cell::new(true)),
        }
    }

    pub async fn drop_owner(&self, module: &Module, task: &Task) -> Eval<()> {
        if self.sender && !self.state.borrow().one {
            return Ok(());
        }
        if !self.live.replace(false) {
            return Ok(());
        }
        let items = {
            let mut state = self.state.borrow_mut();
            if self.sender {
                #[cfg(test)]
                if !state.sent {
                    task.abandoned_oneshot();
                }
                state.sent = true;
                state.notify();
                return Ok(());
            }
            state.sealed = true;
            state.notify();
            std::mem::take(&mut state.items)
        };
        let mut tokens = Vec::new();
        for item in &items {
            track_payload(item, &mut tokens);
        }
        if !tokens.is_empty() {
            let collector = Scope::default();
            for token in tokens {
                collector.own(&token);
            }
            Box::pin(collector.drain(module, task, true)).await?;
        }
        Ok(())
    }
    pub fn send(&self, value: Value) -> std::result::Result<(), Value> {
        let mut s = self.state.borrow_mut();
        assert!(self.sender && self.live.get() && !(s.one && s.sent));
        s.sent = true;
        if s.sealed {
            return Err(value);
        }
        s.items.push_back(value);
        s.notify();
        Ok(())
    }
    pub fn dispose(&self) {
        let mut s = self.state.borrow_mut();
        assert!(self.sender && self.live.get() && s.one && !s.sent);
        s.sent = true;
        s.notify();
    }
    pub fn finish(&self) -> Vec<Value> {
        let mut s = self.state.borrow_mut();
        assert!(!self.sender && self.live.get() && !s.sealed);
        s.sealed = true;
        s.notify();
        s.items.drain(..).collect()
    }
    pub async fn receive(&self, task: &Task, span: Span) -> Eval<Option<Value>> {
        assert!(!self.sender && self.live.get() && !self.state.borrow().sealed);
        let ready = {
            let s = self.state.borrow();
            !s.items.is_empty() || s.sealed || s.one && s.sent
        };
        let turn = task
            .receive_turn(ready, span, || {
                self.state.borrow_mut().reader = Some(task.clone())
            })
            .await;
        self.state.borrow_mut().reader.take();
        turn?;
        Ok(self.state.borrow_mut().items.pop_front())
    }
}

// A send rejection or receive hands ownership to the expression's caller.
// A token or an optional token is the only supported owned payload shape.
pub(super) fn track_payload(value: &Value, owners: &mut Vec<Scope>) {
    match value {
        Value::Sender(endpoint) => owners.push(Scope::endpoint(endpoint.channel.clone())),
        Value::ChannelToken(token) => owners.push(token.0.clone()),
        Value::Aggregate(sum) => {
            for (_, payload) in &sum.fields {
                track_payload(payload, owners)
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_receiver_outlives_creator_and_rejected_work_releases_it_once() {
        let module = crate::compile("fn release() {}").unwrap();
        let name = module.functions[0].name.clone();
        let task = Task::default();
        for unwind in [false, true] {
            task.run(&module, async {
                let (tx, rx) = Channel::pair(false);
                let token = Scope::token(Some(&name), vec![]);
                tx.send(tx.transfer(&token)).unwrap();
                let captured = rx.move_owner();
                let mut creator = Env {
                    task: task.clone(),
                    incoming: vec![Scope::endpoint(rx)],
                    ..Env::default()
                };
                creator.scopes.insert("original".into(), token);
                let span = name.span;
                let statements = if unwind {
                    vec![Statement::Assert(Expr {
                        kind: ExprKind::Bool(false),
                        span,
                        ty: Some(Type::Bool),
                    })]
                } else {
                    vec![]
                };
                let body = Block {
                    statements,
                    span,
                    value: None,
                };
                assert_eq!(module.eval_block(&body, creator).await.is_err(), unwind);
                assert!(tx.send(Value::Int(17)).is_ok());
                let prior = module
                    .resource_counts()
                    .get(&name.text)
                    .map_or(0, |c| c.released);
                // The caller still owns work after rejection. Its single cleanup
                // ticket also covers the queued token when run never starts.
                let rejected = Scope::endpoint(captured.clone());
                assert!(rejected.drain(&module, &task, true).await.is_ok());
                assert!(captured.drop_owner(&module, &task).await.is_ok());
                assert_eq!(tx.send(Value::Int(19)), Err(Value::Int(19)));
                assert_eq!(module.resource_counts()[&name.text].released, prior + 1);
                Ok(())
            })
            .map_err(Exit::diagnostic)
            .unwrap();
        }
    }

    #[test]
    fn moved_oneshot_sender_remains_independent() {
        let module = crate::compile("fn noop() {}").unwrap();
        let task = Task::default();
        task.run(&module, async {
            for send in [false, true] {
                let (tx, rx) = Channel::pair(true);
                let writer = tx.move_owner();
                let reader = rx.move_owner();
                tx.drop_owner(&module, &task).await.unwrap_or_else(|_| panic!("creator sender cleanup"));
                rx.drop_owner(&module, &task).await.unwrap_or_else(|_| panic!("creator receiver cleanup"));
                if send { writer.send(Value::Int(5)).unwrap(); }
                assert!(writer.drop_owner(&module, &task).await.is_ok());
                assert!(writer.drop_owner(&module, &task).await.is_ok());
                let span = module.functions[0].name.span;
                assert!(matches!(reader.receive(&task, span).await, Ok(value) if value == send.then_some(Value::Int(5))));
            }
            let (tx, rx) = Channel::pair(true);
            let writer = tx.move_owner();
            assert!(rx.drop_owner(&module, &task).await.is_ok());
            assert_eq!(writer.send(Value::Int(4)), Err(Value::Int(4)));
            Ok(())
        }).map_err(Exit::diagnostic).unwrap();
    }
}
