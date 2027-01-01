use std::sync::Arc;

use super::*;
use crate::env::GlobalDef;

impl<'a> Checker<'a> {
    pub(crate) fn check_block(&mut self, block: &'a Block) {
        let saved = self.open_scope(block.span, None);
        self.check_block_inner(block);
        self.close_scope(saved);
    }

    pub(crate) fn check_block_inner(&mut self, block: &'a Block) {
        self.hoist_types(block);
        for stat in &block.stats {
            self.check_stat(stat);
        }
    }

    fn hoist_types(&mut self, block: &'a Block) {
        let aliases: Vec<&Stat> = block
            .stats
            .iter()
            .filter(|stat| {
                matches!(
                    stat.kind,
                    StatKind::TypeAlias { .. } | StatKind::TypeFunction { .. }
                )
            })
            .collect();
        if aliases.is_empty() {
            return;
        }
        let mut declared = Vec::new();
        for stat in &aliases {
            match &stat.kind {
                StatKind::TypeAlias {
                    name,
                    generics,
                    packs,
                    decl,
                    export,
                    ..
                } => {
                    let generic_ids: Vec<(GenericId, String)> = generics
                        .iter()
                        .map(|generic| (self.fresh_generic(), generic.name.text.clone()))
                        .collect();
                    let pack_ids: Vec<(GenericId, String)> = packs
                        .iter()
                        .map(|pack| (self.fresh_generic(), pack.name.text.clone()))
                        .collect();
                    let body = self.store.add(Type::Pending);
                    self.store.set_name(body, name.text.clone());
                    let defaults: Vec<Option<TypeId>> = generics
                        .iter()
                        .map(|generic| {
                            generic
                                .default
                                .as_ref()
                                .map(|_| self.store.add(Type::Pending))
                        })
                        .collect();
                    let alias = Rc::new(AliasDef {
                        generics: generic_ids,
                        packs: pack_ids,
                        defaults,
                        body,
                        def: Some(self.location(name.span)),
                        doc: self.doc_before(stat.span.start),
                    });
                    self.declare_type(*decl, name, alias.clone());
                    declared.push((*stat, alias, *export));
                }
                StatKind::TypeFunction { name, decl, .. } => {
                    if self.mode == Mode::Strict {
                        self.report(
                            name.span,
                            Severity::Error,
                            "unsupported",
                            format!(
                                "Type functions are not supported yet: '{}' would stand for any type",
                                name.text
                            ),
                        );
                    }
                    let alias = Rc::new(AliasDef {
                        generics: Vec::new(),
                        packs: Vec::new(),
                        defaults: Vec::new(),
                        body: ANY,
                        def: Some(self.location(name.span)),
                        doc: self.doc_before(stat.span.start),
                    });
                    self.declare_type(*decl, name, alias);
                }
                _ => {}
            }
        }
        for (stat, alias, export) in declared {
            self.pending_alias_stats.insert(alias.body, stat);
            self.pending_aliases
                .insert(stat.span.start, (alias, export));
        }
    }

    fn define_alias(&mut self, stat: &'a Stat) {
        let Some((alias, export)) = self.pending_aliases.remove(&stat.span.start) else {
            return;
        };
        let StatKind::TypeAlias {
            name,
            value,
            generics,
            packs,
            opaque,
            ..
        } = &stat.kind
        else {
            return;
        };
        let saved = self.types.clone();
        for ((id, text), written) in alias.generics.iter().zip(generics) {
            let ty = self.store.add(Type::Generic(*id, text.clone()));
            let decl = self.declare_generic(written, ty, stat.span.end);
            self.types = self
                .types
                .push(text.clone(), TypeBinding::Generic(ty, decl));
        }
        for ((id, text), written) in alias.packs.iter().zip(packs) {
            let decl = self.declare_generic(written, ANY, stat.span.end);
            self.types = self
                .types
                .push(text.clone(), TypeBinding::Pack(*id, text.clone(), decl));
        }
        for (slot, generic) in alias.defaults.iter().zip(generics) {
            if let (Some(slot), Some(default)) = (slot, &generic.default) {
                let converted = self.convert(default);
                let content = self.store.get(converted).clone();
                self.store.set(*slot, content);
            }
        }
        let resolved = self.convert(value);
        self.types = saved;
        if resolved != alias.body
            && matches!(self.store.get(resolved), Type::Pending)
            && let Some(later) = self.pending_alias_stats.get(&resolved).copied()
        {
            self.define_alias(later);
        }
        let content = if resolved == alias.body {
            Type::Any
        } else if *opaque {
            Type::Opaque(std::sync::Arc::new(OpaqueType {
                name: name.text.clone(),
                def: self.location(name.span),
                underlying: resolved,
            }))
        } else {
            self.store.get(resolved).clone()
        };
        self.store.set(alias.body, content);
        if let Some(table) = self.store.table_mut(alias.body)
            && table.def.is_none()
        {
            table.def = Some(Location {
                doc: self.doc,
                span: name.span,
            });
        }
        if export {
            self.exported_types
                .insert(name.text.clone(), (*alias).clone());
        }
        if self.defining && self.scope_record == 0 {
            let env = self.env.to_mut();
            env.aliases.insert(name.text.clone(), (*alias).clone());
        }
    }

