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
    pub(crate) faults: providers::Faults,
    pub(crate) user_ids: HashMap<(String, String), Vec<i64>>,
    guid: i64,
    pub(crate) datastores: HashMap<(String, String), String>,
    pub(crate) ordered: HashMap<String, HashMap<String, i64>>,
    pub(crate) http_responses: HashMap<String, String>,
    pub(crate) game_passes: std::collections::HashSet<(i64, i64)>,
    pub(crate) messages: Vec<(String, String)>,
    pub(crate) purchase_prompts: Vec<(i64, i64, bool)>,
    pub(crate) workspace: Option<ModelInstance>,
    pub(crate) clock_seconds: f64,
    pub(crate) fixed_clock: bool,
    pub(crate) server_time: Option<f64>,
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
    playing: AtomicBool,
    archivable: bool,
    pivot: RwLock<spatial::Pose>,
    attributes: RwLock<HashMap<String, PropValue>>,
    properties: RwLock<HashMap<String, PropValue>>,
    tags: RwLock<BTreeSet<String>>,
    user_id: Option<i64>,
    kicks: RwLock<Vec<String>>,
    character: RwLock<Option<ModelInstance>>,
    connected: AtomicBool,
    created_model: AtomicBool,
    destroying: AtomicBool,
    disposed: AtomicBool,
    owned: AtomicBool,
}

impl PartialEq for ModelInstance {
    fn eq(&self, rhs: &Self) -> bool {
        Arc::ptr_eq(&self.0, &rhs.0)
    }
}

impl ModelInstance {
    pub(crate) fn model_user_id(&self) -> Option<i64> {
        self.0.user_id
    }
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
            playing: AtomicBool::new(playing),
            archivable,
            pivot: Default::default(),
            attributes: Default::default(),
            properties: Default::default(),
            tags: Default::default(),
            user_id: None,
            kicks: Default::default(),
            character: Default::default(),
            connected: AtomicBool::new(true),
            created_model: AtomicBool::new(false),
            destroying: AtomicBool::new(false),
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

    pub(crate) fn set_connected(&self, ready: bool) -> bool {
        self.0.connected.swap(ready, Ordering::Relaxed) != ready
    }

    pub(crate) fn character_model(&self) -> Option<Self> {
        self.0.character.read().unwrap().clone()
    }

    pub(crate) fn is_workspace(&self) -> bool {
        matches!(self.0.class.as_str(), "Workspace" | "PlayerGui")
    }

    pub(crate) fn begin_destroy(&self) -> bool {
        !self.0.disposed.load(Ordering::Relaxed) && !self.0.destroying.swap(true, Ordering::Relaxed)
    }

    pub(crate) fn can_destroy(&self) -> bool {
        !self.is_workspace()
            && (self.valid(HandleClass::Instance)
                || (self.valid(HandleClass::Model) && self.0.created_model.load(Ordering::Relaxed)))
    }

    pub(crate) fn detach_model(&self) {
        self.set_parent(None);
        for child in self.model_tree() {
            child.0.disposed.store(true, Ordering::Relaxed);
            child.0.tags.write().unwrap().clear();
        }
    }

    pub(crate) fn has_model_tag(&self, tag: &str) -> bool {
        self.0.tags.read().unwrap().contains(tag)
    }

    pub(crate) fn disposed(&self) -> bool {
        self.0.disposed.load(Ordering::Relaxed)
    }

    pub(crate) fn model_tags(&self) -> Vec<String> {
        self.0.tags.read().unwrap().iter().cloned().collect()
    }

