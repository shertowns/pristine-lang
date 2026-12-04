//! Deterministic engine tree for reference evaluation. Lookup observes the
//! current tree immediately. The engine host controls real suspension.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

#[derive(Clone, Debug)]
pub struct ModelInstance(Arc<Node>);

#[derive(Debug)]
struct Node {
    class: String,
    name: RwLock<String>,
    children: RwLock<Vec<ModelInstance>>,
    playing: bool,
    archivable: bool,
    user_id: Option<i64>,
    kicks: RwLock<Vec<String>>,
    disposed: AtomicBool,
    owned: AtomicBool,
}

impl PartialEq for ModelInstance {
    fn eq(&self, rhs: &Self) -> bool {
        Arc::ptr_eq(&self.0, &rhs.0)
    }
}

impl ModelInstance {
    pub fn new(
        class: &str,
        name: &str,
        children: Vec<Self>,
        playing: bool,
        archivable: bool,
    ) -> Self {
        Self(Arc::new(Node {
            class: class.into(),
            name: RwLock::new(name.into()),
            children: RwLock::new(children),
            playing,
            archivable,
            user_id: None,
            kicks: Default::default(),
            disposed: AtomicBool::new(false),
            owned: AtomicBool::new(false),
        }))
    }

    pub(crate) fn identity(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    pub fn player(name: &str, user_id: i64) -> Self {
        let mut player = Self::new("Player", name, vec![], false, false);
        Arc::get_mut(&mut player.0).unwrap().user_id = Some(user_id);
        player
    }

    pub fn kick_messages(&self) -> Vec<String> {
        self.0.kicks.read().unwrap().clone()
    }

    pub(crate) fn valid(&self, class: HandleClass) -> bool {
        if class == HandleClass::Player {
            return self.0.class == "Player" && self.0.user_id.is_some();
        }
        !self.0.disposed.load(Ordering::Relaxed)
            && !self.0.owned.load(Ordering::Relaxed)
            && matches!(self.0.class.as_str(), "Folder" | "AudioPlayer")
            && (class == HandleClass::Instance || self.0.class == class.name())
    }

    fn clone_tree(&self, owned: bool) -> Self {
        let copy = Node {
            class: self.0.class.clone(),
            name: RwLock::new(self.0.name.read().unwrap().clone()),
            children: RwLock::new(
                self.0
                    .children
                    .read()
                    .unwrap()
                    .iter()
                    .filter(|child| child.0.archivable)
                    .map(|child| child.clone_tree(false))
                    .collect(),
            ),
            playing: self.0.playing,
            archivable: self.0.archivable,
            owned: AtomicBool::new(owned),
            user_id: None,
            kicks: Default::default(),
            disposed: AtomicBool::new(false),
        };
        Self(Arc::new(copy))
    }
}

impl Module {
    pub fn set_model_players(&self, players: Vec<ModelInstance>) {
        self.model_players.replace(players);
    }

    pub(crate) fn model_operation(
        &self,
        op: engine::Operation,
        args: &[Value],
        ty: Type,
        span: Span,
    ) -> Result<Value> {
        use engine::Operation::*;
        if op == GetPlayers {
            return Ok(Value::Array(
                self.model_players
                    .borrow()
                    .iter()
                    .filter(|p| p.valid(HandleClass::Player))
                    .cloned()
                    .map(Value::Engine)
                    .collect(),
            ));
        }
        let [Value::Engine(receiver), rest @ ..] = args else {
            return Err(error("E0301", span, "expected an engine handle"));
        };
        let node = &receiver.0;
        if matches!(op, UserId | UnderPlayers | Kick) {
            if !receiver.valid(HandleClass::Player) {
                return Err(error("E0301", span, "invalid Player handle"));
            }
            return Ok(match op {
                UserId => Value::Int(
                    node.user_id
                        .filter(|n| (-MAX_INT..=MAX_INT).contains(n))
                        .ok_or_else(|| error("E0301", span, "invalid Player.UserId"))?,
                ),
                UnderPlayers => Value::Bool(self.model_players.borrow().contains(receiver)),
                Kick => {
                    let [Value::String(message)] = rest else {
                        unreachable!()
                    };
                    node.kicks.write().unwrap().push(message.clone());
                    Value::Unit
                }
                _ => unreachable!(),
            });
        }
        if op == Dispose {
            if !node.owned.swap(false, Ordering::Relaxed) {
                return Err(error("E0301", span, "invalid clone owner"));
            }
            node.disposed.store(true, Ordering::Relaxed);
            self.resource_counts
                .borrow_mut()
                .entry("OwnedInstance".into())
                .or_default()
                .released += 1;
            return Ok(Value::Bool(true));
        }
        if op == ParentTo {
            let [Value::Engine(parent)] = rest else {
                unreachable!()
            };
            if !parent.valid(HandleClass::Instance) {
                self.model_operation(Dispose, &args[..1], Type::Bool, span)?;
                return Err(error("E0301", span, "invalid or protected engine parent"));
            }
            if !node.owned.swap(false, Ordering::Relaxed) {
                return Err(error("E0301", span, "invalid clone owner"));
            }
            parent.0.children.write().unwrap().push(receiver.clone());
            self.resource_counts
                .borrow_mut()
                .entry("OwnedInstance".into())
                .or_default()
                .transferred += 1;
            return Ok(Value::Engine(receiver.clone()));
        }
        let class = if op == IsPlaying {
            HandleClass::AudioPlayer
        } else {
            HandleClass::Instance
        };
        if !receiver.valid(class) {
            return Err(error("E0301", span, "invalid or protected engine receiver"));
        }
        Ok(match op {
            WaitForChild => {
                let [Value::String(name), Value::Number(timeout)] = rest else {
                    unreachable!()
                };
                if !timeout.is_finite() || *timeout <= 0.0 {
                    return Err(error("E0301", span, "timeout must be finite and positive"));
                }
                let children = node.children.read().unwrap();
                let child = children
                    .iter()
                    .find(|child| *child.0.name.read().unwrap() == *name)
                    .filter(|child| child.valid(HandleClass::Instance));
                self.option_value(ty, child.cloned().map(Value::Engine))
            }
            Clone => self.option_value(
                ty,
                node.archivable.then(|| {
                    let copy = receiver.clone_tree(true);
                    self.resource_counts
                        .borrow_mut()
                        .entry("OwnedInstance".into())
                        .or_default()
                        .acquired += 1;
                    Value::Engine(copy)
                }),
            ),
            AsInstance => args[0].clone(),
            Name => Value::String(node.name.read().unwrap().clone()),
            SetName => {
                let [Value::String(name)] = rest else {
                    unreachable!()
                };
                node.name.write().unwrap().clone_from(name);
                Value::Unit
            }
            ClassName => Value::String(node.class.clone()),
            IsAudioPlayer => Value::Bool(node.class == "AudioPlayer"),
            IsPlaying => Value::Bool(node.playing),
            _ => unreachable!(),
        })
    }
}
