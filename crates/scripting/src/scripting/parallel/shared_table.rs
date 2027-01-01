const MAX_UPDATE_ATTEMPTS: usize = 64;

const MAX_COPY_DEPTH: usize = 64;

static GRAPH: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum SharedKey {
    Int(i64),
    Text(String),
}

impl SharedKey {
    fn describe(&self) -> String {
        match self {
            Self::Int(index) => index.to_string(),
            Self::Text(name) => name.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum SharedValue {
    Bool(bool),
    Number(f64),
    Text(String),
    Vector2([f32; 2]),
    Vector3([f32; 3]),
    Color([f32; 3]),
    Transform {
        position: [f32; 3],
        rotation: [f32; 4],
    },
    UDim {
        scale: f32,
        offset: i32,
    },
    UDim2 {
        x: (f32, i32),
        y: (f32, i32),
    },
    Table(SharedTable),
    Buffer(Vec<u8>),
}

#[derive(Clone)]
struct Slot {
    value: SharedValue,
    version: u64,
}

pub(crate) struct MutableInner {
    map: std::collections::BTreeMap<SharedKey, Slot>,
    version: u64,
}

impl MutableInner {
    fn next_version(&mut self) -> u64 {
        self.version = self.version.wrapping_add(1);
        self.version
    }

    fn write(&mut self, key: SharedKey, value: Option<SharedValue>) {
        let version = self.next_version();
        match value {
            Some(value) => {
                self.map.insert(key, Slot { value, version });
            }
            None => {
                self.map.remove(&key);
            }
        }
    }
}

type FrozenMap = std::collections::BTreeMap<SharedKey, SharedValue>;

#[derive(Clone)]
pub(crate) enum Repr {
    Mutable(std::sync::Arc<std::sync::Mutex<MutableInner>>),
    Frozen(std::sync::Arc<FrozenMap>),
}

#[derive(Clone)]
pub(crate) struct SharedTable {
    pub(crate) repr: Repr,
}

impl std::fmt::Debug for SharedTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SharedTable({} entries)", self.len())
    }
}

fn frozen_error(key: &SharedKey, verb: &str) -> mlua::Error {
    mlua::Error::runtime(format!(
        "SharedTable is frozen; '{}' cannot be {verb}",
        key.describe()
    ))
}

impl SharedTable {
    pub(crate) fn new() -> Self {
        Self::mutable(std::collections::BTreeMap::new())
    }

    fn mutable(map: std::collections::BTreeMap<SharedKey, Slot>) -> Self {
        Self {
            repr: Repr::Mutable(std::sync::Arc::new(std::sync::Mutex::new(MutableInner {
                map,
                version: 0,
            }))),
        }
    }

    fn frozen(map: FrozenMap) -> Self {
        Self {
            repr: Repr::Frozen(std::sync::Arc::new(map)),
        }
    }

    fn lock_mutable(
        &self,
        key: &SharedKey,
        verb: &str,
    ) -> mlua::Result<std::sync::MutexGuard<'_, MutableInner>> {
        match &self.repr {
            Repr::Mutable(inner) => Ok(lock(inner)),
            Repr::Frozen(_) => Err(frozen_error(key, verb)),
        }
    }

    fn identity(&self) -> usize {
        match &self.repr {
            Repr::Mutable(inner) => std::sync::Arc::as_ptr(inner) as usize,
            Repr::Frozen(map) => std::sync::Arc::as_ptr(map) as *const u8 as usize,
        }
    }

    pub(crate) fn len(&self) -> usize {
        match &self.repr {
            Repr::Mutable(inner) => lock(inner).map.len(),
            Repr::Frozen(map) => map.len(),
        }
    }

    pub(crate) fn is_frozen(&self) -> bool {
        matches!(self.repr, Repr::Frozen(_))
    }

    pub(super) fn same(&self, other: &Self) -> bool {
        self.identity() == other.identity()
    }

    pub(crate) fn get(&self, key: &SharedKey) -> Option<SharedValue> {
        match &self.repr {
            Repr::Mutable(inner) => lock(inner).map.get(key).map(|slot| slot.value.clone()),
            Repr::Frozen(map) => map.get(key).cloned(),
        }
    }

    pub(crate) fn set(&self, key: SharedKey, value: Option<SharedValue>) -> mlua::Result<()> {
        if let Some(SharedValue::Table(nested)) = &value {
            let _graph = lock(&GRAPH);
            self.refuse_cycle(nested, &key)?;
            self.lock_mutable(&key, "assigned")?.write(key, value);
            return Ok(());
        }
        self.lock_mutable(&key, "assigned")?.write(key, value);
        Ok(())
    }

    pub(crate) fn update(
        &self,
        key: SharedKey,
        mut transform: impl FnMut(Option<SharedValue>) -> mlua::Result<Option<SharedValue>>,
    ) -> mlua::Result<Option<SharedValue>> {
        for _ in 0..MAX_UPDATE_ATTEMPTS {
            let (current, seen) = {
                let inner = self.lock_mutable(&key, "updated")?;
                match inner.map.get(&key) {
                    Some(slot) => (Some(slot.value.clone()), Some(slot.version)),
                    None => (None, None),
                }
            };
            let next = transform(current)?;
            let landed = match &next {
                Some(SharedValue::Table(nested)) => {
                    let _graph = lock(&GRAPH);
                    self.refuse_cycle(nested, &key)?;
                    self.commit(&key, seen, next.clone())?
                }
                _ => self.commit(&key, seen, next.clone())?,
            };
            if landed {
                return Ok(next);
            }
        }
        Err(mlua::Error::runtime(format!(
            "SharedTable.update failed on '{}' after {MAX_UPDATE_ATTEMPTS} attempts due to \
             concurrent or self-modification.",
            key.describe(),
            MAX_UPDATE_ATTEMPTS = MAX_UPDATE_ATTEMPTS
        )))
    }