    fn declare_type(&mut self, decl: DeclId, name: &Name, alias: Rc<AliasDef>) {
        if let Some(info) = self.decls.get_mut(decl.0 as usize) {
            info.name = name.text.clone();
            info.span = name.span;
            info.kind = DeclKind::TypeAlias;
            info.ty = alias.body;
            info.doc = alias.doc.clone();
            info.scope_end = self.scopes[self.scope_record].span.end;
        }
        self.types = self
            .types
            .push(name.text.clone(), TypeBinding::Alias(alias));
        self.names.push(NameRef {
            span: name.span,
            resolved: Resolved::Type(decl),
            ty: ANY,
            write: true,
        });
    }

    pub(crate) fn fresh_generic(&mut self) -> GenericId {
        let id = GenericId(self.next_generic);
        self.next_generic += 1;
        id
    }

    fn check_stat(&mut self, stat: &'a Stat) {
        match &stat.kind {
            StatKind::Local { bindings, values } => self.check_local(stat, bindings, values),
            StatKind::LocalFunction { binding, body, .. } => {
                let doc = self.doc_before(stat.span.start);
                let placeholder = ANY;
                let decl = self.declare(
                    binding,
                    DeclKind::LocalFunction,
                    placeholder,
                    binding.name.span.end,
                );
                let function = self.function_type(body, None, doc.clone(), None);
                self.decls[decl.0 as usize].ty = function;
                self.decls[decl.0 as usize].doc = doc;
            }
            StatKind::Function {
                path,
                method,
                target,
                body,
                ..
            } => self.check_function_statement(stat, path, method.as_ref(), target, body),
            StatKind::Assign { targets, values } => self.check_assign(targets, values),
            StatKind::CompoundAssign { target, value, op } => {
                let target_ty = self.infer_assign_target(target);
                let value_ty = self.infer(value, Some(target_ty));
                let _ = self.binary_result(*op, target_ty, value_ty, value.span);
            }
            StatKind::Call(expr) => {
                let pack = self.infer_pack(expr);
                if self.mode == Mode::Strict
                    && let Some(first) = pack.head.first()
                    && self.is_result(*first)
                {
                    self.report(
                        expr.span,
                        Severity::Warning,
                        "unused-result",
                        "This call's Result is dropped: handle its failure, or say why not with `local _ =`"
                            .to_owned(),
                    );
                }
                self.statement_refinement(expr);
            }
            StatKind::Do(block) => self.check_block(block),
            StatKind::While { condition, body } => {
                self.infer(condition, None);
                let entry = self.enter_loop();
                let saved = self.open_scope(body.span, None);
                self.apply_refinements(condition, true);
                self.check_block_inner(body);
                self.close_scope(saved);
                let exit = self.loop_exit(&entry, body, condition, false);
                self.refine_all(&exit);
            }
            StatKind::Repeat { body, condition } => {
                let entry = self.enter_loop();
                let saved = self.open_scope(Span::new(body.span.start, stat.span.end), None);
                self.check_block_inner(body);
                self.infer(condition, None);
                let exit = self.loop_exit(&entry, body, condition, true);
                self.close_scope(saved);
                self.refine_all(&exit);
            }
            StatKind::If { clauses, otherwise } => self.check_if(clauses, otherwise.as_ref()),
            StatKind::NumericFor {
                binding,
                start,
                end,
                step,
                body,
            } => {
                self.infer(start, Some(NUMBER));
                self.infer(end, Some(NUMBER));
                if let Some(step) = step {
                    self.infer(step, Some(NUMBER));
                }
                let saved =
                    self.open_scope(Span::new(binding.name.span.start, body.span.end), None);
                let ty = match &binding.annotation {
                    Some(annotation) => self.convert(annotation),
                    None => NUMBER,
                };
                self.declare(binding, DeclKind::LoopVariable, ty, body.span.start);
                self.check_block_inner(body);
                self.close_scope(saved);
            }
            StatKind::GenericFor {
                bindings,
                values,
                body,
            } => self.check_generic_for(bindings, values, body),
            StatKind::Return(values) => {
                let expected = self.annotated_returns();
                let context = expected.clone().or_else(|| self.expected_returns());
                let pack = self.infer_list(values, context.as_ref());
                if let (Some(expected), true) = (&expected, self.mode == Mode::Strict) {
                    for (index, value) in values.iter().enumerate() {
                        if let Some(want) = expected.head.get(index) {
                            let got = pack.at(index, &mut self.store);
                            self.expect_assignable(got, *want, value.span);
                        }
                    }
                }
                let mut pack = pack;
                if expected.is_none() {
                    for (index, value) in values.iter().enumerate() {
                        if is_literal(value)
                            && let Some(slot) = pack.head.get_mut(index)
                        {
                            *slot = self.store.widen(*slot);
                        }
                    }
                }
                self.record_return(pack);
            }
            StatKind::Break | StatKind::Continue | StatKind::Error => {}
            StatKind::TypeAlias { .. } => self.define_alias(stat),
            StatKind::TypeFunction { .. } => {}
            StatKind::DeclareGlobal { name, value } => {
                let doc = self.doc_before(stat.span.start);
                let ty = self.convert(value);
                self.define_global(name, ty, doc);
            }
            StatKind::DeclareFunction {
                name,
                generics,
                packs,
                params,
                vararg,
                vararg_pack,
                returns,
            } => {
                let doc = self.doc_before(stat.span.start);
                let ty = self.convert_function_signature(
                    generics,
                    packs,
                    params,
                    vararg.as_deref(),
                    vararg_pack.as_ref(),
                    returns,
                    false,
                    Some(self.location(name.span)),
                    doc.clone(),
                );
                self.define_global(name, ty, doc);
            }
            StatKind::DeclareClass {
                name,
                superclass,
                members,
                indexer,
            } => self.define_class(stat, name, superclass.as_ref(), members, indexer.as_ref()),
        }
    }

