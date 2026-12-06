//! Deterministic engine tree for reference evaluation. Lookup observes the
//! current tree immediately. The engine host controls real suspension.
use super::*;
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock, Weak};

// Moving a node changes its parent and both child lists as one tree edit.
static TREE_EDIT: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Default)]
pub(crate) struct ModelServices {
    pub(crate) datastores: HashMap<(String, String), String>,
    pub(crate) http_responses: HashMap<String, String>,
    pub(crate) game_passes: std::collections::HashSet<(i64, i64)>,
    pub(crate) messages: Vec<(String, String)>,
    pub(crate) purchase_prompts: Vec<(i64, i64, bool)>,
}

#[derive(Clone, Debug)]
enum AttrValue {
    String(String),
    Number(f64),
    Bool(bool),
}

#[derive(Clone, Debug)]
enum PropValue {
    Bool(bool),
    Int(i64),
    Number(f64),
    String(String),
    Spatial(spatial::SpatialValue),
}

impl PropValue {
    fn to_value(&self) -> Value {
        match self {
            Self::Bool(b) => Value::Bool(*b),
            Self::Int(n) => Value::Int(*n),
            Self::Number(n) => Value::Number(*n),
            Self::String(s) => Value::String(s.clone()),
            Self::Spatial(v) => Value::Spatial(v.clone()),
        }
    }

    fn from_value(v: &Value) -> Option<Self> {
        Some(match v {
            Value::Bool(b) => Self::Bool(*b),
            Value::Int(n) => Self::Int(*n),
            Value::Number(n) => Self::Number(*n),
            Value::String(s) => Self::String(s.clone()),
            Value::Spatial(s) => Self::Spatial(s.clone()),
            _ => return None,
        })
    }

