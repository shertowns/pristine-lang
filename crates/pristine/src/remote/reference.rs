//! Reference codec for the checked module's values. Validation borrows the
//! original bytes and walks the complete frame before constructing any value.
use super::*;

type WireResult<T> = std::result::Result<T, &'static str>;

struct Budget {
    elements: usize,
    depth: usize,
}

impl Budget {
    fn children(&mut self, count: usize, level: usize) -> WireResult<()> {
        if level > self.depth {
            return Err("depth");
        }
        self.elements = self.elements.checked_sub(count).ok_or("elements")?;
        Ok(())
    }
}

impl Remote {
    fn budget(&self) -> Budget {
        Budget {
            elements: self.elements as usize,
            depth: self.depth as usize,
        }
    }
}

struct Reader<'a> {
    remaining: &'a [u8],
    budget: Budget,
    build: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Key<'a> {
    Integer(i64),
    Bool(bool),
    Text(&'a str),
    Bytes(&'a [u8]),
}

impl Key<'_> {
    fn owned(self) -> maps::Component {
        match self {
            Self::Integer(n) => maps::Component::Integer(n),
            Self::Bool(b) => maps::Component::Bool(b),
            Self::Text(s) => maps::Component::Text(s.into()),
            Self::Bytes(b) => maps::Component::Bytes(b.to_vec()),
        }
    }
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> WireResult<&'a [u8]> {
        let (head, rest) = self.remaining.split_at_checked(n).ok_or("bytes")?;
        self.remaining = rest;
        Ok(head)
    }

    fn word<const N: usize>(&mut self) -> WireResult<[u8; N]> {
        Ok(self.take(N)?.try_into().unwrap())
    }

    fn text(&mut self) -> WireResult<&'a str> {
        let n = u32::from_le_bytes(self.word()?) as usize;
        std::str::from_utf8(self.take(n)?).map_err(|_| "utf8")
    }

    fn key(&mut self, module: &Module, ty: Type, level: usize) -> WireResult<Key<'a>> {
        if ty == Type::String {
            return self.text().map(Key::Text);
        }
        if ty == Type::Bytes {
            let n = u32::from_le_bytes(self.word()?) as usize;
            return self.take(n).map(Key::Bytes);
        }
        match self.read(module, ty, level)? {
            Some(Value::Bool(b)) => Ok(Key::Bool(b)),
            Some(Value::Int(n)) => Ok(Key::Integer(n)),
            Some(Value::I32(n)) => Ok(Key::Integer(n.into())),
            Some(Value::U32(n)) => Ok(Key::Integer(n.into())),
            _ => Err("invalid map key"),
        }
    }

    fn read(&mut self, module: &Module, ty: Type, level: usize) -> WireResult<Option<Value>> {
        match ty {
            Type::Nominal(id) => {
                let decl = &module.declarations[id];
                let (tag, fields) = match &decl.shape {
                    Shape::Record(fs) => (None, fs),
                    Shape::Enum(variants) => {
                        let index = u32::from_le_bytes(self.word()?) as usize;
                        let (tag, fs) = variants.get(index).ok_or("variant")?;
                        (Some(&tag.text), fs)
                    }
                };
                self.budget.children(fields.len(), level)?;
                let mut values = self.build.then(|| Vec::with_capacity(fields.len()));
                for (i, (field, child)) in fields.iter().enumerate() {
                    let parsed = self.read(module, *child, level + 1)?;
                    if let Some(values) = &mut values {
                        values.push((
                            if tag.is_some() {
                                i.to_string()
                            } else {
                                field.text.clone()
                            },
                            parsed.unwrap(),
                        ));
                    }
                }
                Ok(values.map(|fields| module.model_nominal(decl, tag.cloned(), fields)))
            }
            Type::Applied(id) => match &module.applied[id] {
                Applied::Array(child) => {
                    let n = u32::from_le_bytes(self.word()?) as usize;
                    self.budget.children(n, level)?;
                    let mut items = self.build.then(|| Vec::with_capacity(n));
                    for _ in 0..n {
                        let item = self.read(module, *child, level + 1)?;
                        if let Some(items) = &mut items {
                            items.push(item.unwrap());
                        }
                    }
                    Ok(items.map(Value::Array))
                }
                Applied::Tuple(ts) => {
                    self.budget.children(ts.len(), level)?;
                    let mut items = self.build.then(|| Vec::with_capacity(ts.len()));
                    for child in ts {
                        let item = self.read(module, *child, level + 1)?;
                        if let Some(items) = &mut items {
                            items.push(item.unwrap());
                        }
                    }
                    Ok(items.map(|items| module.tuple_value(ty, items)))
                }
                Applied::Map(k, v) => {
                    let n = u32::from_le_bytes(self.word()?) as usize;
                    self.budget
                        .children(n.checked_mul(2).ok_or("elements")?, level)?;
                    let mut entries = self.build.then(std::collections::BTreeMap::new);
                    let mut prev = None;
                    for _ in 0..n {
                        let key = self.key(module, *k, level + 1)?;
                        if prev.is_some_and(|p| p >= key) {
                            return Err("map key order");
                        }
                        prev = Some(key);
                        let item = self.read(module, *v, level + 1)?;
                        if let Some(entries) = &mut entries {
                            entries.insert(vec![key.owned()], item.unwrap());
                        }
                    }
                    Ok(entries.map(|entries| {
                        Value::Map(std::rc::Rc::new(maps::MapValue {
                            ty,
                            module: module.identity.clone(),
                            entries,
                        }))
                    }))
                }
                Applied::Option(t) | Applied::Result(t, _) => {
                    let (tag, child) = match (self.word::<1>()?[0], &module.applied[id]) {
                        (0, Applied::Option(_)) => ("None", None),
                        (1, Applied::Option(_)) => ("Some", Some(*t)),
                        (0, Applied::Result(..)) => ("Ok", Some(*t)),
                        (1, Applied::Result(_, e)) => ("Err", Some(*e)),
                        _ => return Err("variant"),
                    };
                    self.budget.children(usize::from(child.is_some()), level)?;
                    let payload = if let Some(child) = child {
                        self.read(module, child, level + 1)?
                    } else {
                        None
                    };
                    Ok(self.build.then(|| module.variant_value(ty, tag, payload)))
                }
                _ => unreachable!(),
            },
            Type::Spatial(kind) => match kind {
                spatial::Kind::Vector => {
                    let x = f64::from_le_bytes(self.word()?);
                    let y = f64::from_le_bytes(self.word()?);
                    let z = f64::from_le_bytes(self.word()?);
                    if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                        return Err("vector3");
                    }
                    Ok(self
                        .build
                        .then(|| Value::Spatial(spatial::SpatialValue::Vector([x, y, z]))))
                }
                spatial::Kind::Pose => {
                    let mut c = [0.0f64; 12];
                    for slot in &mut c {
                        *slot = f64::from_le_bytes(self.word()?);
                    }
                    let pose = spatial::Pose {
                        position: [c[0], c[1], c[2]],
                        rotation: [[c[3], c[4], c[5]], [c[6], c[7], c[8]], [c[9], c[10], c[11]]],
                    };
                    if !pose.rigid() {
                        return Err("cframe");
                    }
                    Ok(self
                        .build
                        .then(|| Value::Spatial(spatial::SpatialValue::Pose(Arc::new(pose)))))
                }
                spatial::Kind::Color => {
                    let rgb = self.word::<3>()?;
                    Ok(self
                        .build
                        .then(|| Value::Spatial(spatial::SpatialValue::Color(rgb))))
                }
                spatial::Kind::Vector2 => {
                    let x = f64::from_le_bytes(self.word()?);
                    let y = f64::from_le_bytes(self.word()?);
                    if !(x.is_finite()
                        && y.is_finite()
                        && x.abs() <= f64::from(f32::MAX)
                        && y.abs() <= f64::from(f32::MAX))
                    {
                        return Err("vector2");
                    }
                    Ok(self
                        .build
                        .then(|| Value::Spatial(spatial::SpatialValue::Vector2([x, y]))))
                }
                spatial::Kind::UDim => {
                    let scale = f64::from_le_bytes(self.word()?);
                    let offset = i32::from_le_bytes(self.word()?);
                    if !(scale.is_finite() && scale.abs() <= f64::from(f32::MAX)) {
                        return Err("udim");
                    }
                    Ok(self
                        .build
                        .then(|| Value::Spatial(spatial::SpatialValue::UDim(scale, offset))))
                }
                spatial::Kind::UDim2 => {
                    let xs = f64::from_le_bytes(self.word()?);
                    let xo = i32::from_le_bytes(self.word()?);
                    let ys = f64::from_le_bytes(self.word()?);
                    let yo = i32::from_le_bytes(self.word()?);
                    if !(xs.is_finite()
                        && ys.is_finite()
                        && xs.abs() <= f64::from(f32::MAX)
                        && ys.abs() <= f64::from(f32::MAX))
                    {
                        return Err("udim2");
                    }
                    Ok(self.build.then(|| {
                        Value::Spatial(spatial::SpatialValue::UDim2([(xs, xo), (ys, yo)]))
                    }))
                }
                enum_kind if spatial::Kind::enum_family(enum_kind.name()).is_some() => {
                    let code = i32::from_le_bytes(self.word()?);
                    if !enum_kind.has_enum_code(code) {
                        return Err("enum");
                    }
                    Ok(self
                        .build
                        .then(|| Value::Spatial(spatial::SpatialValue::Enum(enum_kind, code))))
                }
                _ => unreachable!(),
            },
            Type::Bytes => {
                let n = u32::from_le_bytes(self.word()?) as usize;
                let raw = self.take(n)?;
                Ok(self.build.then(|| Value::Bytes(raw.to_vec())))
            }
            Type::Unit => {
                if self.word::<1>()? != [0] {
                    return Err("unit");
                }
                Ok(Some(Value::Unit))
            }
            Type::String => {
                let text = self.text()?;
                Ok(self.build.then(|| Value::String(text.to_owned())))
            }
            Type::Bool => {
                let [b] = self.word()?;
                if b > 1 {
                    return Err("bool");
                }
                Ok(Some(Value::Bool(b == 1)))
            }
            Type::U32 => Ok(Some(Value::U32(u32::from_le_bytes(self.word()?)))),
            Type::I32 => Ok(Some(Value::I32(i32::from_le_bytes(self.word()?)))),
            Type::Number | Type::Refined(_) | Type::Int => {
                let x = f64::from_le_bytes(self.word()?);
                if !x.is_finite() {
                    return Err("number");
                }
                if let Type::Refined(b) = ty {
                    if !b.contains(x) {
                        return Err("refinement");
                    }
                }
                if ty == Type::Int {
                    if x.to_bits() == (-0.0f64).to_bits()
                        || x.fract() != 0.0
                        || x.abs() > MAX_INT as f64
                    {
                        return Err("integer");
                    }
                    Ok(Some(Value::Int(x as i64)))
                } else {
                    Ok(Some(Value::Number(x)))
                }
            }
            _ => unreachable!(),
        }
    }
}

