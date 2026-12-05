//! Deterministic engine tree for reference evaluation. Lookup observes the
//! current tree immediately. The engine host controls real suspension.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock, Weak};

// Moving a node changes its parent and both child lists as one tree edit.
static TREE_EDIT: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
pub struct ModelInstance(Arc<Node>);

#[derive(Debug)]
struct Node {
    class: String,
    name: RwLock<String>,
    children: RwLock<Vec<ModelInstance>>,
    parent: RwLock<Weak<Node>>,
    playing: bool,
    archivable: bool,
    pivot: RwLock<spatial::Pose>,
    reference: RwLock<Weak<Node>>,
    hull_size: RwLock<Option<spatial::Vector>>,
    user_id: Option<i64>,
    kicks: RwLock<Vec<String>>,
    character: RwLock<Option<ModelInstance>>,
    disposed: AtomicBool,
    owned: AtomicBool,
}

impl PartialEq for ModelInstance {
    fn eq(&self, rhs: &Self) -> bool {
        Arc::ptr_eq(&self.0, &rhs.0)
    }
}

impl ModelInstance {
    pub(crate) fn model_user_id(&self) -> Option<i64> {self.0.user_id}
    pub fn new(
        class: &str,
        name: &str,
        children: Vec<Self>,
        playing: bool,
        archivable: bool,
    ) -> Self {
        let node = Self(Arc::new(Node {
            class: class.into(),
            name: RwLock::new(name.into()),
            children: Default::default(),
            parent: Default::default(),
            playing,
            archivable,
            pivot: Default::default(),
            reference: Default::default(),
            hull_size: Default::default(),
            user_id: None,
            kicks: Default::default(),
            character: Default::default(),
            disposed: AtomicBool::new(false),
            owned: AtomicBool::new(false),
        }));
        for child in children {
            child.set_parent(Some(&node));
        }
        node
    }

    pub(crate) fn identity(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    pub fn player(name: &str, user_id: i64) -> Self {
        let mut player = Self::new("Player", name, vec![], false, false);
        Arc::get_mut(&mut player.0).unwrap().user_id = Some(user_id);
        player
    }

    /// Assign the server host's current character, including a respawn or removal.
    pub fn set_character(&self, character: Option<Self>) {
        assert!(self.valid(HandleClass::Player));
        assert!(character
            .as_ref()
            .is_none_or(|h| h.valid(HandleClass::Model)));
        *self.0.character.write().unwrap() = character;
    }

    /// Reparent or detach a host fixture. A node has at most one parent.
    pub fn set_parent(&self, parent: Option<&Self>) {
        let _edit = TREE_EDIT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(parent) = parent {
            assert!(parent != self && !parent.under(self), "cyclic model tree");
        }
        let mut link = self.0.parent.write().unwrap();
        if let Some(previous) = link.upgrade() {
            previous
                .children
                .write()
                .unwrap()
                .retain(|child| child != self);
        }
        if let Some(parent) = parent {
            parent.0.children.write().unwrap().push(self.clone());
            *link = Arc::downgrade(&parent.0);
        } else {
            *link = Weak::new();
        }
    }

    fn under(&self, ancestor: &Self) -> bool {
        let mut next = self.0.parent.read().unwrap().upgrade();
        while let Some(node) = next {
            if Arc::ptr_eq(&node, &ancestor.0) {
                return true;
            }
            next = node.parent.read().unwrap().upgrade();
        }
        false
    }

    pub fn kick_messages(&self) -> Vec<String> {
        self.0.kicks.read().unwrap().clone()
    }

    pub(crate) fn lookup_scene(&self, scene: &contracts::Scene) -> Option<Self> {
        let _edit = TREE_EDIT.lock().unwrap_or_else(|e| e.into_inner());
        let mut current = self.clone();
        for (index, name) in scene.path.iter().enumerate() {
            let child = {
                let children = current.0.children.read().unwrap();
                let mut matching = children.iter().filter(|child| {
                    if index == 0 { child.0.class == *name }
                    else { *child.0.name.read().unwrap() == *name }
                });
                let child = matching.next()?.clone();
                if matching.next().is_some() { return None; }
                child
            };
            if index > 0 && index + 1 < scene.path.len()
                && !matches!(child.0.class.as_str(), "Folder" | "Model") { return None; }
            current = child;
        }
        current.valid(scene.class).then_some(current)
    }

    pub(crate) fn valid(&self, class: HandleClass) -> bool {
        if class == HandleClass::Model {
            return self.0.class == "Model";
        }
        if class == HandleClass::Player {
            return self.0.class == "Player" && self.0.user_id.is_some();
        }
        !self.0.disposed.load(Ordering::Relaxed)
            && !self.0.owned.load(Ordering::Relaxed)
            && matches!(self.0.class.as_str(), "Folder" | "AudioPlayer")
            && (class == HandleClass::Instance || self.0.class == class.name())
    }

    fn clone_tree(&self, owned: bool) -> Self {
        fn copy_subtree(
            source: &ModelInstance,
            copies: &mut std::collections::HashMap<usize, ModelInstance>,
            references: &mut Vec<(ModelInstance, ModelInstance)>,
        ) -> ModelInstance {
            let children = source.0.children.read().unwrap().clone();
            let copy = ModelInstance::new(
                &source.0.class,
                &source.0.name.read().unwrap(),
                children
                    .iter()
                    .filter(|child| child.0.archivable)
                    .map(|child| copy_subtree(child, copies, references))
                    .collect(),
                source.0.playing,
                source.0.archivable,
            );
            if let Some(target) = source.0.reference.read().unwrap().upgrade() {
                references.push((copy.clone(), ModelInstance(target)));
            }
            *copy.0.hull_size.write().unwrap() = *source.0.hull_size.read().unwrap();
            *copy.0.pivot.write().unwrap() = *source.0.pivot.read().unwrap();
            copies.insert(source.identity(), copy.clone());
            copy
        }
        let mut copies = std::collections::HashMap::new();
        let mut references = Vec::new();
        let root = copy_subtree(self, &mut copies, &mut references);
        // Roblox remaps references into the cloned subtree, preserving external targets.
        for (reference, target) in references {
            reference.set_object_value(Some(copies.get(&target.identity()).unwrap_or(&target)));
        }
        root.0.owned.store(owned, Ordering::Relaxed);
        root
    }
}

mod spatial_host;

impl Module {
    /// Install the reference host's DataModel tree. Every scene call reads its current children.
    pub fn set_model_scene(&self, root: ModelInstance) {
        self.model_scene.replace(Some(root));
    }