    fn check_local(&mut self, stat: &'a Stat, bindings: &'a [Binding], values: &'a [Expr]) {
        let doc = self.doc_before(stat.span.start);
        let annotations: Vec<Option<TypeId>> = bindings
            .iter()
            .map(|binding| {
                binding
                    .annotation
                    .as_ref()
                    .map(|annotation| self.convert(annotation))
            })
            .collect();
        let expected = Pack::many(
            annotations
                .iter()
                .map(|annotation| annotation.unwrap_or(UNKNOWN))
                .collect(),
        );
        let has_expectations = annotations.iter().any(Option::is_some);
        let pack = self.infer_list(values, has_expectations.then_some(&expected));
        let visible_from = stat.span.end;
        for (index, binding) in bindings.iter().enumerate() {
            let value = pack.at(index, &mut self.store);
            let ty = match annotations[index] {
                Some(annotation) => {
                    if self.mode == Mode::Strict
                        && index < values.len().max(1)
                        && !values.is_empty()
                    {
                        let span = values
                            .get(index)
                            .map(|value| value.span)
                            .unwrap_or(stat.span);
                        self.expect_assignable(value, annotation, span);
                    }
                    annotation
                }
                None if values.is_empty() => NIL,
                None => match values.get(index) {
                    Some(expr) if is_literal(expr) => self.local_type_of(value),
                    _ => value,
                },
            };
            if self.store.table_ref(ty).is_some() && self.store.is_local(ty) {
                self.table_names
                    .entry(ty)
                    .or_insert_with(|| binding.name.text.clone());
            }
            let decl = self.declare(binding, DeclKind::Local, ty, visible_from);
            self.decls[decl.0 as usize].doc = doc.clone();
            self.decls[decl.0 as usize].annotated = annotations[index].is_some();
            if let Some(value) = values.get(index) {
                self.remember_module_types(decl, value);
            }
        }
    }

