use std::sync::Arc;

use super::*;

impl<'a> Checker<'a> {
    pub(crate) fn convert(&mut self, ty: &'a TypeExpr) -> TypeId {
        match &ty.kind {
            TypeExprKind::Reference { prefix, name, args } => {
                self.convert_reference(prefix.as_ref(), name, args, ty.span)
            }
            TypeExprKind::Typeof(expr) => {
                if self.defining {
                    return ANY;
                }
                self.infer(expr, None)
            }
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
                false,
                None,
                None,
            ),
            TypeExprKind::Table { props, indexer } => {
                let mut table = TableType {
                    def: Some(self.location(ty.span)),
                    ..TableType::default()
                };
                for prop in props {
                    let value = self.convert(&prop.value);
                    let mut entry = Prop::new(value, Some(self.location(prop.name.span)));
                    entry.read_only = prop.access == Access::Read;
                    entry.doc = self.doc_before(prop.name.span.start);
                    table.props.insert(prop.name.text.clone(), entry);
                }
                if let Some(indexer) = indexer {
                    let key = self.convert(&indexer.0);
                    let value = self.convert(&indexer.1);
                    table.indexer = Some((key, value));
                }
                self.store.table(table)
            }
            TypeExprKind::Union(types) => {
                let converted: Vec<TypeId> =
                    types.iter().map(|inner| self.convert(inner)).collect();
                self.store.union(converted)
            }
            TypeExprKind::Intersection(types) => {
                let converted: Vec<TypeId> =
                    types.iter().map(|inner| self.convert(inner)).collect();
                self.store.intersection(converted)
            }
            TypeExprKind::Optional(inner) => {
                let inner = self.convert(inner);
                self.store.make_optional(inner)
            }
            TypeExprKind::StringSingleton(text) => self.store.string_literal(text),
            TypeExprKind::BooleanSingleton(value) => {
                if *value {
                    TRUE
                } else {
                    FALSE
                }
            }
            TypeExprKind::Nil => NIL,
            TypeExprKind::Paren(inner) => self.convert(inner),
            TypeExprKind::Error => ERROR,
        }
    }

    fn convert_reference(
        &mut self,
        prefix: Option<&'a Name>,
        name: &'a Name,
        args: &'a [TypeArg],
        span: Span,
    ) -> TypeId {
        if let Some(prefix) = prefix {
            return self.convert_qualified(prefix, name, args, span);
        }
        if name.is_missing() {
            return ERROR;
        }
        match name.text.as_str() {
            "any" => return ANY,
            "unknown" => return UNKNOWN,
            "never" => return NEVER,
            "nil" => return NIL,
            "boolean" => return BOOLEAN,
            "number" => return NUMBER,
            "string" => return STRING,
            "thread" => return THREAD,
            "buffer" => return BUFFER,
            "integer" => return INTEGER,
            "vector" => return VECTOR,
            "userdata" => return ANY,
            "table" => {
                return self.store.table(TableType {
                    indexer: Some((ANY, ANY)),
                    ..TableType::default()
                });
            }
            "function" => {
                return self.store.function(FunctionType {
                    vararg: Some(ANY),
                    returns: Pack {
                        head: Vec::new(),
                        tail: Some(Tail::Variadic(ANY)),
                    },
                    ..FunctionType::default()
                });
            }
            _ => {}
        }
        let binding = self.types.lookup(&name.text);
        match binding {
            Some(TypeBinding::Generic(ty, decl)) => {
                match decl {
                    Some(_) => self.generic_reference(decl, name),
                    None => self.names.push(NameRef {
                        span: name.span,
                        resolved: Resolved::BuiltinType(name.text.clone()),
                        ty,
                        write: false,
                    }),
                }
                return ty;
            }
            Some(TypeBinding::Pack(_, _, decl)) => {
                self.generic_reference(decl, name);
                return ANY;
            }
            Some(TypeBinding::Alias(alias)) => {
                if let Some(decl) = self.decl_of_alias(&name.text, &alias) {
                    self.decls[decl.0 as usize].references.push(name.span);
                    self.names.push(NameRef {
                        span: name.span,
                        resolved: Resolved::Type(decl),
                        ty: alias.body,
                        write: false,
                    });
                }
                return self.instantiate_alias(&alias, args);
            }
            None => {}
        }
        if let Some(alias) = self.env.aliases.get(&name.text).cloned() {
            self.names.push(NameRef {
                span: name.span,
                resolved: Resolved::BuiltinType(name.text.clone()),
                ty: alias.body,
                write: false,
            });
            return self.instantiate_alias(&alias, args);
        }
        if let Some(class) = self.env.class_named(&name.text) {
            let ty = self.env.class_type(class);
            self.names.push(NameRef {
                span: name.span,
                resolved: Resolved::BuiltinType(name.text.clone()),
                ty,
                write: false,
            });
            return ty;
        }
        self.report(
            name.span,
            Severity::Error,
            "unknown-type",
            format!("Unknown type '{}'", name.text),
        );
        ERROR
    }

    fn decl_of_alias(&self, name: &str, alias: &AliasDef) -> Option<DeclId> {
        let def = alias.def?;
        if def.doc != self.doc {
            return None;
        }
        self.decls
            .iter()
            .position(|decl| {
                decl.kind == DeclKind::TypeAlias && decl.name == name && decl.span == def.span
            })
            .map(|index| DeclId(index as u32))
    }

    fn convert_qualified(
        &mut self,
        prefix: &'a Name,
        name: &'a Name,
        args: &'a [TypeArg],
        span: Span,
    ) -> TypeId {
        if prefix.text == "Enum" {
            if let Some(class) = self.env.enum_item_class(&name.text) {
                return self.env.class_type(class);
            }
            self.report(
                span,
                Severity::Error,
                "unknown-type",
                format!("Unknown enum 'Enum.{}'", name.text),
            );
            return ERROR;
        }
        if let Some((decl, _)) = self.scope.lookup(&prefix.text) {
            self.reference(decl, prefix.span, self.decls[decl.0 as usize].ty, false);
            if let Some(alias) = self
                .module_types
                .get(&decl)
                .and_then(|types| types.get(&name.text))
                .cloned()
            {
                return self.instantiate_alias(&alias, args);
            }
            if self.unread_modules.contains(&decl) {
                return ANY;
            }
            self.report(
                span,
                Severity::Error,
                "unknown-type",
                format!(
                    "Unknown type '{}.{}': '{}' is not a required module, so it names no types",
                    prefix.text, name.text, prefix.text
                ),
            );
            return ERROR;
        }
        self.report(
            span,
            Severity::Error,
            "unknown-type",
            format!("Unknown type '{}.{}'", prefix.text, name.text),
        );
        ERROR
    }

    fn instantiate_alias(&mut self, alias: &AliasDef, args: &'a [TypeArg]) -> TypeId {
        if alias.generics.is_empty() && alias.packs.is_empty() {
            return alias.body;
        }
        let mut bindings = unify::Bindings::default();
        let mut types = args.iter().filter_map(|arg| match arg {
            TypeArg::Type(ty) => Some(ty),
            TypeArg::Pack(_) => None,
        });
        let mut identity = true;
        let converted: Vec<(GenericId, TypeId)> = alias
            .generics
            .iter()
            .enumerate()
            .map(|(index, (id, _))| {
                let ty = match types.next() {
                    Some(ty) => self.convert(ty),
                    None => alias.defaults.get(index).copied().flatten().unwrap_or(ANY),
                };
                (*id, ty)
            })
            .collect();
        for (id, ty) in converted {
            if !matches!(self.store.get(ty), Type::Generic(generic, _) if *generic == id) {
                identity = false;
            }
            bindings.types.insert(id, ty);
        }
        let mut pack_args: Vec<Pack> = args
            .iter()
            .filter_map(|arg| match arg {
                TypeArg::Pack(pack) => Some(self.convert_pack(pack)),
                TypeArg::Type(_) => None,
            })
            .collect();
        let leftover: Vec<TypeId> = types.map(|ty| self.convert(ty)).collect();
        if pack_args.is_empty() && !alias.packs.is_empty() {
            pack_args.push(Pack::many(leftover));
        }
        for ((id, _), pack) in alias.packs.iter().zip(pack_args) {
            identity = false;
            bindings.packs.insert(*id, pack);
        }
        if identity && alias.packs.is_empty() {
            return alias.body;
        }
        self.substitute(alias.body, &bindings)
    }

    pub(crate) fn convert_pack(&mut self, pack: &'a TypePack) -> Pack {
        let head = pack.types.iter().map(|ty| self.convert(ty)).collect();
        let tail = match &pack.tail {
            Some(PackTail::Variadic(inner)) => Some(Tail::Variadic(self.convert(inner))),
            Some(PackTail::Generic(name)) => match self.types.lookup(&name.text) {
                Some(TypeBinding::Pack(id, text, decl)) => {
                    self.generic_reference(decl, name);
                    Some(Tail::Generic(id, text))
                }
                _ => Some(Tail::Variadic(ANY)),
            },
            None => None,
        };
        Pack { head, tail }
    }

    pub(crate) fn convert_function_signature(
        &mut self,
        generics: &'a [GenericDecl],
        packs: &'a [GenericDecl],
        params: &'a [FunctionTypeParam],
        vararg: Option<&'a TypeExpr>,
        vararg_pack: Option<&'a Name>,
        returns: &'a TypePack,
        method: bool,
        def: Option<Location>,
        doc: Option<Arc<str>>,
    ) -> TypeId {
        let saved = self.types.clone();
        let mut generic_ids = Vec::new();
        let scope_end = def
            .map(|def| def.span.end)
            .unwrap_or(0)
            .max(returns.span.end);
        for generic in generics {
            let id = self.fresh_generic();
            let ty = self.store.add(Type::Generic(id, generic.name.text.clone()));
            let decl = self.declare_generic(generic, ty, scope_end);
            self.types = self
                .types
                .push(generic.name.text.clone(), TypeBinding::Generic(ty, decl));
            generic_ids.push((id, generic.name.text.clone()));
        }
        let mut pack_ids = Vec::new();
        for pack in packs {
            let id = self.fresh_generic();
            let decl = self.declare_generic(pack, ANY, scope_end);
            self.types = self.types.push(
                pack.name.text.clone(),
                TypeBinding::Pack(id, pack.name.text.clone(), decl),
            );
            pack_ids.push((id, pack.name.text.clone()));
        }
        let converted_params: Vec<Param> = params
            .iter()
            .map(|param| Param {
                name: param.name.as_ref().map(|name| name.text.clone()),
                ty: self.convert(&param.value),
            })
            .collect();
        let method = method
            || converted_params
                .first()
                .is_some_and(|param| param.name.as_deref() == Some("self"));
        let vararg = vararg.map(|inner| self.convert(inner));
        let vararg_pack = vararg_pack.and_then(|name| match self.types.lookup(&name.text) {
            Some(TypeBinding::Pack(id, text, decl)) => {
                self.generic_reference(decl, name);
                Some((id, text))
            }
            _ => None,
        });
        let returns = self.convert_pack(returns);
        self.types = saved;
        self.store.function(FunctionType {
            generics: generic_ids,
            generic_packs: pack_ids,
            params: converted_params,
            vararg,
            vararg_pack,
            returns,
            method,
            body: None,
            magic: None,
            def,
            doc,
            annotated_returns: true,
        })
    }

    pub(crate) fn substitute(&mut self, ty: TypeId, bindings: &unify::Bindings) -> TypeId {
        if bindings.is_empty() {
            return ty;
        }
        match self.store.get(ty) {
            Type::Generic(id, _) => return bindings.types.get(id).copied().unwrap_or(ty),
            Type::Function(_) | Type::Table(_) | Type::Union(_) | Type::Intersection(_) => {}
            _ => return ty,
        }
        let mut memo = std::mem::take(&mut self.sub_memo);
        let mut mentions = std::mem::take(&mut self.sub_mentions);
        memo.clear();
        mentions.clear();
        let result = self.substitute_inner(ty, bindings, &mut memo, &mut mentions, 0);
        self.sub_memo = memo;
        self.sub_mentions = mentions;
        result
    }

    pub(crate) fn substitute_pack(&mut self, pack: &Pack, bindings: &unify::Bindings) -> Pack {
        if bindings.is_empty() {
            return pack.clone();
        }
        let mut memo = std::mem::take(&mut self.sub_memo);
        let mut mentions = std::mem::take(&mut self.sub_mentions);
        memo.clear();
        mentions.clear();
        let result = self.substitute_pack_inner(pack, bindings, &mut memo, &mut mentions, 0);
        self.sub_memo = memo;
        self.sub_mentions = mentions;
        result
    }

    fn substitute_pack_inner(
        &mut self,
        pack: &Pack,
        bindings: &unify::Bindings,
        memo: &mut FxHashMap<TypeId, TypeId>,
        mentions: &mut FxHashMap<TypeId, bool>,
        depth: u32,
    ) -> Pack {
        let mut head: Vec<TypeId> = pack
            .head
            .iter()
            .map(|ty| self.substitute_inner(*ty, bindings, memo, mentions, depth + 1))
            .collect();
        let tail = match &pack.tail {
            Some(Tail::Variadic(ty)) => Some(Tail::Variadic(self.substitute_inner(
                *ty,
                bindings,
                memo,
                mentions,
                depth + 1,
            ))),
            Some(Tail::Generic(id, name)) => match bindings.packs.get(id) {
                Some(bound) => {
                    head.extend(bound.head.iter().copied());
                    bound.tail.clone()
                }
                None => Some(Tail::Generic(*id, name.clone())),
            },
            None => None,
        };
        Pack { head, tail }
    }

    fn substitute_inner(
        &mut self,
        ty: TypeId,
        bindings: &unify::Bindings,
        memo: &mut FxHashMap<TypeId, TypeId>,
        mentions: &mut FxHashMap<TypeId, bool>,
        depth: u32,
    ) -> TypeId {
        if depth > 24 {
            return ty;
        }
        if let Some(done) = memo.get(&ty) {
            return *done;
        }
        match self.store.get(ty).clone() {
            Type::Generic(id, _) => bindings.types.get(&id).copied().unwrap_or(ty),
            Type::Function(function) => {
                if !self.mentions_generics(ty, bindings, mentions) {
                    return ty;
                }
                let slot = self.store.add(Type::Pending);
                memo.insert(ty, slot);
                let mut next = (*function).clone();
                let mut params: Vec<Param> = Vec::new();
                for param in &function.params {
                    params.push(Param {
                        name: param.name.clone(),
                        ty: self.substitute_inner(param.ty, bindings, memo, mentions, depth + 1),
                    });
                }
                next.vararg = function
                    .vararg
                    .map(|ty| self.substitute_inner(ty, bindings, memo, mentions, depth + 1));
                if let Some((id, _)) = &function.vararg_pack
                    && let Some(bound) = bindings.packs.get(id)
                {
                    for ty in &bound.head {
                        params.push(Param {
                            name: None,
                            ty: *ty,
                        });
                    }
                    next.vararg_pack = None;
                    match &bound.tail {
                        Some(Tail::Variadic(ty)) => next.vararg = Some(*ty),
                        Some(Tail::Generic(pack, name)) => {
                            next.vararg_pack = Some((*pack, name.clone()))
                        }
                        None => {}
                    }
                }
                next.params = params;
                next.returns = self.substitute_pack_inner(
                    &function.returns,
                    bindings,
                    memo,
                    mentions,
                    depth + 1,
                );
                next.generics
                    .retain(|(id, _)| !bindings.types.contains_key(id));
                next.generic_packs
                    .retain(|(id, _)| !bindings.packs.contains_key(id));
                self.store
                    .set(slot, Type::Function(std::sync::Arc::new(next)));
                slot
            }
            Type::Table(table) => {
                if !self.mentions_generics(ty, bindings, mentions) {
                    return ty;
                }
                let slot = self.store.add(Type::Pending);
                memo.insert(ty, slot);
                if let Some(name) = self.store.name_of(ty).map(str::to_owned) {
                    self.store.set_name(slot, name);
                }
                let mut next = (*table).clone();
                for prop in next.props.values_mut() {
                    prop.ty = self.substitute_inner(prop.ty, bindings, memo, mentions, depth + 1);
                }
                next.indexer = table.indexer.map(|(key, value)| {
                    (
                        self.substitute_inner(key, bindings, memo, mentions, depth + 1),
                        self.substitute_inner(value, bindings, memo, mentions, depth + 1),
                    )
                });
                self.store.set(slot, Type::Table(std::sync::Arc::new(next)));
                slot
            }
            Type::Union(types) => {
                let parts: Vec<TypeId> = types
                    .iter()
                    .map(|part| self.substitute_inner(*part, bindings, memo, mentions, depth + 1))
                    .collect();
                if parts.as_slice() == types.as_ref() {
                    return ty;
                }
                self.store.union(parts)
            }
            Type::Intersection(types) => {
                let parts: Vec<TypeId> = types
                    .iter()
                    .map(|part| self.substitute_inner(*part, bindings, memo, mentions, depth + 1))
                    .collect();
                if parts.as_slice() == types.as_ref() {
                    return ty;
                }
                self.store.intersection(parts)
            }
            _ => ty,
        }
    }

    fn mentions_generics(
        &self,
        ty: TypeId,
        bindings: &unify::Bindings,
        known: &mut FxHashMap<TypeId, bool>,
    ) -> bool {
        if let Some(answer) = known.get(&ty) {
            return *answer;
        }
        let mut visited: FxHashSet<TypeId> = FxHashSet::default();
        let mut stack = vec![ty];
        let mut found = false;
        while let Some(next) = stack.pop() {
            if !visited.insert(next) {
                continue;
            }
            match known.get(&next) {
                Some(true) => {
                    found = true;
                    break;
                }
                Some(false) => continue,
                None => {}
            }
            match self.store.get(next) {
                Type::Generic(id, _) if bindings.types.contains_key(id) => {
                    found = true;
                    break;
                }
                Type::Function(function) => {
                    let packs = function
                        .vararg_pack
                        .as_ref()
                        .is_some_and(|(id, _)| bindings.packs.contains_key(id))
                        || matches!(&function.returns.tail,
                            Some(Tail::Generic(id, _)) if bindings.packs.contains_key(id));
                    if packs {
                        found = true;
                        break;
                    }
                    stack.extend(function.params.iter().map(|param| param.ty));
                    stack.extend(function.vararg);
                    stack.extend(function.returns.head.iter().copied());
                    if let Some(Tail::Variadic(rest)) = &function.returns.tail {
                        stack.push(*rest);
                    }
                }
                Type::Table(table) => {
                    stack.extend(table.props.values().map(|prop| prop.ty));
                    if let Some((key, value)) = table.indexer {
                        stack.push(key);
                        stack.push(value);
                    }
                }
                Type::Union(types) | Type::Intersection(types) => {
                    stack.extend(types.iter().copied());
                }
                _ => {}
            }
        }
        if found {
            known.insert(ty, true);
        } else {
            for each in visited {
                known.insert(each, false);
            }
        }
        found
    }

    pub(crate) fn display(&self, ty: TypeId) -> String {
        crate::display::display(&self.store, &self.env, self.tree, ty)
    }
}