    fn commit(
        &self,
        key: &SharedKey,
        seen: Option<u64>,
        next: Option<SharedValue>,
    ) -> mlua::Result<bool> {
        let mut inner = self.lock_mutable(key, "updated")?;
        if inner.map.get(key).map(|slot| slot.version) != seen {
            return Ok(false);
        }
        inner.write(key.clone(), next);
        Ok(true)
    }

    pub(crate) fn increment(&self, key: SharedKey, delta: f64) -> mlua::Result<f64> {
        let mut inner = self.lock_mutable(&key, "incremented")?;
        let current = match inner.map.get(&key).map(|slot| &slot.value) {
            Some(SharedValue::Number(number)) => *number,
            None => 0.0,
            Some(other) => {
                return Err(mlua::Error::runtime(format!(
                    "SharedTable.increment expects a number at '{}', found {}",
                    key.describe(),
                    other.type_name()
                )));
            }
        };
        let next = current + delta;
        inner.write(key, Some(SharedValue::Number(next)));
        Ok(next)
    }

    pub(crate) fn clear(&self) -> mlua::Result<()> {
        let Repr::Mutable(inner) = &self.repr else {
            return Err(mlua::Error::runtime(
                "SharedTable is frozen; it cannot be cleared",
            ));
        };
        let mut inner = lock(inner);
        inner.map.clear();
        inner.next_version();
        Ok(())
    }

    pub(crate) fn entries(&self) -> Vec<(SharedKey, SharedValue)> {
        match &self.repr {
            Repr::Mutable(inner) => lock(inner)
                .map
                .iter()
                .map(|(key, slot)| (key.clone(), slot.value.clone()))
                .collect(),
            Repr::Frozen(map) => map
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        }
    }

    fn nested(&self) -> Vec<SharedTable> {
        match &self.repr {
            Repr::Mutable(inner) => lock(inner)
                .map
                .values()
                .filter_map(|slot| match &slot.value {
                    SharedValue::Table(table) => Some(table.clone()),
                    _ => None,
                })
                .collect(),
            Repr::Frozen(map) => map
                .values()
                .filter_map(|value| match value {
                    SharedValue::Table(table) => Some(table.clone()),
                    _ => None,
                })
                .collect(),
        }
    }

    fn refuse_cycle(&self, value: &SharedTable, key: &SharedKey) -> mlua::Result<()> {
        if !value.reaches(self) {
            return Ok(());
        }
        Err(mlua::Error::runtime(format!(
            "SharedTable cannot hold {}: '{}' would make a cycle.",
            if value.same(self) {
                "itself"
            } else {
                "that table"
            },
            key.describe()
        )))
    }

    fn reaches(&self, target: &SharedTable) -> bool {
        let mut seen = std::collections::HashSet::new();
        let mut pending = vec![self.clone()];
        while let Some(table) = pending.pop() {
            if table.same(target) {
                return true;
            }
            if !seen.insert(table.identity()) {
                continue;
            }
            pending.extend(table.nested());
        }
        false
    }

    pub(crate) fn copy(&self, deep: bool, freeze: bool) -> mlua::Result<Self> {
        let mut copied_already = std::collections::HashMap::new();
        self.copy_into(deep, freeze, &mut copied_already, 0)
    }

    fn copy_into(
        &self,
        deep: bool,
        freeze: bool,
        copied_already: &mut std::collections::HashMap<usize, Self>,
        depth: usize,
    ) -> mlua::Result<Self> {
        if let Some(existing) = copied_already.get(&self.identity()) {
            return Ok(existing.clone());
        }
        if depth > MAX_COPY_DEPTH {
            return Err(mlua::Error::runtime(
                "a SharedTable changed shape while it was being cloned: the copy followed \
                 nested tables more than 64 deep, which only a table edited into a knot \
                 during the clone can produce. Clone it again.",
            ));
        }
        let entries = self.entries();
        let mut map = FrozenMap::new();
        for (key, value) in entries {
            let value = match (deep, value) {
                (true, SharedValue::Table(nested)) => {
                    SharedValue::Table(nested.copy_into(true, freeze, copied_already, depth + 1)?)
                }
                (_, value) => value,
            };
            map.insert(key, value);
        }
        let copied = if freeze {
            Self::frozen(map)
        } else {
            Self::mutable(
                map.into_iter()
                    .map(|(key, value)| (key, Slot { value, version: 0 }))
                    .collect(),
            )
        };
        copied_already.insert(self.identity(), copied.clone());
        Ok(copied)
    }
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl SharedValue {
    pub(crate) fn type_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "boolean",
            Self::Number(_) => "number",
            Self::Text(_) => "string",
            Self::Vector2(_) => "Vector2",
            Self::Vector3(_) => "Vector3",
            Self::Color(_) => "Color",
            Self::Transform { .. } => "Transform",
            Self::UDim { .. } => "UDim",
            Self::UDim2 { .. } => "UDim2",
            Self::Table(_) => "SharedTable",
            Self::Buffer(_) => "buffer",
        }
    }
}