    pub(crate) fn local_type_of(&mut self, value: TypeId) -> TypeId {
        self.store.widen(value)
    }

    fn check_function_statement(
        &mut self,
        stat: &'a Stat,
        path: &'a [Name],
        method: Option<&'a Name>,
        target: &'a Expr,
        body: &'a FunctionBody,
    ) {
        let doc = self.doc_before(stat.span.start);
        if path.len() == 1 && method.is_none() {
            let name = &path[0];
            let function = self.function_type(body, None, doc.clone(), None);
            self.expr_types[target.id.0 as usize] = function;
            match self.scope.lookup(&name.text) {
                Some((decl, _)) => {
                    self.reference(decl, name.span, function, true);
                    let info = &mut self.decls[decl.0 as usize];
                    info.reassigned = true;
                    if matches!(
                        self.store.get(info.ty),
                        Type::Nil | Type::Any | Type::Unknown
                    ) {
                        info.ty = function;
                    }
                }
                None => {
                    self.assigned_globals
                        .insert(name.text.clone(), (function, name.span));
                    self.names.push(NameRef {
                        span: name.span,
                        resolved: Resolved::Global(name.text.clone()),
                        ty: function,
                        write: true,
                    });
                }
            }
            return;
        }
        let (object_expr, field) = match method {
            Some(method) => (target, method),
            None => match &target.kind {
                ExprKind::Member { object, name } => (&**object, name),
                _ => return,
            },
        };
        let object = self.infer(object_expr, None);
        let self_type = method.map(|_| self.self_type_for(object));
        let function = self.function_type(body, self_type, doc.clone(), None);
        if method.is_none() {
            self.expr_types[target.id.0 as usize] = function;
        }
        let from = self.members.len();
        self.assign_field(object, field, function, doc, method.is_some());
        self.tag_members(from, object_expr.span);
    }

    pub(crate) fn assign_field(
        &mut self,
        object: TypeId,
        field: &Name,
        value: TypeId,
        doc: Option<Arc<str>>,
        method_call: bool,
    ) {
        if field.is_missing() {
            return;
        }
        let location = self.location(field.span);
        let existing = self.lookup_member(object, &field.text);
        let local = self.store.is_local(object);
        let mut def = Some(location);
        let mut ty = value;
        if let Some(found) = &existing {
            def = found.def.or(def);
            if !matches!(
                self.store.get(found.ty),
                Type::Nil | Type::Any | Type::Unknown | Type::Error
            ) {
                ty = found.ty;
            }
        }
        let mut widen_prop: Option<(TypeId, TypeId)> = None;
        let mut cannot_extend = false;
        let widened = self.store.widen(value);
        if local && let Some(table) = self.store.table_mut(object) {
            let unsealed = table.unsealed;
            match table.props.get_mut(&field.text) {
                Some(prop) => {
                    if prop.def.is_none() && value != NIL {
                        prop.def = Some(location);
                    }
                    if prop.doc.is_none() {
                        prop.doc = doc.clone();
                    }
                    if unsealed && prop.ty != value {
                        let current = prop.ty;
                        widen_prop = Some((current, value));
                    }
                }
                None if table.unsealed => {
                    let mut prop = Prop::new(widened, Some(location));
                    prop.doc = doc.clone();
                    table.props.insert(field.text.clone(), prop);
                }
                None if table.indexer.is_none() => cannot_extend = true,
                None => {}
            }
        }
        if cannot_extend && self.mode == Mode::Strict {
            let message = format!(
                "Cannot add '{}' to '{}': its type is fixed",
                field.text,
                self.display(object)
            );
            self.report(field.span, Severity::Error, "cannot-extend", message);
        }
        if let Some((current, value)) = widen_prop {
            let loose = matches!(
                self.store.get(value),
                Type::Any | Type::Error | Type::Unknown
            );
            let merged = if loose {
                (current == NIL).then_some(ANY)
            } else {
                let widened = self.store.widen(value);
                Some(self.store.union(vec![current, widened]))
            };
            if let Some(merged) = merged {
                if let Some(table) = self.store.table_mut(object)
                    && let Some(prop) = table.props.get_mut(&field.text)
                {
                    prop.ty = merged;
                }
                ty = merged;
            }
        }
        self.members.push(MemberRef {
            span: field.span,
            object_span: Span::default(),
            name: field.text.clone(),
            object,
            owner: existing
                .as_ref()
                .map(|found| found.owner.clone())
                .unwrap_or(MemberOwner::Table(object)),
            ty,
            def,
            method_call,
            write: true,
        });
    }