    pub(crate) fn model_tree(&self) -> Vec<Self> {
        let mut pending = vec![self.clone()];
        let mut result = Vec::new();
        while let Some(node) = pending.pop() {
            pending.extend(node.0.children.read().unwrap().iter().rev().cloned());
            result.push(node);
        }
        result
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
    pub(crate) fn is_owned(&self) -> bool {
        self.0.owned.load(Ordering::Relaxed)
    }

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
                    if index == 0 {
                        child.0.class == *name
                    } else {
                        *child.0.name.read().unwrap() == *name
                    }
                });
                let child = matching.next()?.clone();
                if matching.next().is_some() {
                    return None;
                }
                child
            };
            if index > 0
                && index + 1 < scene.path.len()
                && !matches!(child.0.class.as_str(), "Folder" | "Model")
            {
                return None;
            }
            current = child;
        }
        current.valid(scene.class).then_some(current)
    }

    pub(crate) fn is_instance_or_model(&self) -> bool {
        self.valid(HandleClass::Instance) || self.valid(HandleClass::Model)
    }

    pub(crate) fn valid(&self, class: HandleClass) -> bool {
        if self.0.disposed.load(Ordering::Relaxed) || self.0.owned.load(Ordering::Relaxed) {
            return false;
        }
        if class == HandleClass::Model {
            return self.0.class == "Model";
        }
        if class == HandleClass::Player {
            return self.0.class == "Player" && self.0.user_id.is_some();
        }
        if class == HandleClass::CameraSubject {
            return self.0.class == "Humanoid"
                || bindings::properties::is_a(&self.0.class, "BasePart");
        }
        if class.is_client_only() {
            return self.0.class == class.name()
                || bindings::properties::is_a(&self.0.class, class.name());
        }
        if self.0.class == "Workspace" {
            return class == HandleClass::Instance;
        }
        engine::ORDINARY_CLASSES.contains(&self.0.class.as_str())
            && (class == HandleClass::Instance
                || self.0.class == class.name()
                || bindings::properties::is_a(&self.0.class, class.name()))
    }

    fn clone_tree(&self, owned: bool) -> Self {
        fn copy_subtree(source: &ModelInstance) -> ModelInstance {
            let children = source.0.children.read().unwrap().clone();
            let copy = ModelInstance::new(
                &source.0.class,
                &source.0.name.read().unwrap(),
                children
                    .iter()
                    .filter(|child| child.0.archivable)
                    .map(copy_subtree)
                    .collect(),
                source.0.playing.load(Ordering::Relaxed),
                source.0.archivable,
            );
            *copy.0.pivot.write().unwrap() = *source.0.pivot.read().unwrap();
            *copy.0.attributes.write().unwrap() = source.0.attributes.read().unwrap().clone();
            *copy.0.properties.write().unwrap() = source.0.properties.read().unwrap().clone();
            *copy.0.tags.write().unwrap() = source.0.tags.read().unwrap().clone();
            copy
        }
        let root = copy_subtree(self);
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
            return Err(error(
                "E0301",
                Span { start: 0, end: 0 },
                "gameplay seed must be in 1..=2147483646",
            ));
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

    /// Configure the deterministic clock returned by `Engine.clock()` in tests.
    pub fn set_model_clock(&self, seconds: f64) {
        self.model_services.borrow_mut().clock_seconds = seconds;
    }

    /// Configure the deterministic timestamp returned by `Engine.serverTime()` in tests.
    pub fn set_model_server_time(&self, seconds: f64) {
        self.model_services.borrow_mut().server_time = Some(seconds);
    }

    fn require_instance_or_model(handle: &ModelInstance, span: Span) -> Result<&ModelInstance> {
        if !handle.is_instance_or_model() {
            return Err(error("E0301", span, "invalid or protected engine receiver"));
        }
        Ok(handle)
    }

    fn validate_property_handle(
        receiver: &Value,
        class: HandleClass,
        span: Span,
    ) -> Result<&ModelInstance> {
        let Value::Engine(handle) = receiver else {
            return Err(error("E0301", span, "expected an engine handle"));
        };
        if !handle.valid(class) {
            return Err(error("E0301", span, "invalid or protected engine receiver"));
        }
        Ok(handle)
    }

    pub(crate) fn in_model_tree(&self, node: &ModelInstance) -> bool {
        if node.0.disposed.load(Ordering::Relaxed) {
            return false;
        }
        let under = |root: &ModelInstance| root == node || node.under(root);
        self.model_scene.borrow().as_ref().is_some_and(under)
            || self
                .model_services
                .borrow()
                .workspace
                .as_ref()
                .is_some_and(under)
    }

    pub(crate) fn model_operation(
        &self,
        op: engine::Operation,
        args: &[Value],
        ty: Type,
        span: Span,
    ) -> Result<Value> {
        use engine::Operation::*;
        if let Spatial(op) = op {
            return self.model_spatial(op, args, ty, span);
        }
        if op.is_client() {
            return Err(error(
                "E0301",
                span,
                format!("Engine.{} requires the Luau client runtime", op.name()),
            ));
        }
        match op {
            Guid => {
                let mut world = self.model_services.borrow_mut();
                world.guid += 1;
                return Ok(Value::String(format!(
                    "00000000-0000-4000-8000-{:012}",
                    world.guid
                )));
            }
            GameplaySeed => {
                return self
                    .gameplay_seeds
                    .borrow_mut()
                    .pop_front()
                    .map(Value::Int)
                    .ok_or_else(|| {
                        error("E0301", span, "reference host has no queued gameplay seed")
                    });
            }
            LogCustomEvent => {
                let [Value::Engine(player), Value::String(name), Value::Number(value)] = args
                else {
                    return Err(error(
                        "E0301",
                        span,
                        "expected Player, event name and value",
                    ));
                };
                if let Some(user) = player.0.user_id {
                    self.analytics_events
                        .borrow_mut()
                        .push((user, name.clone(), *value));
                }
                return Ok(Value::Unit);
            }
            GetPlayers => {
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
            Clock | ServerTime => {
                let svc = self.model_services.borrow();
                let now = if op == ServerTime {
                    svc.server_time.unwrap_or(svc.clock_seconds)
                } else {
                    svc.clock_seconds
                };
                if !now.is_finite() {
                    return Err(error("R0001", span, "nonfinite clock"));
                }
                return Ok(Value::Number(now));
            }
            PlayerFromCharacter => {
                let [Value::Engine(model)] = args else {
                    return Err(error("E0301", span, "playerFromCharacter requires a Model"));
                };
                if model.0.class != "Model" || model.is_owned() {
                    return Err(error("E0301", span, "invalid character model"));
                }
                let found = self
                    .model_players
                    .borrow()
                    .iter()
                    .find(|p| {
                        p.valid(HandleClass::Player)
                            && p.0.character.read().unwrap().as_ref() == Some(model)
                    })
                    .cloned()
                    .map(Value::Engine);
                return Ok(self.option_value(ty, found));
            }
            Workspace => {
                let existing = self.model_scene.borrow().as_ref().and_then(|root| {
                    if root.0.class == "Workspace" {
                        Some(root.clone())
                    } else {
                        root.0
                            .children
                            .read()
                            .unwrap()
                            .iter()
                            .find(|c| c.0.class == "Workspace")
                            .cloned()
                    }
                });
                let ws = existing.unwrap_or_else(|| {
                    self.model_services
                        .borrow_mut()
                        .workspace
                        .get_or_insert_with(|| {
                            ModelInstance::new("Workspace", "Workspace", vec![], false, false)
                        })
                        .clone()
                });
                return Ok(Value::Engine(ws));
            }
            Narrow(target) => {
                let [Value::Engine(handle)] = args else {
                    return Err(error(
                        "E0301",
                        span,
                        "handle cast requires an engine handle",
                    ));
                };
                let matched = handle.valid(target).then(|| Value::Engine(handle.clone()));
                return Ok(self.option_value(ty, matched));
            }
            Create => {
                let [Value::String(class_name), Value::Engine(parent)] = args else {
                    return Err(error("E0301", span, "create requires className and parent"));
                };
                if !parent.is_instance_or_model() {
                    return Err(error("E0301", span, "invalid or protected engine parent"));
                }
                let allowed = engine::ORDINARY_CLASSES.contains(&class_name.as_str())
                    || class_name == "Model";
                let created = allowed.then(|| {
                    let inst = ModelInstance::new(class_name, class_name, vec![], false, true);
                    if class_name == "Model" {
                        inst.0.created_model.store(true, Ordering::Relaxed);
                    }
                    inst.set_parent(Some(parent));
                    Value::Engine(inst)
                });
                return Ok(self.option_value(ty, created));
            }
            InDataModel => {
                let [Value::Engine(handle)] = args else {
                    unreachable!()
                };
                return Ok(Value::Bool(self.in_model_tree(handle)));
            }
            GetTagged => {
                let [Value::String(tag)] = args else {
                    return Err(error("E0301", span, "getTagged requires a tag"));
                };
                let mut found = Vec::new();
                fn walk(node: &ModelInstance, tag: &str, out: &mut Vec<Value>) {
                    if node.is_instance_or_model() && node.0.tags.read().unwrap().contains(tag) {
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
                if let Some(root) = self.model_services.borrow().workspace.as_ref() {
                    walk(root, tag, &mut found);
                }
                return Ok(Value::Array(found));
            }
            OrderedBest | OrderedTop => return Ok(self.model_ordered(args, ty)),
            DatastoreGet | DatastoreGetFresh => {
                if let Some(err) = self.model_services.borrow_mut().faults.before_read() {
                    return Ok(self.service_error(ty, err));
                }
                let [Value::String(store), Value::String(key)] = args else {
                    return Err(error("E0301", span, "datastoreGet requires store and key"));
                };
                let Some(Applied::Result(opt_ty, _)) = Applied::of(ty, &self.applied) else {
                    unreachable!()
                };
                if op == DatastoreGet {
                    if let Some(value) = self.model_services.borrow_mut().faults.stale.take() {
                        return Ok(self.variant_value(
                            ty,
                            "Ok",
                            Some(self.option_value(opt_ty, Some(Value::String(value)))),
                        ));
                    }
                }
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
                if let Some(err) = self.model_services.borrow_mut().faults.before_write() {
                    return Ok(self.service_error(ty, err));
                }
                let [Value::String(store), Value::String(key), Value::String(value)] = args else {
                    return Err(error(
                        "E0301",
                        span,
                        "datastoreSet requires store, key, and value",
                    ));
                };
                self.model_services
                    .borrow_mut()
                    .user_ids
                    .remove(&(store.clone(), key.clone()));
                self.model_services
                    .borrow_mut()
                    .datastores
                    .insert((store.clone(), key.clone()), value.clone());
                if let Some(err) = self.model_services.borrow_mut().faults.committed() {
                    return Ok(self.service_error(ty, err));
                }
                return Ok(self.variant_value(ty, "Ok", Some(Value::Unit)));
            }
            DatastoreRemove => {
                if let Some(err) = self.model_services.borrow_mut().faults.before_write() {
                    return Ok(self.service_error(ty, err));
                }
                let [Value::String(store), Value::String(key)] = args else {
                    return Err(error(
                        "E0301",
                        span,
                        "datastoreRemove requires store and key",
                    ));
                };
                let address = (store.clone(), key.clone());
                self.model_services.borrow_mut().datastores.remove(&address);
                self.model_services.borrow_mut().user_ids.remove(&address);
                if let Some(err) = self.model_services.borrow_mut().faults.committed() {
                    return Ok(self.service_error(ty, err));
                }
                return Ok(self.variant_value(ty, "Ok", Some(Value::Unit)));
            }
            MessagingPublish => {
                let [Value::String(topic), Value::String(message)] = args else {
                    return Err(error(
                        "E0301",
                        span,
                        "messagingPublish requires topic and message",
                    ));
                };
                self.model_services
                    .borrow_mut()
                    .messages
                    .push((topic.clone(), message.clone()));
                return Ok(self.variant_value(ty, "Ok", Some(Value::Unit)));
            }
            UserOwnsGamePass => {
                let [Value::Int(user_id), Value::Int(pass_id)] = args else {
                    return Err(error(
                        "E0301",
                        span,
                        "userOwnsGamePass requires userId and passId",
                    ));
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
                let found = self
                    .model_services
                    .borrow()
                    .http_responses
                    .get(url)
                    .cloned();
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
        match op {
            FindChild => {
                let [Value::String(name)] = rest else {
                    return Err(error("E0301", span, "findChild requires parent and name"));
                };
                Self::require_instance_or_model(receiver, span)?;
                let children = node.children.read().unwrap();
                let found = children
                    .iter()
                    .find(|child| *child.0.name.read().unwrap() == *name)
                    .filter(|child| child.is_instance_or_model())
                    .cloned()
                    .map(Value::Engine);
                Ok(self.option_value(ty, found))
            }
            FindChildPath => {
                let [Value::Array(segments)] = rest else {
                    return Err(error(
                        "E0301",
                        span,
                        "findChildPath requires parent and path",
                    ));
                };
                Self::require_instance_or_model(receiver, span)?;
                let mut cur = Some(receiver.clone());
                for seg in segments {
                    let Value::String(name) = seg else {
                        unreachable!()
                    };
                    let Some(parent) = cur.take() else { break };
                    let children = parent.0.children.read().unwrap();
                    cur = children
                        .iter()
                        .find(|child| *child.0.name.read().unwrap() == *name)
                        .filter(|child| child.is_instance_or_model())
                        .cloned();
                }
                Ok(self.option_value(ty, cur.map(Value::Engine)))
            }
            Parent => {
                if !rest.is_empty() {
                    return Err(error("E0301", span, "parent requires an engine handle"));
                }
                Self::require_instance_or_model(receiver, span)?;
                let found = node
                    .parent
                    .read()
                    .unwrap()
                    .upgrade()
                    .map(ModelInstance)
                    .filter(ModelInstance::is_instance_or_model)
                    .map(Value::Engine);
                Ok(self.option_value(ty, found))
            }
            GetChildren => {
                if !rest.is_empty() {
                    return Err(error(
                        "E0301",
                        span,
                        "getChildren requires an engine handle",
                    ));
                }
                Self::require_instance_or_model(receiver, span)?;
                let children = node
                    .children
                    .read()
                    .unwrap()
                    .iter()
                    .filter(|c| c.is_instance_or_model())
                    .cloned()
                    .map(Value::Engine)
                    .collect();
                Ok(Value::Array(children))
            }
            AsInstance => {
                Self::require_instance_or_model(receiver, span)?;
                Ok(args[0].clone())
            }
            GetAttrString | GetAttrNumber | GetAttrBool => {
                Self::require_instance_or_model(receiver, span)?;
                let [Value::String(attr)] = rest else {
                    unreachable!()
                };
                let attrs = node.attributes.read().unwrap();
                let found = attrs.get(attr).and_then(|v| match (op, v) {
                    (GetAttrString, PropValue::String(_))
                    | (GetAttrNumber, PropValue::Number(_))
                    | (GetAttrBool, PropValue::Bool(_)) => Some(v.to_value()),
                    _ => None,
                });
                Ok(self.option_value(ty, found))
            }
            SetAttrString | SetAttrNumber | SetAttrBool => {
                Self::require_instance_or_model(receiver, span)?;
                let [Value::String(attr), val] = rest else {
                    unreachable!()
                };
                if let Value::Number(n) = val {
                    if !n.is_finite() {
                        return Err(error("R0001", span, "nonfinite attribute"));
                    }
                }
                let stored = PropValue::from_value(val).unwrap();
                node.attributes
                    .write()
                    .unwrap()
                    .insert(attr.clone(), stored);
                Ok(Value::Unit)
            }
            ClearAttr => {
                Self::require_instance_or_model(receiver, span)?;
                let [Value::String(attr)] = rest else {
                    unreachable!()
                };
                node.attributes.write().unwrap().remove(attr);
                Ok(Value::Unit)
            }
            HasTag | AddTag | RemoveTag => {
                if op == HasTag && node.disposed.load(Ordering::Relaxed) {
                    return Ok(Value::Bool(false));
                }
                Self::require_instance_or_model(receiver, span)?;
                let [Value::String(tag)] = rest else {
                    unreachable!()
                };
                Ok(match op {
                    HasTag => Value::Bool(node.tags.read().unwrap().contains(tag)),
                    AddTag => {
                        node.tags.write().unwrap().insert(tag.clone());
                        Value::Unit
                    }
                    RemoveTag => {
                        node.tags.write().unwrap().remove(tag);
                        Value::Unit
                    }
                    _ => unreachable!(),
                })
            }
            TweenNumber | TweenColor | TweenVector3 | TweenCFrame | TweenUDim2 => {
                Self::require_instance_or_model(receiver, span)?;
                let [_, _, Value::Number(duration), _, _] = rest else {
                    unreachable!()
                };
                if !duration.is_finite() || *duration <= 0.0 {
                    return Err(error(
                        "E0301",
                        span,
                        "tween duration must be finite and positive",
                    ));
                }
                Ok(Value::Unit)
            }
            PlaySound | StopSound => {
                Self::require_instance_or_model(receiver, span)?;
                if !(receiver.valid(HandleClass::Sound) || receiver.valid(HandleClass::AudioPlayer))
                {
                    return Err(error(
                        "E0301",
                        span,
                        "expected a Sound or AudioPlayer handle",
                    ));
                }
                let active = op == PlaySound;
                node.playing.store(active, Ordering::Relaxed);
                node.properties
                    .write()
                    .unwrap()
                    .insert("Playing".into(), PropValue::Bool(active));
                Ok(Value::Unit)
            }
            EmitParticles => {
                Self::require_instance_or_model(receiver, span)?;
                if !receiver.valid(HandleClass::ParticleEmitter) {
                    return Err(error("E0301", span, "expected a ParticleEmitter handle"));
                }
                let [Value::Int(count)] = rest else {
                    unreachable!()
                };
                if *count < 0 {
                    return Err(error(
                        "E0301",
                        span,
                        "emitParticles count must be non-negative",
                    ));
                }
                Ok(Value::Unit)
            }
            TakeDamage => {
                Self::require_instance_or_model(receiver, span)?;
                if !receiver.valid(HandleClass::Humanoid) {
                    return Err(error("E0301", span, "expected a Humanoid handle"));
                }
                let [Value::Number(amount)] = rest else {
                    unreachable!()
                };
                if !amount.is_finite() || *amount < 0.0 {
                    return Err(error(
                        "E0301",
                        span,
                        "takeDamage amount must be finite and non-negative",
                    ));
                }
                let mut props = node.properties.write().unwrap();
                let current = match props.get("Health") {
                    Some(PropValue::Number(hp)) => *hp,
                    _ => 100.0,
                };
                props.insert(
                    "Health".into(),
                    PropValue::Number((current - amount).max(0.0)),
                );
                Ok(Value::Unit)
            }
            MoveTo | ApplyImpulse => {
                Self::require_instance_or_model(receiver, span)?;
                let (expected_class, class_err, vec_err) = if op == MoveTo {
                    (
                        HandleClass::Humanoid,
                        "expected a Humanoid handle",
                        "nonfinite MoveTo vector",
                    )
                } else {
                    (
                        HandleClass::BasePart,
                        "expected a BasePart handle",
                        "nonfinite impulse vector",
                    )
                };
                if !receiver.valid(expected_class) {
                    return Err(error("E0301", span, class_err));
                }
                let [Value::Spatial(spatial::SpatialValue::Vector(v))] = rest else {
                    unreachable!()
                };
                if !v.iter().all(|c| c.is_finite()) {
                    return Err(error("R0001", span, vec_err));
                }
                Ok(Value::Unit)
            }
            UserId | UnderPlayers | Connected | Character | CurrentCharacter | Kick => {
                if !receiver.valid(HandleClass::Player) {
                    return Err(error("E0301", span, "invalid Player handle"));
                }
                Ok(match op {
                    UserId => Value::Int(
                        node.user_id
                            .filter(|n| (-MAX_INT..=MAX_INT).contains(n))
                            .ok_or_else(|| error("E0301", span, "invalid Player.UserId"))?,
                    ),
                    Connected => Value::Bool(node.connected.load(Ordering::Relaxed)),
                    UnderPlayers => Value::Bool(self.model_players.borrow().contains(receiver)),
                    Character => self.option_value(
                        ty,
                        node.character.read().unwrap().clone().map(Value::Engine),
                    ),
                    CurrentCharacter => {
                        let [Value::Engine(model)] = rest else {
                            unreachable!()
                        };
                        if model.0.class != "Model" || model.is_owned() {
                            return Err(error("E0301", span, "invalid character model"));
                        }
                        let current = node.character.read().unwrap();
                        Value::Bool(current.as_ref() == Some(model))
                    }
                    Kick => {
                        let [Value::String(message)] = rest else {
                            unreachable!()
                        };
                        node.kicks.write().unwrap().push(message.clone());
                        Value::Unit
                    }
                    _ => unreachable!(),
                })
            }
            Dispose => {
                if !node.owned.swap(false, Ordering::Relaxed) {
                    return Err(error("E0301", span, "invalid clone owner"));
                }
                node.disposed.store(true, Ordering::Relaxed);
                self.resource_counts
                    .borrow_mut()
                    .entry("OwnedInstance".into())
                    .or_default()
                    .released += 1;
                Ok(Value::Bool(true))
            }
            ParentTo => {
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
                Ok(Value::Engine(receiver.clone()))
            }
            Under | WaitForChild | Clone | Destroy => {
                if op == Destroy && node.disposed.load(Ordering::Relaxed) {
                    return Ok(Value::Unit);
                }
                if !receiver.valid(HandleClass::Instance)
                    && !(op == Destroy && receiver.can_destroy())
                {
                    return Err(error("E0301", span, "invalid or protected engine receiver"));
                }
                Ok(match op {
                    Under => {
                        let [Value::Engine(ancestor)] = rest else {
                            unreachable!()
                        };
                        if !ancestor.valid(HandleClass::Instance) {
                            return Err(error("E0301", span, "invalid or protected ancestor"));
                        }
                        let _edit = TREE_EDIT.lock().unwrap_or_else(|e| e.into_inner());
                        Value::Bool(receiver.under(ancestor))
                    }
                    WaitForChild => {
                        let [Value::String(name), Value::Number(timeout)] = rest else {
                            unreachable!()
                        };
                        if !timeout.is_finite() || *timeout <= 0.0 {
                            return Err(error(
                                "E0301",
                                span,
                                "timeout must be finite and positive",
                            ));
                        }
                        let children = node.children.read().unwrap();
                        let child = children
                            .iter()
                            .find(|child| *child.0.name.read().unwrap() == *name)
                            .filter(|child| child.valid(HandleClass::Instance));
                        self.option_value(ty, child.cloned().map(Value::Engine))
                    }
                    Clone => {
                        if matches!(node.class.as_str(), "Workspace" | "PlayerGui") {
                            return Err(error("E0301", span, "unreviewed dynamic access"));
                        }
                        self.option_value(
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
                        )
                    }
                    Destroy => {
                        if matches!(node.class.as_str(), "Workspace" | "PlayerGui") {
                            return Err(error("E0301", span, "unreviewed dynamic access"));
                        }
                        receiver.detach_model();
                        Value::Unit
                    }
                    _ => unreachable!(),
                })
            }
            _ => unreachable!(),
        }
    }

    pub(crate) fn model_property_read(
        &self,
        class: HandleClass,
        prop: bindings::properties::PropertyId,
        receiver: &Value,
        span: Span,
    ) -> Result<Value> {
        let handle = Self::validate_property_handle(receiver, class, span)?;
        let spec = bindings::properties::get(prop);
        match spec.name {
            "Name" => Ok(Value::String(handle.0.name.read().unwrap().clone())),
            "ClassName" => Ok(Value::String(handle.0.class.clone())),
            "IsPlaying" => Ok(Value::Bool(handle.0.playing.load(Ordering::Relaxed))),
            "Archivable" => Ok(Value::Bool(handle.0.archivable)),
            other => {
                if let Some(stored) = handle.0.properties.read().unwrap().get(other) {
                    Ok(stored.to_value())
                } else if class == HandleClass::Humanoid && other == "Health" {
                    Ok(Value::Number(100.0))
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
        let handle = Self::validate_property_handle(receiver, class, span)?;
        let spec = bindings::properties::get(prop);
        if !spec.writable {
            return Err(error(
                "E0301",
                span,
                format!(
                    "Roblox property '{}.{}' is read-only",
                    class.name(),
                    spec.name
                ),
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
                        format!(
                            "unsupported value for Roblox property {}.{}",
                            class.name(),
                            other
                        ),
                    )
                })?;
                handle
                    .0
                    .properties
                    .write()
                    .unwrap()
                    .insert(other.to_owned(), stored);
                Ok(Value::Unit)
            }
        }
    }
}
