use std::borrow::Cow;
use std::sync::Arc;

use super::*;
use crate::env::DefinitionFile;
use crate::parser;

#[derive(Default, Debug)]
pub struct Tags {
    pub text: Option<Arc<str>>,
    pub magic: Option<Magic>,
    pub service: bool,
    pub creatable: bool,
    pub read_only: bool,
    pub event: bool,
    pub callback: bool,
    pub deprecated: Option<String>,
    pub security: Option<String>,
    pub thread_safety: Option<String>,
    pub category: Option<String>,
    pub default: Option<String>,
}

pub fn parse_tags(doc: Option<&str>) -> Tags {
    let mut tags = Tags::default();
    let Some(doc) = doc else {
        return tags;
    };
    if !doc.as_bytes().contains(&b'@') {
        let trimmed = doc.trim();
        if !trimmed.is_empty() {
            tags.text = Some(Arc::from(trimmed));
        }
        return tags;
    }
    let mut text = Vec::new();
    for line in doc.lines() {
        let trimmed = line.trim();
        let Some(tag) = trimmed.strip_prefix('@') else {
            text.push(line);
            continue;
        };
        let (name, value) = match tag.split_once(char::is_whitespace) {
            Some((name, value)) => (name, value.trim().to_owned()),
            None => (tag, String::new()),
        };
        match name {
            "magic" => tags.magic = Magic::from_name(&value),
            "service" => tags.service = true,
            "creatable" => tags.creatable = true,
            "readonly" => tags.read_only = true,
            "event" => tags.event = true,
            "callback" => tags.callback = true,
            "deprecated" => tags.deprecated = Some(value),
            "security" => tags.security = Some(value),
            "threadsafety" => tags.thread_safety = Some(value),
            "category" => tags.category = Some(value),
            "default" => tags.default = Some(value),
            _ => text.push(line),
        }
    }
    let joined = text.join("\n").trim().to_owned();
    if !joined.is_empty() {
        tags.text = Some(Arc::from(joined));
    }
    tags
}

pub fn build_env(files: &[(&str, &str)]) -> GlobalEnv {
    let parsed: Vec<Parsed> = files
        .iter()
        .map(|(_, source)| parser::parse(source))
        .collect();
    let mut env = GlobalEnv::empty();
    let mut store = TypeStore::new();
    env.files = files
        .iter()
        .map(|(name, source)| DefinitionFile {
            name: (*name).to_owned(),
            source: Arc::from(*source),
        })
        .collect();

    for parsed in &parsed {
        for stat in &parsed.chunk.block.stats {
            if let StatKind::DeclareClass { name, .. } = &stat.kind
                && !env.class_names.contains_key(&name.text)
            {
                let id = ClassId(env.classes.len() as u32);
                env.classes.push(ClassDef {
                    name: name.text.clone(),
                    superclass: None,
                    members: Default::default(),
                    indexer: None,
                    kind: ClassKind::Other,
                    creatable: false,
                    service: false,
                    doc: None,
                    def: None,
                    enum_name: None,
                });
                let ty = store.add(Type::Class(id));
                env.class_types.push(ty);
                env.class_names.insert(name.text.clone(), id);
            }
        }
    }

    let tree = InstanceTree::new();
    let mut next_generic = 0;
    let mut problems = Vec::new();
    for (index, parsed) in parsed.iter().enumerate() {
        let (next_env, next_store, generics) = {
            let mut checker = Checker::new(
                Cow::Owned(env),
                &tree,
                &NoModules,
                DocId::builtin(index),
                files[index].1,
                parsed,
                store,
                Mode::NonStrict,
                true,
            );
            checker.next_generic = next_generic;
            checker.check_chunk();
            checker.finish();
            let lines = &parsed.lines;
            for error in &parsed.errors {
                let line = lines.position(error.span.start).line + 1;
                problems.push(format!("{}:{line}: {}", files[index].0, error.message));
            }
            for diagnostic in &checker.diagnostics {
                if diagnostic.severity == crate::analysis::Severity::Error {
                    let line = lines.position(diagnostic.span.start).line + 1;
                    problems.push(format!("{}:{line}: {}", files[index].0, diagnostic.message));
                }
            }
            let generics = checker.next_generic;
            (checker.env.into_owned(), checker.store, generics)
        };
        env = next_env;
        store = next_store;
        next_generic = generics;
    }

    classify(&mut env);
    apply_magic(&mut store, &env);
    env.next_generic = next_generic;
    env.problems = problems;
    env.base = store.freeze();
    env
}

fn classify(env: &mut GlobalEnv) {
    let instance = env.class_named("Instance");
    let data_types = [
        "Vector3",
        "Vector2",
        "Transform",
        "Color",
        "UDim",
        "UDim2",
        "Ray",
        "Rect",
        "Region3",
    ];
    for index in 0..env.classes.len() {
        let id = ClassId(index as u32);
        let is_instance = instance.is_some_and(|instance| env.is_a(id, instance));
        let class = &mut env.classes[index];
        if let Some(name) = class.name.strip_prefix("EnumType_") {
            class.kind = ClassKind::EnumType;
            class.enum_name = Some(name.to_owned());
        } else if let Some(name) = class.name.strip_prefix("Enum_") {
            class.kind = ClassKind::EnumItem;
            class.enum_name = Some(name.to_owned());
        } else if is_instance {
            class.kind = ClassKind::Instance;
        } else if data_types.contains(&class.name.as_str()) || class.kind == ClassKind::Other {
            class.kind = ClassKind::DataType;
        }
    }
}