    fn self_type_for(&mut self, object: TypeId) -> TypeId {
        if !self.store.is_local(object) {
            return object;
        }
        let Some(table) = self.store.table_ref(object) else {
            return object;
        };
        if let Some(instance) = table.instance {
            return instance;
        }
        let def = table.def;
        let instance = self.store.table(TableType {
            metatable: Some(object),
            unsealed: true,
            def,
            ..TableType::default()
        });
        self.name_class(object, instance);
        if let Some(table) = self.store.table_mut(object) {
            table.instance = Some(instance);
        }
        instance
    }

    fn check_assign(&mut self, targets: &'a [Expr], values: &'a [Expr]) {
        let objects: Vec<Option<TypeId>> = targets
            .iter()
            .map(|target| match &target.kind {
                ExprKind::Member { object, .. } => Some(self.infer(object, None)),
                _ => None,
            })
            .collect();
        let expected: Vec<TypeId> = targets
            .iter()
            .zip(&objects)
            .map(|(target, object)| self.assign_target_expectation(target, *object))
            .collect();
        let pack = self.infer_list(values, Some(&Pack::many(expected.clone())));
        for (index, (target, object)) in targets.iter().zip(objects).enumerate() {
            let value = pack.at(index, &mut self.store);
            self.assign_to(target, value, values.get(index), object);
        }
    }

    fn assign_target_expectation(&mut self, target: &Expr, object: Option<TypeId>) -> TypeId {
        match &target.kind {
            ExprKind::Name(name) => match self.scope.lookup(&name.text) {
                Some((decl, _)) => {
                    let ty = self.decls[decl.0 as usize].ty;
                    if matches!(self.store.get(ty), Type::Nil) {
                        UNKNOWN
                    } else {
                        ty
                    }
                }
                None => UNKNOWN,
            },
            ExprKind::Member { name, .. } => {
                let Some(object) = object else {
                    return UNKNOWN;
                };
                match self.lookup_member(object, &name.text) {
                    Some(found)
                        if !matches!(
                            self.store.get(found.ty),
                            Type::Nil | Type::Any | Type::Error | Type::Pending | Type::Unknown
                        ) =>
                    {
                        found.ty
                    }
                    _ => UNKNOWN,
                }
            }
            _ => UNKNOWN,
        }
    }

