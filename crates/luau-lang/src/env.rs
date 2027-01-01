use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::types::{
    BaseTypes, ClassDef, ClassId, ClassKind, DocId, GenericId, Location, Member, TypeId, TypeStore,
};

#[derive(Clone, Debug)]
pub struct AliasDef {
    pub generics: Vec<(GenericId, String)>,
    pub packs: Vec<(GenericId, String)>,
    pub defaults: Vec<Option<TypeId>>,
    pub body: TypeId,
    pub def: Option<Location>,
    pub doc: Option<Arc<str>>,
}

#[derive(Clone, Debug)]
pub struct GlobalDef {
    pub ty: TypeId,
    pub def: Option<Location>,
    pub doc: Option<Arc<str>>,
    pub deprecated: bool,
}

#[derive(Clone, Debug)]
pub struct DefinitionFile {
    pub name: String,
    pub source: Arc<str>,
}

#[derive(Clone, Debug)]
pub struct GlobalEnv {
    pub base: Arc<BaseTypes>,
    pub classes: Vec<ClassDef>,
    pub class_types: Vec<TypeId>,
    pub class_names: HashMap<String, ClassId>,
    pub globals: BTreeMap<String, GlobalDef>,
    pub aliases: BTreeMap<String, AliasDef>,
    pub files: Vec<DefinitionFile>,
    pub next_generic: u32,
    pub problems: Vec<String>,
}

impl DocId {
    pub fn builtin(index: usize) -> DocId {
        DocId(u32::MAX - index as u32)
    }

    pub fn is_builtin(self) -> bool {
        self.0 >= u32::MAX - 64
    }

    pub fn builtin_index(self) -> usize {
        (u32::MAX - self.0) as usize
    }
}

impl GlobalEnv {
    pub fn empty() -> Self {
        Self {
            base: TypeStore::new().freeze(),
            classes: Vec::new(),
            class_types: Vec::new(),
            class_names: HashMap::new(),
            globals: BTreeMap::new(),
            aliases: BTreeMap::new(),
            files: Vec::new(),
            next_generic: 0,
            problems: Vec::new(),
        }
    }

    pub fn store(&self) -> TypeStore {
        TypeStore::over(self.base.clone())
    }

    pub fn class(&self, id: ClassId) -> &ClassDef {
        &self.classes[id.0 as usize]
    }

    pub fn class_named(&self, name: &str) -> Option<ClassId> {
        self.class_names.get(name).copied()
    }

    pub fn ancestry(&self, id: ClassId) -> Vec<ClassId> {
        let mut out = vec![id];
        let mut at = self.class(id).superclass;
        while let Some(parent) = at {
            if out.contains(&parent) {
                break;
            }
            out.push(parent);
            at = self.class(parent).superclass;
        }
        out
    }

    pub fn is_a(&self, id: ClassId, ancestor: ClassId) -> bool {
        let mut at = Some(id);
        let mut steps = 0usize;
        while let Some(cur) = at {
            if cur == ancestor {
                return true;
            }
            steps += 1;
            if steps > self.classes.len() {
                break;
            }
            at = self.class(cur).superclass;
        }
        false
    }

    pub fn is_a_named(&self, id: ClassId, ancestor: &str) -> bool {
        self.class_named(ancestor)
            .is_some_and(|ancestor| self.is_a(id, ancestor))
    }

    pub fn member(&self, id: ClassId, name: &str) -> Option<(ClassId, &Member)> {
        let mut at = Some(id);
        let mut steps = 0usize;
        while let Some(owner) = at {
            if let Some(member) = self.class(owner).members.get(name) {
                return Some((owner, member));
            }
            steps += 1;
            if steps > self.classes.len() {
                break;
            }
            at = self.class(owner).superclass;
        }
        None
    }

    pub fn members(&self, id: ClassId) -> Vec<(ClassId, &str, &Member)> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for owner in self.ancestry(id) {
            for (name, member) in &self.class(owner).members {
                if seen.insert(name.as_str()) {
                    out.push((owner, name.as_str(), member));
                }
            }
        }
        out
    }

    pub fn is_instance_class(&self, id: ClassId) -> bool {
        self.class(id).kind == ClassKind::Instance
    }

    pub fn class_type(&self, id: ClassId) -> TypeId {
        self.class_types[id.0 as usize]
    }

    pub fn enum_names(&self) -> Vec<&str> {
        self.classes
            .iter()
            .filter(|class| class.kind == ClassKind::EnumType)
            .filter_map(|class| class.enum_name.as_deref())
            .collect()
    }

    pub fn enum_item_class(&self, name: &str) -> Option<ClassId> {
        self.class_named(&format!("Enum_{name}"))
    }

    pub fn enum_type_class(&self, name: &str) -> Option<ClassId> {
        self.class_named(&format!("EnumType_{name}"))
    }

    pub fn file(&self, doc: DocId) -> Option<&DefinitionFile> {
        doc.is_builtin()
            .then(|| self.files.get(doc.builtin_index()))
            .flatten()
    }
}