struct Writer {
    budget: Budget,
    remaining: usize,
    output: Option<Vec<u8>>,
}

impl Writer {
    fn put(&mut self, bytes: &[u8]) -> WireResult<()> {
        self.remaining = self.remaining.checked_sub(bytes.len()).ok_or("bytes")?;
        if let Some(out) = &mut self.output {
            out.extend_from_slice(bytes);
        }
        Ok(())
    }

    fn length(&mut self, n: usize) -> WireResult<()> {
        self.put(&u32::try_from(n).map_err(|_| "length")?.to_le_bytes())
    }

    fn write(&mut self, module: &Module, ty: Type, value: &Value, level: usize) -> WireResult<()> {
        match (ty, value) {
            (Type::Nominal(id), Value::Aggregate(record)) if value.valid(ty, module) => {
                let (fields, positional) = match &module.declarations[id].shape {
                    Shape::Record(fs) => (fs, false),
                    Shape::Enum(variants) => {
                        let index = variants
                            .iter()
                            .position(|(tag, _)| Some(tag.text.as_str()) == record.tag())
                            .ok_or("variant")?;
                        self.length(index)?;
                        (&variants[index].1, true)
                    }
                };
                self.budget.children(fields.len(), level)?;
                for (i, (name, child)) in fields.iter().enumerate() {
                    let v = if positional {
                        record.fields().get(i)
                    } else {
                        record.fields().iter().find(|(k, _)| k == &name.text)
                    }
                    .ok_or("field")?;
                    self.write(module, *child, &v.1, level + 1)?;
                }
                Ok(())
            }
            (Type::Applied(id), Value::Aggregate(a)) if value.valid(ty, module) => {
                if let Applied::Tuple(ts) = &module.applied[id] {
                    self.budget.children(ts.len(), level)?;
                    for (i, child) in ts.iter().enumerate() {
                        let (_, v) = a.fields().get(i).ok_or("field")?;
                        self.write(module, *child, v, level + 1)?;
                    }
                    return Ok(());
                }
                let (byte, child) = match (a.tag(), &module.applied[id]) {
                    (Some("Some"), Applied::Option(t)) => (1, Some(t)),
                    (Some("None"), Applied::Option(_)) => (0, None),
                    (Some("Ok"), Applied::Result(t, _)) => (0, Some(t)),
                    (Some("Err"), Applied::Result(_, e)) => (1, Some(e)),
                    _ => return Err("variant"),
                };
                self.put(&[byte])?;
                self.budget.children(usize::from(child.is_some()), level)?;
                if let Some(t) = child {
                    self.write(
                        module,
                        *t,
                        &a.fields().first().ok_or("payload")?.1,
                        level + 1,
                    )?;
                }
                Ok(())
            }
            (Type::Applied(id), Value::Map(map)) if value.valid(ty, module) => {
                let Applied::Map(k, v) = module.applied[id] else {
                    return Err("type");
                };
                self.length(map.entries.len())?;
                self.budget
                    .children(map.entries.len().checked_mul(2).ok_or("elements")?, level)?;
                use maps::Component::*;
                for (path, item) in &map.entries {
                    match (path.as_slice(), k) {
                        ([Text(s)], Type::String) => {
                            self.length(s.len())?;
                            self.put(s.as_bytes())?;
                        }
                        ([Bytes(b)], Type::Bytes) => {
                            self.length(b.len())?;
                            self.put(b)?;
                        }
                        ([Integer(n)], Type::Int) => {
                            self.write(module, k, &Value::Int(*n), level + 1)?
                        }
                        ([Integer(n)], Type::I32) => self.put(&(*n as i32).to_le_bytes())?,
                        ([Integer(n)], Type::U32) => self.put(&(*n as u32).to_le_bytes())?,
                        ([Bool(b)], Type::Bool) => self.put(&[u8::from(*b)])?,
                        _ => return Err("invalid map key"),
                    }
                    self.write(module, v, item, level + 1)?;
                }
                Ok(())
            }
            (Type::Unit, Value::Unit) => self.put(&[0]),
            (Type::Applied(id), Value::Array(items)) => {
                let Applied::Array(child) = module.applied[id] else {
                    return Err("type");
                };
                self.length(items.len())?;
                self.budget.children(items.len(), level)?;
                for v in items {
                    self.write(module, child, v, level + 1)?;
                }
                Ok(())
            }
            (Type::String, Value::String(s)) => {
                self.length(s.len())?;
                self.put(s.as_bytes())
            }
            (Type::Bytes, Value::Bytes(b)) => {
                self.length(b.len())?;
                self.put(b)
            }
            (Type::Spatial(kind), Value::Spatial(sv)) if value.valid(ty, module) => match (kind, sv) {
                (spatial::Kind::Vector, spatial::SpatialValue::Vector([x, y, z])) => {
                    self.put(&x.to_le_bytes())?;
                    self.put(&y.to_le_bytes())?;
                    self.put(&z.to_le_bytes())
                }
                (spatial::Kind::Pose, spatial::SpatialValue::Pose(p)) => {
                    for c in p.position.into_iter().chain(p.rotation.into_iter().flatten()) {
                        self.put(&c.to_le_bytes())?;
                    }
                    Ok(())
                }
                (spatial::Kind::Color, spatial::SpatialValue::Color(rgb)) => self.put(rgb),
                (spatial::Kind::Vector2, spatial::SpatialValue::Vector2([x, y])) => {
                    self.put(&x.to_le_bytes())?;
                    self.put(&y.to_le_bytes())
                }
                (spatial::Kind::UDim, spatial::SpatialValue::UDim(scale, offset)) => {
                    self.put(&scale.to_le_bytes())?;
                    self.put(&offset.to_le_bytes())
                }
                (spatial::Kind::UDim2, spatial::SpatialValue::UDim2([(xs, xo), (ys, yo)])) => {
                    self.put(&xs.to_le_bytes())?;
                    self.put(&xo.to_le_bytes())?;
                    self.put(&ys.to_le_bytes())?;
                    self.put(&yo.to_le_bytes())
                }
                (_, spatial::SpatialValue::Enum(_, code)) => self.put(&code.to_le_bytes()),
                _ => Err("type"),
            },
            (Type::Bool, Value::Bool(v)) => self.put(&[u8::from(*v)]),
            (Type::I32, Value::I32(v)) => self.put(&v.to_le_bytes()),
            (Type::U32, Value::U32(v)) => self.put(&v.to_le_bytes()),
            (Type::Int, Value::Int(v)) if value.valid(ty, module) => {
                self.put(&(*v as f64).to_le_bytes())
            }
            (_, Value::Number(v)) if value.valid(ty, module) => self.put(&v.to_le_bytes()),
            _ => Err("type"),
        }
    }
}

