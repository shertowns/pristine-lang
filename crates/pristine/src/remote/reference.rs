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

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> WireResult<&'a [u8]> {
        let (head, rest) = self.remaining.split_at_checked(n).ok_or("bytes")?;
        self.remaining = rest;
        Ok(head)
    }

    fn word<const N: usize>(&mut self) -> WireResult<[u8; N]> {
        Ok(self.take(N)?.try_into().unwrap())
    }

    fn read(&mut self, module: &Module, ty: Type, level: usize) -> WireResult<Option<Value>> {
        match ty {
            Type::Nominal(id) => {
                let decl = &module.declarations[id];
                let Shape::Record(fields) = &decl.shape else {
                    unreachable!()
                };
                self.budget.children(fields.len(), level)?;
                let mut values = self.build.then(|| Vec::with_capacity(fields.len()));
                for (field, child) in fields {
                    let parsed = self.read(module, *child, level + 1)?;
                    if let Some(values) = &mut values {
                        values.push((field.text.clone(), parsed.unwrap()));
                    }
                }
                Ok(values.map(|mut fields| {
                    // Reference records compare fields in canonical name order.
                    fields.sort_by(|a, b| a.0.cmp(&b.0));
                    module.model_record(decl, fields)
                }))
            }
            Type::Applied(id) => {
                let Applied::Array(child) = module.applied[id] else {
                    unreachable!()
                };
                let n = u32::from_le_bytes(self.word()?) as usize;
                self.budget.children(n, level)?;
                let mut items = self.build.then(|| Vec::with_capacity(n));
                for _ in 0..n {
                    let item = self.read(module, child, level + 1)?;
                    if let Some(items) = &mut items {
                        items.push(item.unwrap());
                    }
                }
                Ok(items.map(Value::Array))
            }
            Type::String => {
                let n = u32::from_le_bytes(self.word()?) as usize;
                let text = std::str::from_utf8(self.take(n)?).map_err(|_| "utf8")?;
                Ok(self.build.then(|| Value::String(text.to_owned())))
            }
            Type::Bool => {
                let [b] = self.word()?;
                if b > 1 {
                    return Err("bool");
                }
                Ok(self.build.then_some(Value::Bool(b == 1)))
            }
            Type::U32 => Ok(Some(Value::U32(u32::from_le_bytes(self.word()?)))),
            Type::I32 => Ok(Some(Value::I32(i32::from_le_bytes(self.word()?)))),
            Type::Number | Type::Measured(_) | Type::Refined(_) | Type::Int => {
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
                let Shape::Record(fields) = &module.declarations[id].shape else {
                    unreachable!()
                };
                self.budget.children(fields.len(), level)?;
                for (name, child) in fields {
                    let (_, v) = record
                        .fields()
                        .iter()
                        .find(|(k, _)| k == &name.text)
                        .ok_or("field")?;
                    self.write(module, *child, v, level + 1)?;
                }
                Ok(())
            }
            (Type::Applied(id), Value::Array(items)) => {
                let Applied::Array(child) = module.applied[id] else {
                    unreachable!()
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
