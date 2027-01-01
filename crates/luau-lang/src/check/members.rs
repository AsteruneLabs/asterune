use super::*;

#[derive(Clone, Debug)]
pub(crate) struct Found {
    pub ty: TypeId,
    pub def: Option<Location>,
    pub owner: MemberOwner,
    pub read_only: bool,
    pub deprecated: bool,
    pub replacement: Option<String>,
}

impl Found {
    fn plain(ty: TypeId, owner: MemberOwner) -> Self {
        Self {
            ty,
            def: None,
            owner,
            read_only: false,
            deprecated: false,
            replacement: None,
        }
    }
}

const MAX_LOOKUP_DEPTH: u32 = 12;

impl<'a> Checker<'a> {
    fn is_plain_array(&self, ty: TypeId) -> bool {
        self.store.table_ref(ty).is_some_and(|table| {
            table.props.is_empty()
                && table.metatable.is_none()
                && table
                    .indexer
                    .is_some_and(|(key, _)| matches!(self.store.get(key), Type::Number))
        })
    }

    pub(crate) fn key_admits(&self, key: TypeId, name: &str) -> bool {
        match self.store.get(key) {
            Type::String | Type::Any | Type::Unknown => true,
            Type::StringLiteral(text) => text == name,
            Type::Union(members) => members.iter().any(|&member| self.key_admits(member, name)),
            _ => false,
        }
    }

    pub(crate) fn lookup_member(&mut self, object: TypeId, name: &str) -> Option<Found> {
        self.lookup_member_depth(object, name, 0)
    }