impl Module {
    /// Drain frames emitted by client source running on the reference host.
    pub fn take_remote_frames(&self) -> Vec<(String, Vec<u8>)> {
        self.remote_outbox.take()
    }

    /// Drain server frames with the exact recipient instance.
    pub fn take_targeted_remote_frames(&self) -> Vec<(String, ModelInstance, Vec<u8>)> {
        self.remote_targets.take()
    }

    fn wire_remote(&self, name: &str) -> WireResult<&Remote> {
        self.remotes
            .iter()
            .find(|r| r.name.text == name)
            .ok_or("unknown remote")
    }

    pub fn decode_remote(&self, name: &str, data: &[u8]) -> WireResult<Value> {
        let remote = self.wire_remote(name)?;
        if data.len() > remote.bytes as usize {
            return Err("bytes");
        }
        let pass = |build| {
            let mut reader = Reader {
                remaining: data,
                budget: remote.budget(),
                build,
            };
            let value = reader.read(self, remote.request, 1)?;
            if !reader.remaining.is_empty() {
                return Err("trailing bytes");
            }
            Ok(value)
        };
        pass(false)?;
        Ok(pass(true)?.unwrap())
    }

    pub fn encode_remote(&self, name: &str, value: &Value) -> WireResult<Vec<u8>> {
        let remote = self.wire_remote(name)?;
        let pass = |output| {
            let mut writer = Writer {
                remaining: remote.bytes as usize,
                budget: remote.budget(),
                output,
            };
            writer.write(self, remote.request, value, 1)?;
            Ok(writer)
        };
        let size = remote.bytes as usize - pass(None)?.remaining;
        Ok(pass(Some(Vec::with_capacity(size)))?.output.unwrap())
    }
}