    fn assign_to(
        &mut self,
        target: &'a Expr,
        value: TypeId,
        value_expr: Option<&'a Expr>,
        object: Option<TypeId>,
    ) {
        match &target.kind {
            ExprKind::Name(name) => {
                match self.scope.lookup(&name.text) {
                    Some((decl, _)) => {
                        let widened = self.store.widen(value);
                        let info = &self.decls[decl.0 as usize];
                        let current = info.ty;
                        let annotated = info.annotated;
                        let loose = !annotated
                            || matches!(self.store.get(current), Type::Nil | Type::Unknown);
                        if loose {
                            let without = self.store.without_nil(current, false);
                            let merged = if without == NEVER {
                                widened
                            } else {
                                self.store.union(vec![without, widened])
                            };
                            self.decls[decl.0 as usize].ty = merged;
                        } else if self.mode == Mode::Strict
                            && let Some(value_expr) = value_expr
                        {
                            self.expect_assignable(value, current, value_expr.span);
                        }
                        self.decls[decl.0 as usize].reassigned = true;
                        self.writes.push((decl, String::new()));
                        self.refine_path(decl, "", None);
                        let now = if loose {
                            self.decls[decl.0 as usize].ty
                        } else {
                            current
                        };
                        self.reference(decl, name.span, now, true);
                        if loose && self.scope.refined(decl).is_some() {
                            self.scope = self.scope.push(name.text.clone(), decl, None);
                        }
                        if value != NIL && !loose {
                            self.refine_decl(
                                decl,
                                if self.is_subtype_cheap(value, current) {
                                    value
                                } else {
                                    current
                                },
                            );
                        }
                    }
                    None => {
                        let widened = self.store.widen(value);
                        let ty = match self.assigned_globals.get(&name.text) {
                            Some((existing, _)) if *existing != widened => {
                                self.store.union(vec![*existing, widened])
                            }
                            _ => widened,
                        };
                        let span = self
                            .assigned_globals
                            .get(&name.text)
                            .map(|(_, span)| *span)
                            .unwrap_or(name.span);
                        self.assigned_globals.insert(name.text.clone(), (ty, span));
                        if self.env.globals.get(&name.text).is_some_and(|global| {
                            matches!(
                                self.store.get(global.ty),
                                Type::Function(_) | Type::Table(_) | Type::Class(_)
                            )
                        }) {
                            self.report(
                                name.span,
                                Severity::Warning,
                                "global-overwrite",
                                format!("Assigning to the builtin global '{}' replaces it for this script", name.text),
                            );
                        }
                        self.names.push(NameRef {
                            span: name.span,
                            resolved: Resolved::Global(name.text.clone()),
                            ty,
                            write: true,
                        });
                    }
                }
                self.expr_types[target.id.0 as usize] = value;
            }
            ExprKind::Member {
                object: object_expr,
                name,
            } => {
                let object_ty = match object {
                    Some(ty) => ty,
                    None => self.infer(object_expr, None),
                };
                let object = object_expr;
                let from = self.members.len();
                self.assign_member(object_ty, name, value, target);
                self.tag_members(from, object.span);
                if !name.is_missing() {
                    if let ExprKind::Name(root) = &object.kind {
                        if let Some((decl, _)) = self.scope.lookup(&root.text) {
                            self.writes.push((decl, name.text.clone()));
                            let set_refined = value != NIL
                                && !matches!(self.store.get(value), Type::Any | Type::Error);
                            if self.scope.has_path_for(decl) || !set_refined {
                                self.refine_path(decl, &name.text, None);
                            }
                            if set_refined {
                                let widened = self.store.widen(value);
                                self.refine_path(decl, &name.text, Some(widened));
                            }
                        }
                    } else if let Some((decl, path)) = self.path_of(target) {
                        self.refine_path(decl, &path, None);
                        if value != NIL && !matches!(self.store.get(value), Type::Any | Type::Error)
                        {
                            let widened = self.store.widen(value);
                            self.refine_path(decl, &path, Some(widened));
                        }
                        self.writes.push((decl, path));
                    }
                }
            }
            ExprKind::Index { object, key } => {
                let object_ty = self.infer(object, None);
                let key_ty = self.infer(key, None);
                if self
                    .store
                    .table_ref(object_ty)
                    .is_some_and(|table| table.frozen)
                    && !self.defining
                {
                    self.report(
                        target.span,
                        Severity::Warning,
                        "read-only",
                        "This table was frozen (table.freeze); its keys cannot be written".into(),
                    );
                }
                if let ExprKind::String(text) = &key.kind {
                    let name = Name {
                        text: text.clone(),
                        span: key.span,
                    };
                    self.assign_field(object_ty, &name, value, None, false);
                } else if self.store.is_local(object_ty)
                    && let Some(table) = self.store.table_mut(object_ty)
                    && table.unsealed
                    && table.props.is_empty()
                {
                    let key = if matches!(key_ty, NUMBER) {
                        NUMBER
                    } else {
                        key_ty
                    };
                    match table.indexer {
                        Some((_, existing)) if existing == value => {}
                        Some(_) => {}
                        None => table.indexer = Some((key, value)),
                    }
                }
                self.expr_types[target.id.0 as usize] = value;
            }
            _ => {
                self.infer(target, None);
            }
        }
    }