fn apply_magic(store: &mut TypeStore, env: &GlobalEnv) {
    let has_magic = |doc: Option<&str>| doc.is_some_and(|d| d.contains("@magic"));
    let mut marks: Vec<(TypeId, Magic)> = Vec::new();
    for index in 0..store.len() {
        let id = TypeId(index as u32);
        match store.get(id) {
            Type::Function(function) => {
                if has_magic(function.doc.as_deref())
                    && let Some(magic) = parse_tags(function.doc.as_deref()).magic
                {
                    marks.push((id, magic));
                }
            }
            Type::Table(table) => {
                for prop in table.props.values() {
                    if has_magic(prop.doc.as_deref())
                        && let Some(magic) = parse_tags(prop.doc.as_deref()).magic
                    {
                        marks.push((prop.ty, magic));
                    }
                }
            }
            _ => {}
        }
    }
    for class in &env.classes {
        for member in class.members.values() {
            if has_magic(member.doc.as_deref())
                && let Some(magic) = parse_tags(member.doc.as_deref()).magic
            {
                marks.push((member.ty, magic));
            }
        }
    }
    for global in env.globals.values() {
        if has_magic(global.doc.as_deref())
            && let Some(magic) = parse_tags(global.doc.as_deref()).magic
        {
            marks.push((global.ty, magic));
        }
    }
    for (id, magic) in marks {
        let targets: Vec<TypeId> = match store.get(id) {
            Type::Intersection(parts) => parts.to_vec(),
            _ => vec![id],
        };
        for target in targets {
            if let Some(function) = store.function_mut(target) {
                function.magic = Some(magic);
            }
        }
    }
    for index in 0..store.len() {
        let id = TypeId(index as u32);
        let has_tags = store.table_ref(id).is_some_and(|table| {
            table.props.values().any(|prop| {
                prop.doc
                    .as_deref()
                    .is_some_and(|doc| doc.contains("@deprecated") || doc.contains("@readonly"))
            })
        });
        if !has_tags {
            continue;
        }
        if let Some(table) = store.table_mut(id) {
            for prop in table.props.values_mut() {
                let Some(doc) = prop.doc.as_deref() else {
                    continue;
                };
                if !doc.contains("@deprecated") && !doc.contains("@readonly") {
                    continue;
                }
                let tags = parse_tags(Some(doc));
                if tags.deprecated.is_some() {
                    prop.deprecated = true;
                }
                if tags.read_only {
                    prop.read_only = true;
                }
            }
        }
    }
}

impl<'a> Checker<'a> {
    pub(crate) fn define_class(
        &mut self,
        stat: &'a Stat,
        name: &'a Name,
        superclass: Option<&'a Name>,
        members: &'a [ClassMember],
        indexer: Option<&'a (TypeExpr, TypeExpr)>,
    ) {
        if !self.defining {
            self.report(
                stat.span,
                Severity::Error,
                "declare",
                "'declare' is only allowed in definition files".to_owned(),
            );
            return;
        }
        let Some(id) = self.env.class_named(&name.text) else {
            return;
        };
        let class_tags = parse_tags(self.doc_before(stat.span.start).as_deref());
        let superclass = superclass.and_then(|superclass| self.env.class_named(&superclass.text));
        let mut converted = std::collections::BTreeMap::new();
        for member in members {
            let doc = self.doc_before(member.value.span.start.min(member.name.span.start));
            let tags = parse_tags(doc.as_deref());
            let ty = if member.method {
                match &member.value.kind {
                    TypeExprKind::Function {
                        generics,
                        packs,
                        params,
                        vararg,
                        vararg_pack,
                        returns,
                    } => self.convert_function_signature(
                        generics,
                        packs,
                        params,
                        vararg.as_deref(),
                        vararg_pack.as_ref(),
                        returns,
                        true,
                        Some(self.location(member.name.span)),
                        doc.clone(),
                    ),
                    _ => self.convert(&member.value),
                }
            } else {
                self.convert(&member.value)
            };
            let kind = if tags.event {
                MemberKind::Event
            } else if tags.callback {
                MemberKind::Callback
            } else if member.method {
                MemberKind::Method
            } else {
                MemberKind::Property
            };
            converted.insert(
                member.name.text.clone(),
                Member {
                    ty,
                    kind,
                    read_only: tags.read_only || kind == MemberKind::Event,
                    deprecated: tags.deprecated.is_some(),
                    security: tags.security,
                    thread_safety: tags.thread_safety,
                    category: tags.category,
                    default: tags.default,
                    doc,
                    def: Some(self.location(member.name.span)),
                },
            );
        }
        let indexer = indexer.map(|(key, value)| (self.convert(key), self.convert(value)));
        let def = Some(self.location(name.span));
        let env = self.env.to_mut();
        let class = &mut env.classes[id.0 as usize];
        let first = class.def.is_none();
        if superclass.is_some() {
            class.superclass = superclass;
        }
        class.members.extend(converted);
        if indexer.is_some() {
            class.indexer = indexer;
        }
        class.creatable |= class_tags.creatable;
        class.service |= class_tags.service;
        if class_tags.text.is_some() {
            class.doc = class_tags.text;
        }
        if first {
            class.def = def;
        }
    }
}