    fn lookup_member_depth(&mut self, object: TypeId, name: &str, depth: u32) -> Option<Found> {
        if depth > MAX_LOOKUP_DEPTH {
            return None;
        }
        match self.store.get(object) {
            Type::Any | Type::Error | Type::Pending => {
                Some(Found::plain(ANY, MemberOwner::Unknown))
            }
            Type::Generic(..) | Type::Unknown => None,
            Type::Opaque(opaque) if opaque.def.doc == self.doc => {
                let underlying = opaque.underlying;
                self.lookup_member_depth(underlying, name, depth + 1)
            }
            Type::Opaque(_) => None,
            Type::Never => Some(Found::plain(NEVER, MemberOwner::Unknown)),
            Type::Class(class) => {
                let class = *class;
                self.class_member(class, name)
            }
            Type::Instance(node) => {
                let node = *node;
                self.instance_member(node, name)
            }
            Type::Table(table) => {
                if let Some(prop) = table.props.get(name) {
                    let ty = if prop.ty == NIL && table.unsealed {
                        ANY
                    } else {
                        prop.ty
                    };
                    return Some(Found {
                        ty,
                        def: prop.def,
                        owner: MemberOwner::Table(object),
                        read_only: prop.read_only,
                        deprecated: prop.deprecated,
                        replacement: None,
                    });
                }
                let metatable = table.metatable;
                let indexer = table.indexer;
                if let Some(metatable) = metatable {
                    let index = self
                        .store
                        .table_ref(metatable)
                        .and_then(|meta| meta.props.get("__index"))
                        .map(|prop| prop.ty);
                    if let Some(index) = index {
                        if let Some(function) = self.store.function_arc(index) {
                            let returns = self.function_returns(index, &function);
                            return Some(Found::plain(returns.first(), MemberOwner::Table(object)));
                        }
                        if let Some(found) = self.lookup_member_depth(index, name, depth + 1) {
                            return Some(found);
                        }
                    }
                }
                if let Some((key, value)) = indexer
                    && self.key_admits(key, name)
                {
                    return Some(Found::plain(value, MemberOwner::Table(object)));
                }
                None
            }
            Type::String | Type::StringLiteral(_) => {
                let library = self.env.globals.get("string").map(|global| global.ty)?;
                self.lookup_member_depth(library, name, depth + 1)
            }
            Type::Union(types) => {
                let types = std::sync::Arc::clone(types);
                let mut found: Vec<Found> = Vec::new();
                let mut missing = false;
                for &ty in types.iter() {
                    if ty == NIL {
                        continue;
                    }
                    match self.lookup_member_depth(ty, name, depth + 1) {
                        Some(hit) => found.push(hit),
                        None if self
                            .store
                            .table_ref(ty)
                            .is_some_and(|table| table.unsealed && table.metatable.is_none()) =>
                        {
                            found.push(Found::plain(NIL, MemberOwner::Table(ty)));
                        }
                        None if self.is_plain_array(ty) => {
                            found.push(Found::plain(NIL, MemberOwner::Table(ty)));
                        }
                        None => missing = true,
                    }
                }
                if found.is_empty() || (missing && self.mode == Mode::Strict) {
                    return None;
                }
                let types: Vec<TypeId> = found.iter().map(|hit| hit.ty).collect();
                let ty = self.store.union(types);
                let mut first = found.into_iter().next().expect("one");
                first.ty = ty;
                Some(first)
            }
            Type::Intersection(types) => {
                let types = std::sync::Arc::clone(types);
                for &ty in types.iter() {
                    if let Some(found) = self.lookup_member_depth(ty, name, depth + 1) {
                        return Some(found);
                    }
                }
                None
            }
            Type::Vector => match name {
                "x" | "y" | "z" | "X" | "Y" | "Z" | "Magnitude" => {
                    Some(Found::plain(NUMBER, MemberOwner::Unknown))
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn class_member(&mut self, class: ClassId, name: &str) -> Option<Found> {
        let env = self.env.as_ref();
        if let Some((owner, member)) = env.member(class, name) {
            let replacement = member
                .doc
                .as_deref()
                .and_then(|doc| doc.split("@deprecated").nth(1))
                .and_then(|rest| rest.split_whitespace().next())
                .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()).to_owned())
                .filter(|word| !word.is_empty());
            return Some(Found {
                ty: member.ty,
                def: member.def,
                owner: MemberOwner::Class(owner),
                read_only: member.read_only,
                deprecated: member.deprecated,
                replacement,
            });
        }
        let indexer = env.class(class).indexer;
        indexer.map(|(_, value)| Found::plain(value, MemberOwner::Class(class)))
    }

    fn instance_member(&mut self, node: NodeId, name: &str) -> Option<Found> {
        let tree = self.tree;
        let entry = tree.get(node)?;
        let class = self
            .env
            .class_named(&entry.class)
            .or_else(|| self.env.class_named("Instance"));
        if name == "Parent"
            && let Some(parent) = entry.parent
        {
            let ty = self.store.add(Type::Instance(parent));
            let mut found = Found::plain(ty, MemberOwner::Instance(node));
            if let Some(class) = class
                && let Some((owner, member)) = self.env.member(class, "Parent")
            {
                found.def = member.def;
                found.owner = MemberOwner::Class(owner);
            }
            return Some(found);
        }
        if let Some(class) = class
            && let Some(found) = self.class_member(class, name)
        {
            return Some(found);
        }
        let child = tree.child(node, name)?;
        let ty = self.store.add(Type::Instance(child));
        Some(Found::plain(ty, MemberOwner::Child(child)))
    }

    pub(crate) fn report_missing_member(&mut self, object: TypeId, name: &Name, write: bool) {
        if self.defining {
            return;
        }
        let (message, severity) = match self.store.get(object).clone() {
            Type::Class(class) => {
                let class_name = self.display(object);
                let kind = self.env.class(class).kind.clone();
                if kind == ClassKind::Instance {
                    let general = self.env.class(class).name == "Instance";
                    if self.mode != Mode::Strict && (!write || general) {
                        return;
                    }
                    (
                        format!("'{}' is not a valid member of {class_name}", name.text),
                        Severity::Warning,
                    )
                } else if kind == ClassKind::EnumType {
                    let enum_name = self.env.class(class).enum_name.clone().unwrap_or_default();
                    (
                        format!("'{}' is not a valid item of Enum.{enum_name}", name.text),
                        Severity::Warning,
                    )
                } else {
                    (
                        format!("'{}' is not a member of {class_name}", name.text),
                        Severity::Warning,
                    )
                }
            }
            Type::Instance(node) => {
                let path = self.tree.path(node);
                let class = self
                    .tree
                    .get(node)
                    .map(|node| node.class.clone())
                    .unwrap_or_default();
                (
                    format!(
                        "'{}' is not a valid member of {class} \"{path}\"",
                        name.text
                    ),
                    Severity::Warning,
                )
            }
            Type::Nil => (
                format!("Attempt to index nil with '{}'", name.text),
                Severity::Warning,
            ),
            Type::Opaque(opaque) => (
                format!(
                    "'{}' is opaque: only the module that declares it can see inside it (no '{}')",
                    opaque.name, name.text
                ),
                Severity::Error,
            ),
            Type::Generic(_, generic) => (
                format!(
                    "'{generic}' could be any type, so it has no member '{}'",
                    name.text
                ),
                Severity::Error,
            ),
            Type::Unknown => (
                format!(
                    "Cannot {} '{}' of a value of type 'unknown'; narrow it first (type(x) == \"table\")",
                    if write { "write" } else { "read" },
                    name.text
                ),
                Severity::Error,
            ),
            Type::Number | Type::Boolean | Type::BooleanLiteral(_) | Type::Function(_) => (
                format!("Cannot read '{}' of a {}", name.text, self.display(object)),
                Severity::Warning,
            ),
            Type::Table(table)
                if !table.unsealed && table.metatable.is_none() && table.indexer.is_none() =>
            {
                (
                    format!("'{}' is not a field of {}", name.text, self.display(object)),
                    Severity::Warning,
                )
            }
            Type::Union(types) if self.mode == Mode::Strict && types.contains(&NIL) => {
                let present = self.store.without_nil(object, false);
                if present != object && present != NEVER {
                    if self.lookup_member(present, &name.text).is_none() {
                        self.report_missing_member(present, name, write);
                    } else {
                        self.check_optional_access(object, name);
                    }
                }
                return;
            }
            Type::Intersection(_) if self.mode == Mode::Strict => (
                format!("'{}' is not a field of {}", name.text, self.display(object)),
                Severity::Error,
            ),
            Type::Union(_) if self.mode == Mode::Strict => (
                format!(
                    "'{}' is not a field of every variant of {}; check which one it is first",
                    name.text,
                    self.display(object)
                ),
                Severity::Error,
            ),
            _ => return,
        };
        self.report(name.span, severity, "unknown-member", message);
    }

    pub(crate) fn magic(
        &mut self,
        magic: Magic,
        self_arg: Option<TypeId>,
        args: &'a [Expr],
        arg_types: &[TypeId],
        expr: &'a Expr,
    ) -> Option<Pack> {
        let string_arg = |index: usize| -> Option<String> {
            match args.get(index).map(|arg| &arg.kind) {
                Some(ExprKind::String(text)) => Some(text.clone()),
                _ => None,
            }
        };
        let object_node = self_arg.and_then(|object| match self.store.get(object) {
            Type::Instance(node) => Some(*node),
            _ => None,
        });
        match magic {
            Magic::Require => {
                let target = arg_types.first().copied()?;
                let span = args.first().map_or(expr.span, |arg| arg.span);
                let found = match self.store.get(target).clone() {
                    Type::Instance(node) => self.modules.module(node),
                    Type::StringLiteral(path) => self.modules.package(&path),
                    _ => {
                        let intended = args.first().is_some_and(|arg| {
                            matches!(&arg.kind, ExprKind::Assertion { annotation, .. }
                                if matches!(&annotation.kind, TypeExprKind::Reference { prefix: None, name, args }
                                    if name.text == "any" && args.is_empty()))
                        });
                        if self.modules.closed() && !intended {
                            self.report(
                                span,
                                Severity::Error,
                                "dynamic-require",
                                "require needs a path written out, like require(\"./Sibling\"): one made at run time can't be checked".into(),
                            );
                        }
                        Err(RequireFailure::Unknown)
                    }
                };
                let analysis = match found {
                    Ok(analysis) => analysis,
                    Err(failure) => {
                        let message = match failure {
                            RequireFailure::Unknown => None,
                            RequireFailure::Missing(why) => Some(why),
                            RequireFailure::Cycle => Some(
                                "this module requires itself through the modules it requires; give the shared part a module of its own".into(),
                            ),
                            RequireFailure::TooDeep => Some(
                                "the chain of requires from here is deeper than the checker follows (32 modules)".into(),
                            ),
                        };
                        if let Some(message) = message {
                            self.report(span, Severity::Error, "unresolved-require", message);
                        }
                        return None;
                    }
                };
                let returns = self.import(&analysis, analysis.returns);
                let exported: std::collections::BTreeMap<String, AliasDef> = analysis
                    .exported_types
                    .iter()
                    .map(|(name, alias)| (name.clone(), alias.clone()))
                    .collect::<Vec<_>>()
                    .into_iter()
                    .map(|(name, mut alias)| {
                        alias.body = self.import(&analysis, alias.body);
                        alias.defaults = alias
                            .defaults
                            .iter()
                            .map(|default| default.map(|ty| self.import(&analysis, ty)))
                            .collect();
                        (name, alias)
                    })
                    .collect();
                self.required_exports.insert(expr.id, exported);
                Some(Pack::one(returns))
            }
            Magic::GetService | Magic::FindService => {
                let class = string_arg(0)?;
                let ty = match self.service_node(&class) {
                    Some(node) => self.store.add(Type::Instance(node)),
                    None => {
                        let Some(id) = self.env.class_named(&class) else {
                            if !self.defining {
                                self.report(
                                    args[0].span,
                                    Severity::Error,
                                    "unknown-service",
                                    format!("'{class}' is not a service of this engine"),
                                );
                            }
                            return None;
                        };
                        if !self.env.class(id).service && !self.defining {
                            self.report(
                                args[0].span,
                                Severity::Error,
                                "unknown-service",
                                format!("'{class}' is not a service"),
                            );
                        }
                        self.env.class_type(id)
                    }
                };
                let ty = if magic == Magic::FindService {
                    self.store.make_optional(ty)
                } else {
                    ty
                };
                Some(Pack::one(ty))
            }
            Magic::InstanceNew => {
                let class = string_arg(0)?;
                match self.env.class_named(&class) {
                    Some(id) => {
                        if let Some(table) = args.get(1) {
                            self.constructor_table(id, table, arg_types.get(1).copied(), false);
                        }
                        let creatable = self.env.class(id).creatable;
                        if !creatable && !self.defining {
                            self.report(
                                args[0].span,
                                Severity::Error,
                                "not-creatable",
                                format!("'{class}' cannot be created with Instance.new"),
                            );
                        }
                        Some(Pack::one(self.env.class_type(id)))
                    }
                    None => {
                        self.report(
                            args[0].span,
                            Severity::Error,
                            "unknown-class",
                            format!("'{class}' is not a class"),
                        );
                        None
                    }
                }
            }
            Magic::FindFirstChild | Magic::WaitForChild => {
                let name = string_arg(0)?;
                let node = object_node?;
                let recursive = magic == Magic::FindFirstChild
                    && matches!(args.get(1).map(|arg| &arg.kind), Some(ExprKind::True));
                let child = if recursive {
                    self.tree.find_descendant(node, &|entry| entry.name == name)
                } else {
                    self.tree.child(node, &name)
                }?;
                let ty = self.store.add(Type::Instance(child));
                let ty = if magic == Magic::FindFirstChild {
                    self.store.make_optional(ty)
                } else {
                    ty
                };
                Some(Pack::one(ty))
            }
            Magic::FindFirstChildOfClass | Magic::FindFirstChildWhichIsA => {
                let class = string_arg(0)?;
                let id = self.env.class_named(&class)?;
                let ty = match object_node {
                    Some(node) => {
                        let env = self.env.as_ref();
                        let exact = magic == Magic::FindFirstChildOfClass;
                        let found = self.tree.children(node).iter().copied().find(|child| {
                            self.tree.get(*child).is_some_and(|entry| {
                                if exact {
                                    entry.class == class
                                } else {
                                    env.class_named(&entry.class)
                                        .is_some_and(|c| env.is_a(c, id))
                                }
                            })
                        });
                        match found {
                            Some(child) => self.store.add(Type::Instance(child)),
                            None => self.env.class_type(id),
                        }
                    }
                    None => self.env.class_type(id),
                };
                Some(Pack::one(self.store.make_optional(ty)))
            }
            Magic::FindFirstAncestor => {
                let name = string_arg(0)?;
                let node = object_node?;
                let found = self.tree.find_ancestor(node, &|entry| entry.name == name)?;
                let ty = self.store.add(Type::Instance(found));
                Some(Pack::one(self.store.make_optional(ty)))
            }
            Magic::FindFirstAncestorOfClass | Magic::FindFirstAncestorWhichIsA => {
                let class = string_arg(0)?;
                let id = self.env.class_named(&class)?;
                let ty = self.env.class_type(id);
                Some(Pack::one(self.store.make_optional(ty)))
            }
            Magic::Clone => {
                let object = self_arg?;
                let ty = match self.store.get(object) {
                    Type::Instance(node) => {
                        let class = self.tree.get(*node).map(|entry| entry.class.clone())?;
                        let id = self.env.class_named(&class)?;
                        self.env.class_type(id)
                    }
                    _ => object,
                };
                Some(Pack::one(ty))
            }
            Magic::SetMetatable => {
                let table = arg_types.first().copied()?;
                let metatable = arg_types.get(1).copied()?;
                if !self.store.is_local(table) || self.store.table_ref(table).is_none() {
                    return Some(Pack::one(table));
                }
                if self.store.table_ref(metatable).is_none() {
                    return Some(Pack::one(table));
                }
                let instance = self
                    .store
                    .table_ref(metatable)
                    .and_then(|meta| meta.instance);
                match instance {
                    Some(instance) if self.store.is_local(instance) => {
                        let props = self
                            .store
                            .table_ref(table)
                            .map(|table| table.props.clone())
                            .unwrap_or_default();
                        if let Some(target) = self.store.table_mut(instance) {
                            for (name, prop) in props {
                                target.props.entry(name).or_insert(prop);
                            }
                        }
                        Some(Pack::one(instance))
                    }
                    _ => {
                        if let Some(target) = self.store.table_mut(table) {
                            target.metatable = Some(metatable);
                        }
                        if self.store.is_local(metatable)
                            && let Some(meta) = self.store.table_mut(metatable)
                        {
                            meta.instance = Some(table);
                        }
                        self.name_class(metatable, table);
                        Some(Pack::one(table))
                    }
                }
            }
            Magic::GetMetatable => {
                let table = arg_types.first().copied()?;
                let metatable = self
                    .store
                    .table_ref(table)
                    .and_then(|table| table.metatable)?;
                Some(Pack::one(metatable))
            }
            Magic::Assert => {
                let value = arg_types.first().copied()?;
                let mut head = vec![self.store.without_nil(value, true)];
                head.extend(arg_types.iter().skip(1).copied());
                Some(Pack::many(head))
            }
            Magic::Typeof | Magic::Type => Some(Pack::one(STRING)),
            Magic::Select => {
                if string_arg(0).as_deref() == Some("#") {
                    return Some(Pack::one(NUMBER));
                }
                let rest: Vec<TypeId> = arg_types.iter().skip(1).copied().collect();
                if rest.is_empty() {
                    return Some(Pack {
                        head: Vec::new(),
                        tail: Some(Tail::Variadic(ANY)),
                    });
                }
                let value = self.store.union(rest);
                Some(Pack {
                    head: Vec::new(),
                    tail: Some(Tail::Variadic(value)),
                })
            }
            Magic::Unpack => {
                let table = arg_types.first().copied()?;
                let (_, value) = self.iterate(table);
                Some(Pack {
                    head: Vec::new(),
                    tail: Some(Tail::Variadic(value)),
                })
            }
            Magic::TableClone => {
                let table = arg_types.first().copied()?;
                Some(Pack::one(table))
            }
            Magic::TableFreeze => {
                let table = arg_types.first().copied()?;
                let Some(mut frozen) = self.store.table_ref(table).cloned() else {
                    return Some(Pack::one(table));
                };
                for prop in frozen.props.values_mut() {
                    prop.read_only = true;
                }
                frozen.frozen = true;
                frozen.unsealed = false;
                let name = self.store.name_of(table).map(str::to_owned);
                let ty = self.store.table(frozen);
                if let Some(name) = name {
                    self.store.set_name(ty, name);
                }
                Some(Pack::one(ty))
            }
            Magic::GetChildren | Magic::GetDescendants => {
                let node = object_node?;
                let children = self.tree.children(node);
                if magic == Magic::GetChildren && !children.is_empty() {
                    let first = self
                        .tree
                        .get(children[0])
                        .map(|entry| entry.class.clone())?;
                    if children.iter().all(|child| {
                        self.tree
                            .get(*child)
                            .is_some_and(|entry| entry.class == first)
                    }) {
                        let id = self.env.class_named(&first)?;
                        let element = self.env.class_type(id);
                        let array = self.store.table(TableType {
                            indexer: Some((NUMBER, element)),
                            ..TableType::default()
                        });
                        return Some(Pack::one(array));
                    }
                }
                None
            }
            Magic::TableInsert => {
                let list = arg_types.first().copied()?;
                let value = arg_types.last().copied().filter(|_| arg_types.len() >= 2)?;
                if !self.store.is_local(list)
                    || matches!(
                        self.store.get(value),
                        Type::Any | Type::Error | Type::Unknown
                    )
                {
                    return None;
                }
                let value = self.store.widen(value);
                let table = self.store.table_ref(list)?;
                let (unsealed, indexer, empty) =
                    (table.unsealed, table.indexer, table.props.is_empty());
                if !unsealed || !empty {
                    return None;
                }
                let element = match indexer {
                    None => value,
                    Some((key, existing)) if key == NUMBER && existing != value => {
                        self.store.union(vec![existing, value])
                    }
                    Some(_) => return None,
                };
                if let Some(table) = self.store.table_mut(list) {
                    table.indexer = Some((NUMBER, element));
                }
                None
            }
            Magic::IsA | Magic::Pairs | Magic::IPairs | Magic::Next | Magic::ComponentDefine => {
                None
            }
            Magic::GetComponent | Magic::AddComponent => {
                self.component_call(magic == Magic::AddComponent, args, arg_types)
            }
            Magic::ComponentSpec => {
                self.component_spec_call(expr, args, arg_types, self_arg);
                None
            }
            Magic::ObjectNew | Magic::ObjectRecipe => {
                if let (Some(table), Some(object)) = (args.first(), self.env.class_named("Object"))
                {
                    self.constructor_table(
                        object,
                        table,
                        arg_types.first().copied(),
                        magic == Magic::ObjectRecipe,
                    );
                }
                None
            }
        }
    }

    pub(crate) fn import(&mut self, analysis: &Analysis, ty: TypeId) -> TypeId {
        if !analysis.store.is_local(ty) {
            return ty;
        }
        let key = (analysis.doc, ty);
        if let Some(existing) = self.imported.get(&key) {
            return *existing;
        }
        let slot = self.store.add(Type::Pending);
        self.imported.insert(key, slot);
        if let Some(name) = analysis.store.name_of(ty) {
            self.store.set_name(slot, name.to_owned());
        }
        let copied = match analysis.store.get(ty).clone() {
            Type::Function(function) => {
                let mut function = (*function).clone();
                for param in &mut function.params {
                    param.ty = self.import(analysis, param.ty);
                }
                function.vararg = function.vararg.map(|ty| self.import(analysis, ty));
                function.returns = self.import_pack(analysis, &function.returns);
                function.body = None;
                Type::Function(std::sync::Arc::new(function))
            }
            Type::Table(table) => {
                let mut table = (*table).clone();
                for prop in table.props.values_mut() {
                    prop.ty = self.import(analysis, prop.ty);
                }
                table.indexer = table
                    .indexer
                    .map(|(key, value)| (self.import(analysis, key), self.import(analysis, value)));
                table.metatable = table.metatable.map(|meta| self.import(analysis, meta));
                table.instance = table
                    .instance
                    .map(|instance| self.import(analysis, instance));
                table.unsealed = false;
                Type::Table(std::sync::Arc::new(table))
            }
            Type::Opaque(opaque) => {
                let mut opaque = (*opaque).clone();
                opaque.underlying = self.import(analysis, opaque.underlying);
                Type::Opaque(std::sync::Arc::new(opaque))
            }
            Type::Union(types) => {
                Type::Union(types.iter().map(|&ty| self.import(analysis, ty)).collect())
            }
            Type::Intersection(types) => {
                Type::Intersection(types.iter().map(|&ty| self.import(analysis, ty)).collect())
            }
            other => other,
        };
        self.store.set(slot, copied);
        slot
    }

    fn import_pack(&mut self, analysis: &Analysis, pack: &Pack) -> Pack {
        Pack {
            head: pack
                .head
                .iter()
                .map(|ty| self.import(analysis, *ty))
                .collect(),
            tail: match &pack.tail {
                Some(Tail::Variadic(ty)) => Some(Tail::Variadic(self.import(analysis, *ty))),
                other => other.clone(),
            },
        }
    }
}