    /// Inject the next host entropy observation without changing the pure gameplay stream.
    pub fn queue_model_gameplay_seed(&self, seed: i64) -> Result<()> {
        if !(1..=2147483646).contains(&seed) {
            return Err(error("E0301",Span{start:0,end:0},"gameplay seed must be in 1..=2147483646"));
        }
        self.gameplay_seeds.borrow_mut().push_back(seed);
        Ok(())
    }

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
        if let Spatial(op) = op { return self.model_spatial(op,args,ty,span); }
        if op == GameplaySeed {
            return self.gameplay_seeds.borrow_mut().pop_front().map(Value::Int)
                .ok_or_else(||error("E0301",span,"reference host has no queued gameplay seed"));
        }
        if op == LogCustomEvent {
            let [Value::Engine(player), Value::String(name), Value::Number(value)] = args else {
                return Err(error("E0301", span, "expected Player, event name and value"));
            };
            if let Some(user) = player.0.user_id {
                self.analytics_events.borrow_mut().push((user, name.clone(), *value));
            }
            return Ok(Value::Unit);
        }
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
        if matches!(
            op,
            UserId | UnderPlayers | Character | CurrentCharacter | RenameCharacter | Kick
        ) {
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
                Character => self.option_value(
                    ty,
                    node.character.read().unwrap().clone().map(Value::Engine),
                ),
                CurrentCharacter | RenameCharacter => {
                    let [Value::Engine(model), args @ ..] = rest else {
                        unreachable!()
                    };
                    if !model.valid(HandleClass::Model) {
                        return Err(error("E0301", span, "invalid character model"));
                    }
                    let current = node.character.read().unwrap();
                    if op == CurrentCharacter {
                        Value::Bool(current.as_ref() == Some(model))
                    } else {
                        if current.as_ref() != Some(model) {
                            return Err(error("E0301", span, "character changed"));
                        }
                        let [Value::String(name)] = args else {
                            unreachable!()
                        };
                        model.0.name.write().unwrap().clone_from(name);
                        Value::Unit
                    }
                }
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
            receiver.set_parent(Some(parent));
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
            Under | RenameUnder => {
                let [Value::Engine(ancestor), args @ ..] = rest else {
                    unreachable!()
                };
                if !ancestor.valid(HandleClass::Instance) {
                    return Err(error("E0301", span, "invalid or protected ancestor"));
                }
                let _edit = TREE_EDIT.lock().unwrap_or_else(|e| e.into_inner());
                let under = receiver.under(ancestor);
                if op == Under {
                    Value::Bool(under)
                } else {
                    if !under {
                        return Err(error("E0301", span, "ancestry changed"));
                    }
                    let [Value::String(name)] = args else {
                        unreachable!()
                    };
                    node.name.write().unwrap().clone_from(name);
                    Value::Unit
                }
            }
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

    pub(crate) fn model_property_read(
        &self,
        class: HandleClass,
        prop: bindings::properties::PropertyId,
        receiver: &Value,
        span: Span,
    ) -> Result<Value> {
        let Value::Engine(handle) = receiver else {
            return Err(error("E0301", span, "expected an engine handle"));
        };
        if !handle.valid(class) {
            return Err(error("E0301", span, "invalid or protected engine receiver"));
        }
        let spec = bindings::properties::get(prop);
        match spec.name {
            "Name" => Ok(Value::String(handle.0.name.read().unwrap().clone())),
            "ClassName" => Ok(Value::String(handle.0.class.clone())),
            "IsPlaying" => Ok(Value::Bool(handle.0.playing)),
            "Archivable" => Ok(Value::Bool(handle.0.archivable)),
            other => Err(error(
                "E0301",
                span,
                format!(
                    "reference model does not emulate Roblox property {}.{}",
                    class.name(),
                    other
                ),
            )),
        }
    }

    pub(crate) fn model_property_write(
        &self,
        class: HandleClass,
        prop: bindings::properties::PropertyId,
        receiver: &Value,
        value: &Value,
        span: Span,
    ) -> Result<Value> {
        let Value::Engine(handle) = receiver else {
            return Err(error("E0301", span, "expected an engine handle"));
        };
        if !handle.valid(class) {
            return Err(error("E0301", span, "invalid or protected engine receiver"));
        }
        let spec = bindings::properties::get(prop);
        match (spec.name, value) {
            ("Name", Value::String(name)) => {
                handle.0.name.write().unwrap().clone_from(name);
                Ok(Value::Unit)
            }
            (other, _) => Err(error(
                "E0301",
                span,
                format!(
                    "reference model does not emulate writing Roblox property {}.{}",
                    class.name(),
                    other
                ),
            )),
        }
    }
}