    fn default_for(ty: bindings::properties::PropertyType) -> Value {
        use bindings::properties::PropertyType;
        match ty {
            PropertyType::Bool => Value::Bool(false),
            PropertyType::Int => Value::Int(0),
            PropertyType::Number => Value::Number(0.0),
            PropertyType::String => Value::String(String::new()),
            PropertyType::Spatial(kind) => Value::Spatial(spatial::SpatialValue::default_for(kind)),
        }
    }
}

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
    attributes: RwLock<HashMap<String, AttrValue>>,
    properties: RwLock<HashMap<String, PropValue>>,
    tags: RwLock<BTreeSet<String>>,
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
            attributes: Default::default(),
            properties: Default::default(),
            tags: Default::default(),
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
            && engine::ORDINARY_CLASSES.contains(&self.0.class.as_str())
            && (class == HandleClass::Instance
                || self.0.class == class.name()
                || bindings::properties::is_a(&self.0.class, class.name()))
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
            *copy.0.attributes.write().unwrap() = source.0.attributes.read().unwrap().clone();
            *copy.0.properties.write().unwrap() = source.0.properties.read().unwrap().clone();
            *copy.0.tags.write().unwrap() = source.0.tags.read().unwrap().clone();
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

    /// Configure a mock HTTP response body for `Engine.httpGet` / `Engine.httpPost` in tests.
    pub fn set_model_http_response(&self, url: &str, body: &str) {
        self.model_services
            .borrow_mut()
            .http_responses
            .insert(url.to_owned(), body.to_owned());
    }

    /// Configure mock game-pass ownership for `Engine.userOwnsGamePass` in tests.
    pub fn set_model_game_pass(&self, user_id: i64, pass_id: i64, owned: bool) {
        let mut svc = self.model_services.borrow_mut();
        if owned {
            svc.game_passes.insert((user_id, pass_id));
        } else {
            svc.game_passes.remove(&(user_id, pass_id));
        }
    }

    /// Drain messages published via `Engine.messagingPublish` during tests.
    pub fn take_model_messages(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.model_services.borrow_mut().messages)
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
        if op == FindChild {
            let [Value::Engine(parent), Value::String(name)] = args else {
                return Err(error("E0301", span, "findChild requires parent and name"));
            };
            if !(parent.valid(HandleClass::Instance) || parent.valid(HandleClass::Model)) {
                return Err(error("E0301", span, "invalid or protected engine receiver"));
            }
            let children = parent.0.children.read().unwrap();
            let found = children
                .iter()
                .find(|child| *child.0.name.read().unwrap() == *name)
                .filter(|child| child.valid(HandleClass::Instance) || child.valid(HandleClass::Model))
                .cloned()
                .map(Value::Engine);
            return Ok(self.option_value(ty, found));
        }
        if let Narrow(target) = op {
            let [Value::Engine(handle)] = args else {
                return Err(error("E0301", span, "handle cast requires an engine handle"));
            };
            let matched = handle.valid(target).then(|| Value::Engine(handle.clone()));
            return Ok(self.option_value(ty, matched));
        }
        if op == Create {
            let [Value::String(class_name), Value::Engine(parent)] = args else {
                return Err(error("E0301", span, "create requires className and parent"));
            };
            if !(parent.valid(HandleClass::Instance) || parent.valid(HandleClass::Model)) {
                return Err(error("E0301", span, "invalid or protected engine parent"));
            }
            let allowed = engine::ORDINARY_CLASSES.contains(&class_name.as_str()) || class_name == "Model";
            let created = allowed.then(|| {
                let inst = ModelInstance::new(class_name, class_name, vec![], false, true);
                inst.set_parent(Some(parent));
                Value::Engine(inst)
            });
            return Ok(self.option_value(ty, created));
        }
        if op == GetTagged {
            let [Value::String(tag)] = args else {
                return Err(error("E0301", span, "getTagged requires a tag"));
            };
            let mut found = Vec::new();
            fn walk(node: &ModelInstance, tag: &str, out: &mut Vec<Value>) {
                if (node.valid(HandleClass::Instance) || node.valid(HandleClass::Model))
                    && node.0.tags.read().unwrap().contains(tag)
                {
                    out.push(Value::Engine(node.clone()));
                }
                let children = node.0.children.read().unwrap().clone();
                for child in children {
                    walk(&child, tag, out);
                }
            }
            if let Some(root) = self.model_scene.borrow().as_ref() {
                walk(root, tag, &mut found);
            }
            return Ok(Value::Array(found));
        }
        match op {
            DatastoreGet => {
                let [Value::String(store), Value::String(key)] = args else {
                    return Err(error("E0301", span, "datastoreGet requires store and key"));
                };
                let Some(Applied::Result(opt_ty, _)) = Applied::of(ty, &self.applied) else {
                    unreachable!()
                };
                let found = self
                    .model_services
                    .borrow()
                    .datastores
                    .get(&(store.clone(), key.clone()))
                    .cloned()
                    .map(Value::String);
                let inner = self.option_value(opt_ty, found);
                return Ok(self.variant_value(ty, "Ok", Some(inner)));
            }
            DatastoreSet => {
                let [Value::String(store), Value::String(key), Value::String(value)] = args else {
                    return Err(error("E0301", span, "datastoreSet requires store, key, and value"));
                };
                self.model_services
                    .borrow_mut()
                    .datastores
                    .insert((store.clone(), key.clone()), value.clone());
                return Ok(self.variant_value(ty, "Ok", Some(Value::Unit)));
            }
            DatastoreRemove => {
                let [Value::String(store), Value::String(key)] = args else {
                    return Err(error("E0301", span, "datastoreRemove requires store and key"));
                };
                self.model_services
                    .borrow_mut()
                    .datastores
                    .remove(&(store.clone(), key.clone()));
                return Ok(self.variant_value(ty, "Ok", Some(Value::Unit)));
            }
            MessagingPublish => {
                let [Value::String(topic), Value::String(message)] = args else {
                    return Err(error("E0301", span, "messagingPublish requires topic and message"));
                };
                self.model_services
                    .borrow_mut()
                    .messages
                    .push((topic.clone(), message.clone()));
                return Ok(self.variant_value(ty, "Ok", Some(Value::Unit)));
            }
            UserOwnsGamePass => {
                let [Value::Int(user_id), Value::Int(pass_id)] = args else {
                    return Err(error("E0301", span, "userOwnsGamePass requires userId and passId"));
                };
                let owns = self
                    .model_services
                    .borrow()
                    .game_passes
                    .contains(&(*user_id, *pass_id));
                return Ok(self.variant_value(ty, "Ok", Some(Value::Bool(owns))));
            }
            HttpGet | HttpPost => {
                let Some(Value::String(url)) = args.first() else {
                    return Err(error("E0301", span, "HTTP operation requires url"));
                };
                let found = self.model_services.borrow().http_responses.get(url).cloned();
                return Ok(match found {
                    Some(body) => self.variant_value(ty, "Ok", Some(Value::String(body))),
                    None => self.variant_value(
                        ty,
                        "Err",
                        Some(Value::String(format!("no mock HTTP response for {url}"))),
                    ),
                });
            }
            PromptProductPurchase | PromptGamePassPurchase => {
                if let [Value::Engine(player), Value::Int(item_id)] = args {
                    if let Some(uid) = player.0.user_id {
                        self.model_services.borrow_mut().purchase_prompts.push((
                            uid,
                            *item_id,
                            op == PromptGamePassPurchase,
                        ));
                    }
                }
                return Ok(Value::Unit);
            }
            _ => {}
        }
        let [Value::Engine(receiver), rest @ ..] = args else {
            return Err(error("E0301", span, "expected an engine handle"));
        };
        let node = &receiver.0;
        if matches!(
            op,
            GetAttrString
                | GetAttrNumber
                | GetAttrBool
                | SetAttrString
                | SetAttrNumber
                | SetAttrBool
                | ClearAttr
                | HasTag
                | AddTag
                | RemoveTag
                | TweenNumber
                | TweenColor
                | TweenVector3
                | TweenCFrame
                | TweenUDim2
        ) {
            if !(receiver.valid(HandleClass::Instance) || receiver.valid(HandleClass::Model)) {
                return Err(error("E0301", span, "invalid or protected engine receiver"));
            }
            return Ok(match op {
                GetAttrString => {
                    let [Value::String(attr)] = rest else { unreachable!() };
                    let found = match node.attributes.read().unwrap().get(attr) {
                        Some(AttrValue::String(s)) => Some(Value::String(s.clone())),
                        _ => None,
                    };
                    self.option_value(ty, found)
                }
                GetAttrNumber => {
                    let [Value::String(attr)] = rest else { unreachable!() };
                    let found = match node.attributes.read().unwrap().get(attr) {
                        Some(AttrValue::Number(n)) => Some(Value::Number(*n)),
                        _ => None,
                    };
                    self.option_value(ty, found)
                }
                GetAttrBool => {
                    let [Value::String(attr)] = rest else { unreachable!() };
                    let found = match node.attributes.read().unwrap().get(attr) {
                        Some(AttrValue::Bool(b)) => Some(Value::Bool(*b)),
                        _ => None,
                    };
                    self.option_value(ty, found)
                }
                SetAttrString => {
                    let [Value::String(attr), Value::String(val)] = rest else { unreachable!() };
                    node.attributes.write().unwrap().insert(attr.clone(), AttrValue::String(val.clone()));
                    Value::Unit
                }
                SetAttrNumber => {
                    let [Value::String(attr), Value::Number(val)] = rest else { unreachable!() };
                    if !val.is_finite() {
                        return Err(error("R0001", span, "nonfinite attribute"));
                    }
                    node.attributes.write().unwrap().insert(attr.clone(), AttrValue::Number(*val));
                    Value::Unit
                }
                SetAttrBool => {
                    let [Value::String(attr), Value::Bool(val)] = rest else { unreachable!() };
                    node.attributes.write().unwrap().insert(attr.clone(), AttrValue::Bool(*val));
                    Value::Unit
                }
                ClearAttr => {
                    let [Value::String(attr)] = rest else { unreachable!() };
                    node.attributes.write().unwrap().remove(attr);
                    Value::Unit
                }
                HasTag => {
                    let [Value::String(tag)] = rest else { unreachable!() };
                    Value::Bool(node.tags.read().unwrap().contains(tag))
                }
                AddTag => {
                    let [Value::String(tag)] = rest else { unreachable!() };
                    node.tags.write().unwrap().insert(tag.clone());
                    Value::Unit
                }
                RemoveTag => {
                    let [Value::String(tag)] = rest else { unreachable!() };
                    node.tags.write().unwrap().remove(tag);
                    Value::Unit
                }
                TweenNumber | TweenColor | TweenVector3 | TweenCFrame | TweenUDim2 => {
                    let [_, _, Value::Number(duration), _, _] = rest else { unreachable!() };
                    if !duration.is_finite() || *duration <= 0.0 {
                        return Err(error("E0301", span, "tween duration must be finite and positive"));
                    }
                    Value::Unit
                }
                _ => unreachable!(),
            });
        }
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
            Destroy => {
                receiver.set_parent(None);
                node.disposed.store(true, Ordering::Relaxed);
                Value::Unit
            }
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
            other => {
                if let Some(stored) = handle.0.properties.read().unwrap().get(other) {
                    Ok(stored.to_value())
                } else {
                    Ok(PropValue::default_for(spec.ty))
                }
            }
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
        if !spec.writable {
            return Err(error(
                "E0301",
                span,
                format!("Roblox property '{}.{}' is read-only", class.name(), spec.name),
            ));
        }
        if let Value::Number(n) = value {
            if !n.is_finite() {
                return Err(error("R0001", span, "nonfinite property value"));
            }
        }
        match (spec.name, value) {
            ("Name", Value::String(name)) => {
                handle.0.name.write().unwrap().clone_from(name);
                Ok(Value::Unit)
            }
            (other, val) => {
                let stored = PropValue::from_value(val).ok_or_else(|| {
                    error(
                        "E0301",
                        span,
                        format!("unsupported value for Roblox property {}.{}", class.name(), other),
                    )
                })?;
                handle.0.properties.write().unwrap().insert(other.to_owned(), stored);
                Ok(Value::Unit)
            }
        }
    }
}