    fn assign_member(&mut self, object: TypeId, name: &'a Name, value: TypeId, target: &'a Expr) {
        self.expr_types[target.id.0 as usize] = value;
        if name.is_missing() {
            return;
        }
        if let Some(found) = self.lookup_member(object, &name.text) {
            self.check_optional_access(object, name);
            if found.read_only && !self.defining {
                self.report(
                    name.span,
                    Severity::Warning,
                    "read-only",
                    format!("'{}' is read-only", name.text),
                );
            }
            let sealed = match found.owner {
                MemberOwner::Table(table) => self
                    .store
                    .table_ref(table)
                    .is_some_and(|table| !table.unsealed),
                _ => true,
            };
            if self.mode == Mode::Strict && sealed {
                self.expect_assignable(value, found.ty, name.span);
            }
            if matches!(found.owner, MemberOwner::Table(_)) {
                self.assign_field(object, name, value, None, false);
                return;
            }
            self.members.push(MemberRef {
                span: name.span,
                object_span: Span::default(),
                name: name.text.clone(),
                object,
                owner: found.owner,
                ty: found.ty,
                def: found.def,
                method_call: false,
                write: true,
            });
            return;
        }
        if self.store.table_ref(object).is_some() {
            self.assign_field(object, name, value, None, false);
            return;
        }
        self.report_missing_member(object, name, true);
        self.members.push(MemberRef {
            span: name.span,
            object_span: Span::default(),
            name: name.text.clone(),
            object,
            owner: MemberOwner::Unknown,
            ty: ANY,
            def: None,
            method_call: false,
            write: true,
        });
    }

    fn check_if(&mut self, clauses: &'a [(Expr, Block)], otherwise: Option<&'a Block>) {
        let mut falsified: Vec<&'a Expr> = Vec::new();
        let mut exits_all = true;
        for (condition, body) in clauses {
            let saved_outer = self.scope.clone();
            for earlier in &falsified {
                self.apply_refinements(earlier, false);
            }
            self.infer(condition, None);
            let saved = self.open_scope(body.span, None);
            self.apply_refinements(condition, true);
            self.check_block_inner(body);
            self.close_scope(saved);
            self.scope = saved_outer;
            exits_all &= block_exits(body);
            falsified.push(condition);
        }
        if let Some(block) = otherwise {
            let saved_outer = self.scope.clone();
            for earlier in &falsified {
                self.apply_refinements(earlier, false);
            }
            self.check_block(block);
            self.scope = saved_outer;
        }
        if otherwise.is_none() && exits_all {
            for condition in falsified {
                self.apply_refinements(condition, false);
            }
        }
    }

    fn check_generic_for(&mut self, bindings: &'a [Binding], values: &'a [Expr], body: &'a Block) {
        let iterated = self.iteration_types(values);
        let start = bindings
            .first()
            .map(|binding| binding.name.span.start)
            .unwrap_or(body.span.start);
        let saved = self.open_scope(Span::new(start, body.span.end), None);
        for (index, binding) in bindings.iter().enumerate() {
            let ty = match &binding.annotation {
                Some(annotation) => self.convert(annotation),
                None => iterated.get(index).copied().unwrap_or(ANY),
            };
            self.declare(binding, DeclKind::LoopVariable, ty, body.span.start);
        }
        self.check_block_inner(body);
        self.close_scope(saved);
    }

    fn iteration_types(&mut self, values: &'a [Expr]) -> Vec<TypeId> {
        let Some(first) = values.first() else {
            return Vec::new();
        };
        if values.len() == 1
            && let ExprKind::Call {
                callee,
                args,
                method: None,
                ..
            } = &first.kind
            && let ExprKind::Name(name) = &callee.kind
            && matches!(name.text.as_str(), "pairs" | "ipairs")
            && self.scope.lookup(&name.text).is_none()
        {
            self.infer_pack(first);
            let Some(arg) = args.first() else {
                return Vec::new();
            };
            let table = self.expr_types[arg.id.0 as usize];
            let (key, value) = self.iterate(table);
            return if name.text == "ipairs" {
                vec![NUMBER, value]
            } else {
                vec![key, value]
            };
        }
        let pack = self.infer_list(values, None);
        let iterator = pack.first();
        match self.store.get(iterator).clone() {
            Type::Function(function) => {
                let returns = self.function_returns(iterator, &function);
                let mut out = Vec::new();
                for index in 0..returns.head.len().max(2) {
                    let ty = returns.at(index, &mut self.store);
                    let ty = if index == 0 {
                        self.store.without_nil(ty, false)
                    } else {
                        ty
                    };
                    out.push(ty);
                }
                out
            }
            Type::Table(_) | Type::Union(_) | Type::Intersection(_) => {
                let (key, value) = self.iterate(iterator);
                vec![key, value]
            }
            _ => vec![ANY, ANY],
        }
    }

    pub(crate) fn iterate(&mut self, table: TypeId) -> (TypeId, TypeId) {
        match self.store.get(table).clone() {
            Type::Table(table) => {
                if let Some((key, value)) = table.indexer {
                    return (key, value);
                }
                if table.props.is_empty() {
                    return (ANY, ANY);
                }
                let values: Vec<TypeId> = table.props.values().map(|prop| prop.ty).collect();
                let value = self.store.union(values);
                (STRING, value)
            }
            Type::Class(class) => match self.env.class(class).indexer {
                Some((key, value)) => (key, value),
                None => (ANY, ANY),
            },
            Type::Union(types) => {
                let mut kept: Vec<TypeId> = types.iter().copied().filter(|ty| *ty != NIL).collect();
                let empty = |store: &crate::types::TypeStore, ty: TypeId| {
                    matches!(store.get(ty), Type::Table(table)
                        if table.props.is_empty() && table.indexer.is_none())
                };
                if kept.iter().any(|ty| !empty(&self.store, *ty)) {
                    kept.retain(|ty| !empty(&self.store, *ty));
                }
                let parts: Vec<(TypeId, TypeId)> =
                    kept.into_iter().map(|ty| self.iterate(ty)).collect();
                let keys = parts.iter().map(|part| part.0).collect();
                let values = parts.iter().map(|part| part.1).collect();
                (self.store.union(keys), self.store.union(values))
            }
            _ => (ANY, ANY),
        }
    }

    fn statement_refinement(&mut self, expr: &'a Expr) {
        if let ExprKind::Call {
            callee,
            args,
            method: None,
            ..
        } = &expr.kind
            && let ExprKind::Name(name) = &callee.kind
            && name.text == "assert"
            && self.scope.lookup("assert").is_none()
            && let Some(condition) = args.first()
        {
            self.apply_refinements(condition, true);
        }
    }

    fn remember_module_types(&mut self, decl: DeclId, value: &'a Expr) {
        if let Some(types) = self.required_exports.remove(&value.id) {
            self.module_types.insert(decl, types);
        } else if let ExprKind::Call { callee, .. } = &value.kind
            && matches!(&callee.kind, ExprKind::Name(name) if name.text == "require")
        {
            self.unread_modules.insert(decl);
        }
    }

    fn define_global(&mut self, name: &Name, ty: TypeId, doc: Option<Arc<str>>) {
        if !self.defining {
            return;
        }
        if ty == ANY && self.env.globals.contains_key(&name.text) {
            return;
        }
        let def = Some(self.location(name.span));
        let deprecated = doc
            .as_deref()
            .is_some_and(|doc| doc.contains("@deprecated"));
        self.env.to_mut().globals.insert(
            name.text.clone(),
            GlobalDef {
                ty,
                def,
                doc,
                deprecated,
            },
        );
    }
}

impl Checker<'_> {
    pub(crate) fn name_class(&mut self, metatable: TypeId, instance: TypeId) {
        if let Some(name) = self.table_names.get(&metatable).cloned() {
            self.store.set_name(metatable, name.clone());
            self.store.set_name(instance, name);
        }
    }
}

pub(crate) fn is_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::String(_) | ExprKind::True | ExprKind::False => true,
        ExprKind::Paren(inner) => is_literal(inner),
        ExprKind::Binary {
            op: BinaryOp::And | BinaryOp::Or,
            left,
            right,
        } => {
            is_literal(right)
                || (is_literal(left)
                    && matches!(
                        expr.kind,
                        ExprKind::Binary {
                            op: BinaryOp::Or,
                            ..
                        }
                    ))
        }
        ExprKind::IfElse {
            then,
            elseifs,
            otherwise,
            ..
        } => {
            is_literal(then)
                || is_literal(otherwise)
                || elseifs.iter().any(|(_, value)| is_literal(value))
        }
        _ => false,
    }
}

pub(crate) fn block_exits(block: &Block) -> bool {
    let Some(last) = block.stats.last() else {
        return false;
    };
    match &last.kind {
        StatKind::Return(_) | StatKind::Break | StatKind::Continue => true,
        StatKind::Call(call) => matches!(
            &call.kind,
            ExprKind::Call { callee, method: None, .. }
                if matches!(&callee.kind, ExprKind::Name(name) if name.text == "error")
        ),
        StatKind::If {
            clauses,
            otherwise: Some(otherwise),
        } => clauses.iter().all(|(_, body)| block_exits(body)) && block_exits(otherwise),
        StatKind::Do(inner) => block_exits(inner),
        _ => false,
    }
}
