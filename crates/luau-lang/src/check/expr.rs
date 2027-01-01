use std::sync::Arc;

use super::*;
use crate::check::members::Found;

impl<'a> Checker<'a> {
    pub(crate) fn infer(&mut self, expr: &'a Expr, expected: Option<TypeId>) -> TypeId {
        let literal =
            expected.is_some() && matches!(expr.kind, ExprKind::Table(_) | ExprKind::Function(_));
        let errors = self.error_count();
        let ty = match &expr.kind {
            ExprKind::Call { .. } => self.infer_call_expecting(expr, expected).first(),
            ExprKind::Vararg => self.vararg_type().unwrap_or(ANY),
            _ => self.infer_single(expr, expected),
        };
        if literal && self.error_count() > errors {
            self.elaborated.insert(expr.span);
        }
        if let Some(slot) = self.expr_types.get_mut(expr.id.0 as usize) {
            *slot = ty;
        }
        ty
    }

    pub(crate) fn infer_pack(&mut self, expr: &'a Expr) -> Pack {
        let pack = match &expr.kind {
            ExprKind::Call { .. } => self.infer_call(expr),
            ExprKind::Vararg => Pack {
                head: Vec::new(),
                tail: Some(Tail::Variadic(self.vararg_type().unwrap_or(ANY))),
            },
            _ => Pack::one(self.infer_single(expr, None)),
        };
        if let Some(slot) = self.expr_types.get_mut(expr.id.0 as usize) {
            *slot = pack.first();
        }
        pack
    }

    pub(crate) fn infer_list(&mut self, values: &'a [Expr], expected: Option<&Pack>) -> Pack {
        let mut head = Vec::new();
        for (index, value) in values.iter().enumerate() {
            let want = expected.and_then(|pack| pack.head.get(index).copied());
            if index + 1 == values.len()
                && matches!(value.kind, ExprKind::Call { .. } | ExprKind::Vararg)
            {
                let pack = if matches!(value.kind, ExprKind::Call { .. }) {
                    let pack = self.infer_call_expecting(value, want);
                    if let Some(slot) = self.expr_types.get_mut(value.id.0 as usize) {
                        *slot = pack.first();
                    }
                    pack
                } else {
                    self.infer_pack(value)
                };
                head.extend(pack.head);
                return Pack {
                    head,
                    tail: pack.tail,
                };
            }
            head.push(self.infer(value, want));
        }
        Pack::many(head)
    }

    fn infer_single(&mut self, expr: &'a Expr, expected: Option<TypeId>) -> TypeId {
        match &expr.kind {
            ExprKind::Nil => NIL,
            ExprKind::True => TRUE,
            ExprKind::False => FALSE,
            ExprKind::Number(_) => NUMBER,
            ExprKind::Integer(_) => INTEGER,
            ExprKind::String(text) => self.store.string_literal(text),
            ExprKind::Interpolated { exprs, .. } => {
                for inner in exprs {
                    self.infer(inner, None);
                }
                STRING
            }
            ExprKind::Vararg => self.vararg_type().unwrap_or(ANY),
            ExprKind::Name(name) => self.infer_name(name),
            ExprKind::Member { object, name } => {
                let object_ty = self.infer(object, None);
                let from = self.members.len();
                let ty = self.read_member(object_ty, name, false);
                self.tag_members(from, object.span);
                if let Some(refined) = self.path_refined_member(object, name) {
                    return refined;
                }
                ty
            }
            ExprKind::Index { object, key } => {
                let object_ty = self.infer(object, None);
                let key_ty = self.infer(key, None);
                let from = self.members.len();
                let ty = self.index(object_ty, key, key_ty);
                self.tag_members(from, object.span);
                ty
            }
            ExprKind::Call { .. } => self.infer_call(expr).first(),
            ExprKind::Function(body) => {
                let expected_function = expected.and_then(|ty| self.callable_signature(ty));
                self.function_type(body, None, None, expected_function)
            }
            ExprKind::Table(fields) => self.infer_table(expr, fields, expected),
            ExprKind::Try(inner) => self.infer_try(expr, inner),
            ExprKind::Instantiate { expr: inner, args } => {
                let function = self.infer(inner, None);
                self.instantiate_function(function, args, expr.span)
            }
            ExprKind::Unary { op, operand } => {
                let ty = self.infer(operand, None);
                match op {
                    UnaryOp::Not => BOOLEAN,
                    UnaryOp::Length => NUMBER,
                    UnaryOp::Negate => match self.store.get(ty) {
                        Type::Class(_) | Type::Vector => ty,
                        Type::Any | Type::Error | Type::Unknown => ANY,
                        _ => NUMBER,
                    },
                }
            }
            ExprKind::Binary { op, left, right } => self.infer_binary(*op, left, right, expected),
            ExprKind::Paren(inner) => self.infer(inner, expected),
            ExprKind::Assertion {
                expr: inner,
                annotation,
            } => {
                let target = self.convert(annotation);
                let value = self.infer(inner, Some(target));
                if self.mode == Mode::Strict
                    && !self.defining
                    && !self.loosely_assignable(value, target)
                    && !self.loosely_assignable(target, value)
                {
                    let message = format!(
                        "Cannot assert '{}' to '{}': neither fits the other",
                        self.display(value),
                        self.display(target)
                    );
                    self.report(expr.span, Severity::Error, "type-assertion", message);
                }
                target
            }
            ExprKind::IfElse {
                binding,
                condition,
                then,
                elseifs,
                otherwise,
            } => {
                let mut branches = Vec::new();
                let saved = self.scope.clone();
                if let Some(binding) = binding {
                    let annotation = binding
                        .annotation
                        .as_ref()
                        .map(|annotation| self.convert(annotation));
                    let value = self.infer(condition, annotation);
                    let ty = self.store.without_nil(annotation.unwrap_or(value), true);
                    self.declare(binding, DeclKind::Local, ty, binding.name.span.end);
                } else {
                    self.infer(condition, None);
                    self.apply_refinements(condition, true);
                }
                branches.push(self.infer(then, expected));
                self.scope = saved.clone();
                if binding.is_none() {
                    self.apply_refinements(condition, false);
                }
                for (condition, value) in elseifs {
                    let before = self.scope.clone();
                    self.infer(condition, None);
                    self.apply_refinements(condition, true);
                    branches.push(self.infer(value, expected));
                    self.scope = before;
                    self.apply_refinements(condition, false);
                }
                branches.push(self.infer(otherwise, expected));
                self.scope = saved;
                self.store.union(branches)
            }
            ExprKind::Error => ERROR,
        }
    }

    fn wanted_field(&self, expected: Option<&TableType>, name: Option<&str>) -> Option<TypeId> {
        let table = expected?;
        if let Some(name) = name
            && let Some(prop) = table.props.get(name)
        {
            return Some(prop.ty);
        }
        let (key, value) = table.indexer?;
        match name {
            Some(name) if !self.key_admits(key, name) => None,
            _ => Some(value),
        }
    }

    fn instantiate_function(
        &mut self,
        function: TypeId,
        args: &'a [TypeArg],
        span: Span,
    ) -> TypeId {
        let Some(signature) = self.store.function_arc(function) else {
            return function;
        };
        let mut bindings = unify::Bindings::default();
        let wanted = signature.generics.len() + signature.generic_packs.len();
        if args.len() > wanted {
            self.report(
                span,
                Severity::Error,
                "type-arguments",
                format!(
                    "This function takes {wanted} type argument{}, but {} were given",
                    if wanted == 1 { "" } else { "s" },
                    args.len()
                ),
            );
        }
        let (types, packs) = args.split_at(args.len().min(signature.generics.len()));
        for ((generic, _), arg) in signature.generics.iter().zip(types) {
            let ty = match arg {
                TypeArg::Type(ty) => self.convert(ty),
                TypeArg::Pack(pack) => {
                    let pack = self.convert_pack(pack);
                    pack.head.first().copied().unwrap_or(NIL)
                }
            };
            bindings.types.insert(*generic, ty);
        }
        for ((generic, _), arg) in signature.generic_packs.iter().zip(packs) {
            let pack = match arg {
                TypeArg::Pack(pack) => self.convert_pack(pack),
                TypeArg::Type(ty) => {
                    let inner = match &ty.kind {
                        TypeExprKind::Paren(inner) => inner.as_ref(),
                        _ => ty,
                    };
                    Pack::one(self.convert(inner))
                }
            };
            bindings.packs.insert(*generic, pack);
        }
        self.substitute(function, &bindings)
    }

    fn infer_try(&mut self, expr: &'a Expr, inner: &'a Expr) -> TypeId {
        let ty = self.infer(inner, None);
        if matches!(self.store.get(ty), Type::Any | Type::Error) {
            return ANY;
        }
        let parts: Vec<TypeId> = match self.store.get(ty) {
            Type::Union(parts) => parts.to_vec(),
            _ => vec![ty],
        };
        let mut values = Vec::new();
        let mut failures = Vec::new();
        let mut shaped = true;
        for part in parts {
            let ok = self
                .store
                .table_ref(part)
                .and_then(|table| table.props.get("ok").map(|prop| prop.ty));
            match ok.map(|ok| self.store.get(ok).clone()) {
                Some(Type::BooleanLiteral(true)) => {
                    let value = self
                        .store
                        .table_ref(part)
                        .and_then(|table| table.props.get("value").map(|prop| prop.ty))
                        .unwrap_or(NIL);
                    values.push(value);
                }
                Some(Type::BooleanLiteral(false)) => failures.push(part),
                _ => shaped = false,
            }
        }
        if !shaped {
            let message = format!(
                "try takes a Result ({{ ok: true, value: T }} | {{ ok: false, error: E }}), not '{}'",
                self.display(ty)
            );
            self.report(inner.span, Severity::Error, "try", message);
            return ERROR;
        }
        let at_module = self.returns.len() <= 1;
        let annotated = self.annotated_returns();
        if at_module {
            self.report(
                expr.span,
                Severity::Error,
                "try",
                "try returns its error from the function it is in; at the top of a module there is none".into(),
            );
        } else {
            match annotated {
                None => self.report(
                    expr.span,
                    Severity::Error,
                    "try",
                    "try returns its error from this function, so the function needs its return type written".into(),
                ),
                Some(pack) if pack.head.len() != 1 || pack.tail.is_some() => self.report(
                    expr.span,
                    Severity::Error,
                    "try",
                    "try returns one Result; this function returns several values".into(),
                ),
                Some(pack) if !failures.is_empty() => {
                    let failure = self.store.union(failures);
                    if !self.loosely_assignable(failure, pack.head[0]) {
                        let message = format!(
                            "try would return '{}' from a function that returns '{}'",
                            self.display(failure),
                            self.display(pack.head[0])
                        );
                        self.report(expr.span, Severity::Error, "try", message);
                    }
                }
                Some(_) => {}
            }
        }
        self.store.union(values)
    }

    fn infer_name(&mut self, name: &'a Name) -> TypeId {
        if let Some((decl, refined)) = self.scope.lookup(&name.text) {
            let info = &self.decls[decl.0 as usize];
            let mut ty = refined.unwrap_or(info.ty);
            if ty == NIL && !info.annotated && info.kind == DeclKind::Local && refined.is_none() {
                ty = ANY;
            }
            self.reference(decl, name.span, ty, false);
            return ty;
        }
        if let Some((ty, _)) = self.assigned_globals.get(&name.text) {
            let ty = *ty;
            self.names.push(NameRef {
                span: name.span,
                resolved: Resolved::Global(name.text.clone()),
                ty,
                write: false,
            });
            return ty;
        }
        let global = self
            .env
            .globals
            .get(&name.text)
            .map(|global| (global.ty, global.deprecated));
        let ty = match global {
            Some((ty, deprecated)) => {
                if deprecated {
                    self.report_tagged(
                        name.span,
                        "deprecated",
                        format!("'{}' is deprecated", name.text),
                        DiagnosticTag::Deprecated,
                    );
                }
                if name.text == "script"
                    && let Some(node) = self.script
                {
                    self.store.add(Type::Instance(node))
                } else if (name.text == "game") && self.tree.root().is_some() {
                    let root = self.tree.root().expect("checked");
                    self.store.add(Type::Instance(root))
                } else if name.text == "world"
                    && let Some(node) = self.service_node("World")
                {
                    self.store.add(Type::Instance(node))
                } else {
                    ty
                }
            }
            None if self.defining || self.is_assigned_global_name(&name.text) => ANY,
            None => {
                if !name.is_missing() {
                    self.report(
                        name.span,
                        Severity::Warning,
                        "unknown-global",
                        format!("Unknown global '{}'", name.text),
                    );
                }
                ERROR
            }
        };
        self.names.push(NameRef {
            span: name.span,
            resolved: Resolved::Global(name.text.clone()),
            ty,
            write: false,
        });
        ty
    }

    pub(crate) fn reference(&mut self, decl: DeclId, span: Span, ty: TypeId, write: bool) {
        if !write && let Some(info) = self.decls.get_mut(decl.0 as usize) {
            info.references.push(span);
        }
        self.names.push(NameRef {
            span,
            resolved: Resolved::Local(decl),
            ty,
            write,
        });
    }

    pub(crate) fn service_node(&self, class: &str) -> Option<NodeId> {
        let root = self.tree.root()?;
        self.tree.children(root).iter().copied().find(|child| {
            self.tree
                .get(*child)
                .is_some_and(|node| node.class == class)
        })
    }

    pub(crate) fn read_member(
        &mut self,
        object: TypeId,
        name: &'a Name,
        method_call: bool,
    ) -> TypeId {
        if name.is_missing() {
            self.members.push(MemberRef {
                span: name.span,
                object_span: Span::default(),
                name: String::new(),
                object,
                owner: MemberOwner::Unknown,
                ty: ANY,
                def: None,
                method_call,
                write: false,
            });
            return ERROR;
        }
        match self.lookup_member(object, &name.text) {
            Some(found) => {
                self.check_optional_access(object, name);
                if found.deprecated {
                    self.report_tagged(
                        name.span,
                        "deprecated",
                        match &found.replacement {
                            Some(replacement) => {
                                format!("'{}' is deprecated; use '{replacement}'", name.text)
                            }
                            None => format!("'{}' is deprecated", name.text),
                        },
                        DiagnosticTag::Deprecated,
                    );
                }
                let ty = found.ty;
                self.push_member(object, name, &found, method_call);
                ty
            }
            None => {
                self.report_missing_member(object, name, false);
                self.members.push(MemberRef {
                    span: name.span,
                    object_span: Span::default(),
                    name: name.text.clone(),
                    object,
                    owner: MemberOwner::Unknown,
                    ty: ANY,
                    def: None,
                    method_call,
                    write: false,
                });
                ERROR
            }
        }
    }

    pub(crate) fn check_optional_access(&mut self, object: TypeId, name: &Name) {
        if self.mode != Mode::Strict || self.defining {
            return;
        }
        let Type::Union(parts) = self.store.get(object) else {
            return;
        };
        if !parts.contains(&NIL)
            || parts
                .iter()
                .any(|part| matches!(self.store.get(*part), Type::Any | Type::Error))
        {
            return;
        }
        let message = format!(
            "Value of type '{}' could be nil; check it before using '{}'",
            self.display(object),
            name.text
        );
        self.report(name.span, Severity::Warning, "optional-access", message);
    }

    pub(crate) fn push_member(
        &mut self,
        object: TypeId,
        name: &Name,
        found: &Found,
        method_call: bool,
    ) {
        self.members.push(MemberRef {
            span: name.span,
            object_span: Span::default(),
            name: name.text.clone(),
            object,
            owner: found.owner.clone(),
            ty: found.ty,
            def: found.def,
            method_call,
            write: false,
        });
    }

    fn index(&mut self, object: TypeId, key: &'a Expr, key_ty: TypeId) -> TypeId {
        if let ExprKind::String(text) = &key.kind
            && let Some(found) = self.lookup_member(object, text)
        {
            let name = Name {
                text: text.clone(),
                span: key.span,
            };
            self.push_member(object, &name, &found, false);
            return found.ty;
        }
        if self.mode == Mode::Strict
            && !self.defining
            && let Some((want, _)) = self.store.table_ref(object).and_then(|table| table.indexer)
            && !self.loosely_assignable(key_ty, want)
        {
            let message = format!(
                "A key of type '{}' cannot index a table keyed by '{}'",
                self.display(key_ty),
                self.display(want)
            );
            self.report(key.span, Severity::Error, "type-mismatch", message);
        }
        self.indexer_value(object, key_ty)
    }

    pub(crate) fn indexer_value(&mut self, object: TypeId, _key: TypeId) -> TypeId {
        match self.store.get(object).clone() {
            Type::Table(table) => {
                if let Some((_, value)) = table.indexer {
                    return value;
                }
                if let Some(metatable) = table.metatable
                    && let Some(Prop { ty, .. }) = self
                        .store
                        .table_ref(metatable)
                        .and_then(|meta| meta.props.get("__index"))
                        .cloned()
                    && ty != object
                {
                    return self.indexer_value(ty, _key);
                }
                ANY
            }
            Type::Instance(_) => UNKNOWN,
            Type::Class(class) if self.env.is_instance_class(class) => UNKNOWN,
            Type::Class(class) => match self.env.class(class).indexer {
                Some((_, value)) => value,
                None => ANY,
            },
            Type::Union(types) => {
                let values: Vec<TypeId> = types
                    .iter()
                    .copied()
                    .filter(|ty| *ty != NIL)
                    .map(|ty| self.indexer_value(ty, _key))
                    .collect();
                self.store.union(values)
            }
            _ => ANY,
        }
    }

    fn infer_table(
        &mut self,
        expr: &'a Expr,
        fields: &'a [TableField],
        expected: Option<TypeId>,
    ) -> TypeId {
        let expected_table = expected.and_then(|ty| {
            self.expected_variant(ty, fields)
                .or_else(|| self.shared_variant_fields(ty))
        });
        let named: Vec<(String, Span)> = fields
            .iter()
            .filter_map(|field| match field {
                TableField::Named { name, value } => Some((name.text.clone(), value.span)),
                _ => None,
            })
            .collect();
        if !named.is_empty() {
            self.literal_fields.insert(expr.span, named);
        }
        let mut props = std::collections::BTreeMap::new();
        let mut elements = Vec::new();
        let mut keyed: Vec<(TypeId, TypeId)> = Vec::new();
        let mut positional_index = 0usize;
        for field in fields {
            match field {
                TableField::Named { name, value } => {
                    let want = self.wanted_field(expected_table.as_deref(), Some(&name.text));
                    let doc = self.doc_before(name.span.start);
                    let ty = self.infer(value, want);
                    let ty = if want.is_some() {
                        ty
                    } else {
                        self.local_type_of(ty)
                    };
                    let mut prop = Prop::new(ty, Some(self.location(name.span)));
                    prop.doc = doc;
                    if let Some(want) = want
                        && self.mode == Mode::Strict
                        && !self.holds_generics(want, 0)
                    {
                        self.expect_assignable(ty, want, value.span);
                    }
                    self.members.push(MemberRef {
                        span: name.span,
                        object_span: Span::default(),
                        name: name.text.clone(),
                        object: ANY,
                        owner: MemberOwner::Unknown,
                        ty,
                        def: expected_table
                            .as_ref()
                            .and_then(|table| table.props.get(&name.text).and_then(|prop| prop.def))
                            .or(Some(self.location(name.span))),
                        method_call: false,
                        write: true,
                    });
                    props.insert(name.text.clone(), prop);
                }
                TableField::Keyed { key, value } => {
                    let key_ty = self.infer(key, None);
                    let named = match &key.kind {
                        ExprKind::String(text) => Some(text.as_str()),
                        _ => None,
                    };
                    let want = self.wanted_field(expected_table.as_deref(), named);
                    let ty = self.infer(value, want);
                    if let ExprKind::String(text) = &key.kind {
                        let ty = self.local_type_of(ty);
                        props.insert(text.clone(), Prop::new(ty, Some(self.location(key.span))));
                    } else {
                        keyed.push((self.local_type_of(key_ty), self.local_type_of(ty)));
                    }
                }
                TableField::Positional(value) => {
                    let want = expected_table
                        .as_ref()
                        .and_then(|table| table.indexer.map(|(_, value)| value));
                    positional_index += 1;
                    let last = positional_index
                        == fields
                            .iter()
                            .filter(|field| matches!(field, TableField::Positional(_)))
                            .count();
                    if last && matches!(value.kind, ExprKind::Call { .. } | ExprKind::Vararg) {
                        let pack = self.infer_pack(value);
                        elements.extend(pack.head.iter().copied());
                        if let Some(Tail::Variadic(ty)) = pack.tail {
                            elements.push(ty);
                        }
                        if pack.head.is_empty() && pack.tail.is_none() {}
                    } else {
                        let ty = self.infer(value, want);
                        elements.push(ty);
                    }
                }
            }
        }
        let mut indexer = None;
        if !elements.is_empty() {
            let wanted = expected_table
                .as_ref()
                .and_then(|table| table.indexer.map(|(_, value)| value))
                .is_some_and(|value| {
                    matches!(
                        self.store.get(value),
                        Type::Union(_) | Type::BooleanLiteral(_) | Type::StringLiteral(_)
                    )
                });
            let widened: Vec<TypeId> = elements
                .into_iter()
                .map(|ty| if wanted { ty } else { self.store.widen(ty) })
                .collect();
            let value = self.store.union(widened);
            indexer = Some((NUMBER, value));
        }
        if !keyed.is_empty() {
            let keys: Vec<TypeId> = keyed.iter().map(|pair| pair.0).collect();
            let values: Vec<TypeId> = keyed.iter().map(|pair| pair.1).collect();
            let key = self.store.union(keys);
            let value = self.store.union(values);
            indexer = Some(match indexer {
                Some((_, element)) => {
                    let key = self.store.union(vec![key, NUMBER]);
                    let value = self.store.union(vec![value, element]);
                    (key, value)
                }
                None => (key, value),
            });
        }
        self.store.table(TableType {
            props,
            indexer,
            metatable: None,
            def: Some(self.location(expr.span)),
            unsealed: true,
            instance: None,
            frozen: false,
        })
    }

    fn expected_variant(&mut self, ty: TypeId, fields: &[TableField]) -> Option<Arc<TableType>> {
        let Type::Union(types) = self.store.get(ty).clone() else {
            return self.expected_table(ty);
        };
        let tables: Vec<TypeId> = types
            .iter()
            .copied()
            .filter(|ty| matches!(self.store.get(*ty), Type::Table(_)))
            .collect();
        if tables.len() < 2 {
            return self.expected_table(ty);
        }
        let tags: Vec<(String, TypeId)> = fields
            .iter()
            .filter_map(|field| match field {
                TableField::Named { name, value } => {
                    let literal = match &value.kind {
                        ExprKind::True => TRUE,
                        ExprKind::False => FALSE,
                        ExprKind::String(text) => self.store.string_literal(text),
                        _ => return None,
                    };
                    Some((name.text.clone(), literal))
                }
                _ => None,
            })
            .collect();
        if tags.is_empty() {
            return None;
        }
        let discriminants: Vec<(String, TypeId)> = tags
            .iter()
            .filter(|(name, _)| {
                tables.iter().all(|table| {
                    self.store
                        .table_ref(*table)
                        .and_then(|t| t.props.get(name))
                        .is_some_and(|prop| {
                            matches!(
                                self.store.get(prop.ty),
                                Type::StringLiteral(_) | Type::BooleanLiteral(_)
                            )
                        })
                })
            })
            .cloned()
            .collect();
        for tags in [discriminants, tags] {
            if tags.is_empty() {
                continue;
            }
            let fitting = self.variants_fitting(&tables, &tags);
            return match fitting.as_slice() {
                [only] => self.store.table_arc(*only),
                _ => None,
            };
        }
        None
    }

    fn shared_variant_fields(&mut self, ty: TypeId) -> Option<Arc<TableType>> {
        let Type::Union(types) = self.store.get(ty).clone() else {
            return None;
        };
        let tables: Vec<Arc<TableType>> = types
            .iter()
            .filter_map(|&ty| self.store.table_arc(ty))
            .collect();
        let (first, rest) = tables.split_first()?;
        if rest.is_empty() {
            return None;
        }
        let mut shared = TableType::default();
        for (name, prop) in &first.props {
            let mut kinds = vec![prop.ty];
            for table in rest {
                match table.props.get(name) {
                    Some(other) => kinds.push(other.ty),
                    None => {
                        kinds.clear();
                        break;
                    }
                }
            }
            if !kinds.is_empty() {
                let mut wanted = prop.clone();
                wanted.ty = self.store.union(kinds);
                shared.props.insert(name.clone(), wanted);
            }
        }
        (!shared.props.is_empty()).then(|| Arc::new(shared))
    }

    fn variants_fitting(&mut self, tables: &[TypeId], tags: &[(String, TypeId)]) -> Vec<TypeId> {
        tables
            .iter()
            .copied()
            .filter(|table| {
                tags.iter().all(|(name, literal)| {
                    match self
                        .store
                        .table_ref(*table)
                        .and_then(|t| t.props.get(name))
                        .map(|p| p.ty)
                    {
                        Some(prop) => self.loosely_assignable(*literal, prop),
                        None => false,
                    }
                })
            })
            .collect()
    }

    pub(crate) fn holds_generics(&self, ty: TypeId, depth: u32) -> bool {
        if depth > 8 {
            return false;
        }
        match self.store.get(ty) {
            Type::Generic(..) => true,
            Type::Union(parts) | Type::Intersection(parts) => parts
                .iter()
                .any(|part| self.holds_generics(*part, depth + 1)),
            Type::Table(table) => {
                table
                    .props
                    .values()
                    .any(|prop| self.holds_generics(prop.ty, depth + 1))
                    || table.indexer.is_some_and(|(key, value)| {
                        self.holds_generics(key, depth + 1) || self.holds_generics(value, depth + 1)
                    })
            }
            Type::Function(function) => {
                function
                    .params
                    .iter()
                    .any(|param| self.holds_generics(param.ty, depth + 1))
                    || function
                        .returns
                        .head
                        .iter()
                        .any(|ty| self.holds_generics(*ty, depth + 1))
            }
            _ => false,
        }
    }

    fn expected_table(&mut self, ty: TypeId) -> Option<Arc<TableType>> {
        match self.store.get(ty).clone() {
            Type::Table(table) => Some(table),
            Type::Union(types) => {
                let tables: Vec<TypeId> = types
                    .iter()
                    .copied()
                    .filter(|ty| matches!(self.store.get(*ty), Type::Table(_)))
                    .collect();
                (tables.len() == 1)
                    .then(|| self.store.table_arc(tables[0]))
                    .flatten()
            }
            Type::Intersection(types) => {
                let mut merged = TableType::default();
                for &ty in types.iter() {
                    if let Some(table) = self.store.table_ref(ty) {
                        for (name, prop) in &table.props {
                            merged.props.entry(name.clone()).or_insert(prop.clone());
                        }
                        if merged.indexer.is_none() {
                            merged.indexer = table.indexer;
                        }
                    }
                }
                Some(Arc::new(merged))
            }
            _ => None,
        }
    }

    fn infer_binary(
        &mut self,
        op: BinaryOp,
        left: &'a Expr,
        right: &'a Expr,
        expected: Option<TypeId>,
    ) -> TypeId {
        match op {
            BinaryOp::And => {
                let left_ty = self.infer(left, None);
                let saved = self.scope.clone();
                self.apply_refinements(left, true);
                let right_ty = self.infer(right, expected);
                self.scope = saved;
                let falsy = self.falsy_part(left_ty);
                if falsy == NEVER {
                    right_ty
                } else {
                    self.store.union(vec![falsy, right_ty])
                }
            }
            BinaryOp::Or => {
                let left_ty = self.infer(left, expected);
                let saved = self.scope.clone();
                self.apply_refinements(left, false);
                let right_ty = self.infer(right, expected);
                self.scope = saved;
                let truthy = self.store.without_nil(left_ty, true);
                if truthy == NEVER {
                    right_ty
                } else {
                    self.store.union(vec![truthy, right_ty])
                }
            }
            _ => {
                let left_ty = self.infer(left, None);
                let right_ty = self.infer(right, None);
                if matches!(op, BinaryOp::Equal | BinaryOp::NotEqual) {
                    self.check_type_test(left, right);
                }
                self.binary_result(op, left_ty, right_ty, right.span)
            }
        }
    }

    fn check_type_test(&mut self, left: &'a Expr, right: &'a Expr) {
        const TAGS: &[&str] = &[
            "nil", "boolean", "number", "string", "table", "function", "thread", "userdata",
            "buffer", "vector",
        ];
        for (call, other) in [(left, right), (right, left)] {
            let ExprKind::String(tag) = &other.kind else {
                continue;
            };
            let ExprKind::Call {
                callee,
                args,
                method: None,
                ..
            } = &call.kind
            else {
                continue;
            };
            let (ExprKind::Name(function), [arg]) = (&callee.kind, args.as_slice()) else {
                continue;
            };
            if function.text != "type" || !TAGS.contains(&tag.as_str()) {
                continue;
            }
            let Some(&ty) = self.expr_types.get(arg.id.0 as usize) else {
                return;
            };
            let parts: Vec<TypeId> = match self.store.get(ty) {
                Type::Union(types) => types.to_vec(),
                Type::Never => return,
                _ => vec![ty],
            };
            if parts
                .iter()
                .all(|part| !self.matches_tag(*part, tag, false))
            {
                let message = format!(
                    "type() of a '{}' is never \"{tag}\": the test cannot hold",
                    self.display(ty)
                );
                self.report(
                    other.span,
                    Severity::Warning,
                    "impossible-type-test",
                    message,
                );
            }
            return;
        }
    }

    fn falsy_part(&mut self, ty: TypeId) -> TypeId {
        match self.store.get(ty).clone() {
            Type::Nil => NIL,
            Type::BooleanLiteral(false) => FALSE,
            Type::Boolean => FALSE,
            Type::Any | Type::Error => ANY,
            Type::Unknown => NIL,
            Type::Union(types) => {
                let parts: Vec<TypeId> = types.iter().map(|&ty| self.falsy_part(ty)).collect();
                self.store.union(parts)
            }
            _ => NEVER,
        }
    }

    pub(crate) fn binary_result(
        &mut self,
        op: BinaryOp,
        left: TypeId,
        right: TypeId,
        span: Span,
    ) -> TypeId {
        if op.is_comparison() {
            return BOOLEAN;
        }
        if op == BinaryOp::Concat {
            if self.mode == Mode::Strict {
                for (ty, what) in [(left, "left"), (right, "right")] {
                    if matches!(
                        self.store.get(ty),
                        Type::Boolean
                            | Type::BooleanLiteral(_)
                            | Type::Nil
                            | Type::Table(_)
                            | Type::Function(_)
                    ) {
                        self.report(
                            span,
                            Severity::Error,
                            "type-mismatch",
                            format!(
                                "The {what} side of '..' is a {}, which cannot be concatenated",
                                self.display(ty)
                            ),
                        );
                    }
                }
            }
            return STRING;
        }
        let loose = |checker: &Self, ty: TypeId| {
            matches!(
                checker.store.get(ty),
                Type::Any | Type::Error | Type::Unknown
            )
        };
        if loose(self, left) || loose(self, right) {
            let other = if loose(self, left) { right } else { left };
            return match self.store.get(other) {
                Type::Class(_) => other,
                _ => ANY,
            };
        }
        let class_of = |checker: &Self, ty: TypeId| match checker.store.get(ty) {
            Type::Class(class) => Some(*class),
            _ => None,
        };
        let left_class = class_of(self, left);
        let right_class = class_of(self, right);
        match (left_class, right_class) {
            (Some(l), Some(r)) => {
                let left_name = self.env.class(l).name.as_str();
                let right_name = self.env.class(r).name.as_str();
                if left_name == "Transform" && right_name == "Vector3" && op == BinaryOp::Mul {
                    right
                } else {
                    left
                }
            }
            (Some(_), None) => left,
            (None, Some(_)) => right,
            (None, None) => {
                let numeric = |checker: &Self, ty: TypeId| {
                    matches!(
                        checker.store.get(ty),
                        Type::Number | Type::Any | Type::Unknown | Type::Error | Type::Generic(..)
                    )
                };
                if self.mode == Mode::Strict && (!numeric(self, left) || !numeric(self, right)) {
                    let bad = if numeric(self, left) { right } else { left };
                    if matches!(
                        self.store.get(bad),
                        Type::String
                            | Type::StringLiteral(_)
                            | Type::Boolean
                            | Type::BooleanLiteral(_)
                            | Type::Nil
                            | Type::Table(_)
                            | Type::Function(_)
                    ) {
                        self.report(
                            span,
                            Severity::Error,
                            "type-mismatch",
                            format!(
                                "Type '{}' cannot be used in arithmetic ('{}')",
                                self.display(bad),
                                op.symbol()
                            ),
                        );
                    }
                }
                if matches!(self.store.get(left), Type::Vector)
                    || matches!(self.store.get(right), Type::Vector)
                {
                    VECTOR
                } else {
                    NUMBER
                }
            }
        }
    }

    pub(crate) fn infer_assign_target(&mut self, target: &'a Expr) -> TypeId {
        self.infer(target, None)
    }

    pub(crate) fn function_type(
        &mut self,
        body: &'a FunctionBody,
        self_type: Option<TypeId>,
        doc: Option<Arc<str>>,
        expected: Option<Arc<FunctionType>>,
    ) -> TypeId {
        let saved_types = self.types.clone();
        let mut generics = Vec::new();
        for generic in &body.generics {
            let id = self.fresh_generic();
            let ty = self.store.add(Type::Generic(id, generic.name.text.clone()));
            let decl = self.declare_generic(generic, ty, body.span.end);
            self.types = self
                .types
                .push(generic.name.text.clone(), TypeBinding::Generic(ty, decl));
            generics.push((id, generic.name.text.clone()));
        }
        let mut generic_packs = Vec::new();
        for pack in &body.packs {
            let id = self.fresh_generic();
            let decl = self.declare_generic(pack, ANY, body.span.end);
            self.types = self.types.push(
                pack.name.text.clone(),
                TypeBinding::Pack(id, pack.name.text.clone(), decl),
            );
            generic_packs.push((id, pack.name.text.clone()));
        }
        let mut params = Vec::new();
        let expected_params: Vec<TypeId> = expected
            .as_ref()
            .map(|function| function.params.iter().map(|param| param.ty).collect())
            .unwrap_or_default();
        let offset = usize::from(
            expected.as_ref().is_some_and(|function| function.method) && body.self_param.is_none(),
        );
        if let Some(binding) = &body.self_param {
            params.push(Param {
                name: Some("self".to_owned()),
                ty: self_type.unwrap_or(ANY),
            });
            let _ = binding;
        }
        for (index, binding) in body.params.iter().enumerate() {
            let ty = match &binding.annotation {
                Some(annotation) => self.convert(annotation),
                None => expected_params
                    .get(index + offset)
                    .copied()
                    .or_else(|| expected.as_ref().and_then(|function| function.vararg))
                    .unwrap_or(ANY),
            };
            params.push(Param {
                name: Some(binding.name.text.clone()),
                ty,
            });
        }
        let vararg = body
            .vararg
            .as_ref()
            .map(|(_, annotation)| match annotation {
                Some(annotation) => self.convert(annotation),
                None => expected
                    .as_ref()
                    .and_then(|function| function.vararg)
                    .unwrap_or(ANY),
            });
        let (returns, annotated) = match &body.returns {
            Some(returns) => (self.convert_pack(returns), true),
            None => (Pack::empty(), false),
        };
        self.types = saved_types;
        let function = self.store.function(FunctionType {
            generics,
            generic_packs,
            params,
            vararg,
            vararg_pack: None,
            returns,
            method: body.self_param.is_some(),
            body: None,
            magic: None,
            def: Some(self.location(Span::new(body.span.start, body.params_span.end))),
            doc,
            annotated_returns: annotated,
        });
        let reference = self.defer_body(body, function, self_type);
        if !annotated && let Some(signature) = self.store.function_mut(function) {
            signature.body = Some(reference);
        }
        if !annotated
            && let Some(expected) = &expected
            && !expected.returns.head.is_empty()
            && !self.has_free_generics(&expected.returns)
        {
            self.expect_body_returns(reference, expected.returns.clone());
        }
        function
    }

    fn has_free_generics(&self, pack: &Pack) -> bool {
        let mut seen = std::collections::HashSet::new();
        let mut stack: Vec<TypeId> = pack.head.clone();
        while let Some(ty) = stack.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match self.store.get(ty) {
                Type::Generic(..) => return true,
                Type::Function(function)
                    if !function.generics.is_empty() || !function.generic_packs.is_empty() => {}
                Type::Function(function) => {
                    if function.vararg_pack.is_some()
                        || matches!(function.returns.tail, Some(Tail::Generic(..)))
                    {
                        return true;
                    }
                    stack.extend(function.params.iter().map(|param| param.ty));
                    stack.extend(function.returns.head.iter().copied());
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
        matches!(pack.tail, Some(Tail::Generic(..)))
    }

    pub(crate) fn function_returns(&mut self, id: TypeId, function: &FunctionType) -> Pack {
        if let Some(body) = function.body {
            if self.body_in_progress(body) {
                return Pack {
                    head: Vec::new(),
                    tail: Some(Tail::Variadic(ANY)),
                };
            }
            self.check_body(body);
            if let Some(updated) = self.store.function_ref(id) {
                return updated.returns.clone();
            }
        }
        function.returns.clone()
    }

    pub(crate) fn callable_signature(&mut self, ty: TypeId) -> Option<Arc<FunctionType>> {
        match self.store.get(ty).clone() {
            Type::Function(function) => Some(function),
            Type::Union(types) => {
                let functions: Vec<TypeId> = types
                    .iter()
                    .copied()
                    .filter(|ty| matches!(self.store.get(*ty), Type::Function(_)))
                    .collect();
                (functions.len() == 1)
                    .then(|| self.store.function_arc(functions[0]))
                    .flatten()
            }
            Type::Intersection(types) => types.iter().find_map(|&ty| self.store.function_arc(ty)),
            _ => None,
        }
    }

    pub(crate) fn infer_call(&mut self, expr: &'a Expr) -> Pack {
        self.infer_call_expecting(expr, None)
    }

    pub(crate) fn infer_call_expecting(
        &mut self,
        expr: &'a Expr,
        expected: Option<TypeId>,
    ) -> Pack {
        let ExprKind::Call {
            callee,
            method,
            args,
            args_span,
            ..
        } = &expr.kind
        else {
            return Pack::one(ANY);
        };
        let (function, self_arg, name_str): (TypeId, Option<TypeId>, &str) = match method {
            Some(method) => {
                let object = self.infer(callee, None);
                let from = self.members.len();
                let ty = self.read_member(object, method, true);
                self.tag_members(from, callee.span);
                (ty, Some(object), method.text.as_str())
            }
            None => {
                let ty = self.infer(callee, None);
                let name = match &callee.kind {
                    ExprKind::Name(name) => name.text.as_str(),
                    ExprKind::Member { name, .. } => name.text.as_str(),
                    _ => "",
                };
                (ty, None, name)
            }
        };
        self.calls.push(CallInfo {
            expr: expr.id,
            args_span: *args_span,
            arg_spans: args.iter().map(|arg| arg.span).collect(),
            callee: function,
            method: method.is_some(),
            name: name_str.to_owned(),
            object: self_arg,
        });
        self.call(function, self_arg, args, expr, name_str, expected)
    }

    fn call(
        &mut self,
        function: TypeId,
        self_arg: Option<TypeId>,
        args: &'a [Expr],
        expr: &'a Expr,
        name: &str,
        expected: Option<TypeId>,
    ) -> Pack {
        match self.store.get(function).clone() {
            Type::Function(signature) => {
                self.call_function(function, &signature, self_arg, args, expr, name, expected)
            }
            Type::Intersection(parts) => {
                let overloads: Vec<(TypeId, Arc<FunctionType>)> = parts
                    .iter()
                    .filter_map(|part| {
                        self.store
                            .function_arc(*part)
                            .map(|function| (*part, function))
                    })
                    .collect();
                if overloads.is_empty() {
                    self.infer_args_loosely(args);
                    return Pack::one(ANY);
                }
                let arg_types: Vec<TypeId> = args.iter().map(|arg| self.infer(arg, None)).collect();
                let chosen = overloads
                    .iter()
                    .find(|(_, overload)| self.overload_accepts(overload, self_arg, &arg_types))
                    .unwrap_or(&overloads[0])
                    .clone();
                self.call_function(chosen.0, &chosen.1, self_arg, args, expr, name, expected)
            }
            Type::Union(parts) => {
                let callable: Vec<TypeId> = parts
                    .iter()
                    .copied()
                    .filter(|part| !matches!(self.store.get(*part), Type::Nil))
                    .collect();
                if callable.len() == 1 {
                    return self.call(callable[0], self_arg, args, expr, name, expected);
                }
                self.infer_args_loosely(args);
                Pack {
                    head: Vec::new(),
                    tail: Some(Tail::Variadic(ANY)),
                }
            }
            Type::Table(table) => {
                let call = table.metatable.and_then(|meta| {
                    self.store
                        .table_ref(meta)
                        .and_then(|meta| meta.props.get("__call"))
                        .map(|prop| prop.ty)
                });
                match call {
                    Some(call) => {
                        let object = self_arg.unwrap_or(function);
                        self.call(call, Some(object), args, expr, name, expected)
                    }
                    None => {
                        self.infer_args_loosely(args);
                        if !table.props.is_empty() && self.mode == Mode::Strict {
                            self.report(
                                expr.span,
                                Severity::Error,
                                "not-callable",
                                format!("Cannot call a value of type '{}'", self.display(function)),
                            );
                        }
                        Pack::one(ANY)
                    }
                }
            }
            Type::Class(class) if self.env.member(class, "__call").is_some() => {
                let call = self
                    .env
                    .member(class, "__call")
                    .map(|(_, member)| member.ty);
                match call {
                    Some(call) => self.call(call, Some(function), args, expr, name, expected),
                    None => Pack::one(ANY),
                }
            }
            Type::Unknown => {
                self.infer_args_loosely(args);
                self.report(
                    expr.span,
                    Severity::Error,
                    "not-callable",
                    "Cannot call a value of type 'unknown'; check that it is a function first"
                        .into(),
                );
                Pack::one(ERROR)
            }
            Type::Nil
            | Type::String
            | Type::Number
            | Type::Boolean
            | Type::StringLiteral(_)
            | Type::BooleanLiteral(_) => {
                self.infer_args_loosely(args);
                self.report(
                    expr.span,
                    Severity::Warning,
                    "not-callable",
                    format!("Cannot call a value of type '{}'", self.display(function)),
                );
                Pack::one(ERROR)
            }
            _ => {
                self.infer_args_loosely(args);
                Pack {
                    head: Vec::new(),
                    tail: Some(Tail::Variadic(ANY)),
                }
            }
        }
    }

    fn infer_args_loosely(&mut self, args: &'a [Expr]) {
        for arg in args {
            self.infer(arg, None);
        }
    }

    fn overload_accepts(
        &mut self,
        overload: &FunctionType,
        self_arg: Option<TypeId>,
        args: &[TypeId],
    ) -> bool {
        let skip = usize::from(self_arg.is_some() && overload.method);
        let params = &overload.params[skip.min(overload.params.len())..];
        if args.len() > params.len() && overload.vararg.is_none() && overload.vararg_pack.is_none()
        {
            return false;
        }
        let mut bindings = unify::Bindings::default();
        for (param, arg) in params.iter().zip(args) {
            self.unify(param.ty, *arg, &mut bindings);
        }
        for (generic, _) in &overload.generics {
            bindings.types.entry(*generic).or_insert(UNKNOWN);
        }
        for (index, param) in params.iter().enumerate() {
            match args.get(index) {
                Some(arg) => {
                    let param = self.substitute(param.ty, &bindings);
                    if !self.loosely_assignable(*arg, param) {
                        return false;
                    }
                }
                None => {
                    if !self.store.admits_nil(param.ty) {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn overloads_for(&mut self, param: TypeId, arg: TypeId) -> Option<Arc<[TypeId]>> {
        if !matches!(self.store.get(param), Type::Function(_)) {
            return None;
        }
        let Type::Intersection(parts) = self.store.get(arg).clone() else {
            return None;
        };
        parts
            .iter()
            .all(|part| matches!(self.store.get(*part), Type::Function(_)))
            .then_some(parts)
    }

    #[allow(clippy::too_many_arguments)]
    fn bind_overload(
        &mut self,
        param: TypeId,
        overloads: &[TypeId],
        bindings: unify::Bindings,
        signature: &FunctionType,
        arg_types: &[TypeId],
        fixed: usize,
        tail: &Option<Tail>,
    ) -> unify::Bindings {
        let mut first = None;
        for overload in overloads {
            let mut trial = bindings.clone();
            self.unify(param, *overload, &mut trial);
            let mut whole = trial.clone();
            if let Some((pack, _)) = &signature.vararg_pack {
                let rest: Vec<TypeId> = arg_types.iter().skip(fixed).copied().collect();
                whole.packs.insert(
                    *pack,
                    Pack {
                        head: rest,
                        tail: tail.clone(),
                    },
                );
            }
            let wanted = self.substitute(param, &whole);
            if self.loosely_assignable(*overload, wanted) {
                return trial;
            }
            first.get_or_insert(trial);
        }
        first.unwrap_or(bindings)
    }

    fn call_function(
        &mut self,
        id: TypeId,
        signature: &FunctionType,
        self_arg: Option<TypeId>,
        args: &'a [Expr],
        expr: &'a Expr,
        name: &str,
        expected: Option<TypeId>,
    ) -> Pack {
        let skip = usize::from(self_arg.is_some());
        let mut bindings = unify::Bindings::default();
        if let (Some(object), Some(first)) = (self_arg, signature.params.first()) {
            self.unify(first.ty, object, &mut bindings);
        }
        let params: &[Param] = &signature.params[skip.min(signature.params.len())..];
        let mut arg_types = Vec::with_capacity(args.len());
        let mut arg_pack_tail = None;
        let mut hints = unify::Bindings {
            preserve_literals: true,
            ..Default::default()
        };
        if let Some(expected) = expected
            && !signature.generics.is_empty()
            && signature.annotated_returns
            && let Some(first) = signature.returns.head.first()
        {
            self.unify(*first, expected, &mut hints);
            let own: Vec<GenericId> = signature.generics.iter().map(|(id, _)| *id).collect();
            hints.types.retain(|generic, ty| {
                own.contains(generic) && !matches!(self.store.get(*ty), Type::Unknown | Type::Any)
            });
        }
        let mut unified = 0;
        let mut overloaded: Vec<(TypeId, Arc<[TypeId]>)> = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let want = params.get(index).map(|param| param.ty).or(signature.vararg);
            let want = want.map(|ty| {
                if hints.types.is_empty() {
                    return self.substitute(ty, &bindings);
                }
                let mut guided = bindings.clone();
                for (generic, hint) in &hints.types {
                    guided.types.entry(*generic).or_insert(*hint);
                }
                self.substitute(ty, &guided)
            });
            if index + 1 == args.len()
                && matches!(arg.kind, ExprKind::Call { .. } | ExprKind::Vararg)
            {
                let pack = if matches!(arg.kind, ExprKind::Call { .. }) {
                    let pack = self.infer_call_expecting(arg, want);
                    if let Some(slot) = self.expr_types.get_mut(arg.id.0 as usize) {
                        *slot = pack.first();
                    }
                    pack
                } else {
                    self.infer_pack(arg)
                };
                arg_types.extend(pack.head.iter().copied());
                arg_pack_tail = pack.tail;
            } else {
                let ty = self.infer(arg, want);
                arg_types.push(self.instantiate_argument(ty, &mut bindings));
            }
            while unified < arg_types.len() {
                let arg = arg_types[unified];
                if let Some(param) = params
                    .get(unified)
                    .map(|param| param.ty)
                    .or(signature.vararg)
                {
                    let generic = match self.store.get(param) {
                        Type::Generic(id, _) => Some(*id),
                        _ => None,
                    };
                    if let Some(generic) = generic
                        && !bindings.types.contains_key(&generic)
                        && let Some(hint) = hints.types.get(&generic).copied()
                        && matches!(
                            self.store.get(arg),
                            Type::StringLiteral(_) | Type::BooleanLiteral(_)
                        )
                        && self.loosely_assignable(arg, hint)
                        && {
                            let widened = self.store.widen(arg);
                            !self.loosely_assignable(widened, hint)
                        }
                    {
                        bindings.types.insert(generic, hint);
                    } else if let Some(overloads) = self.overloads_for(param, arg) {
                        overloaded.push((param, overloads));
                    } else {
                        self.unify(param, arg, &mut bindings);
                    }
                }
                unified += 1;
            }
        }
        if let Some(expected) = expected {
            let returns = self.function_returns(id, signature);
            if let Some(first) = returns.head.first() {
                let mut from_result = unify::Bindings {
                    preserve_literals: true,
                    ..Default::default()
                };
                self.unify(*first, expected, &mut from_result);
                for (generic, ty) in from_result.types {
                    if signature.generics.iter().any(|(own, _)| *own == generic)
                        && !matches!(self.store.get(ty), Type::Unknown | Type::Any)
                    {
                        bindings.types.entry(generic).or_insert(ty);
                    }
                }
            }
        }
        if signature.vararg_pack.is_none()
            && let (Some(vararg), Some(Tail::Variadic(rest))) = (signature.vararg, &arg_pack_tail)
        {
            self.unify(vararg, *rest, &mut bindings);
        }
        for (param, overloads) in overloaded {
            bindings = self.bind_overload(
                param,
                &overloads,
                bindings,
                signature,
                &arg_types,
                params.len(),
                &arg_pack_tail,
            );
        }
        if let Some((pack, _)) = &signature.vararg_pack {
            let rest: Vec<TypeId> = arg_types.iter().skip(params.len()).copied().collect();
            bindings.packs.insert(
                *pack,
                Pack {
                    head: rest,
                    tail: arg_pack_tail.clone(),
                },
            );
        }

        for (generic, _) in &signature.generics {
            bindings.types.entry(*generic).or_insert(UNKNOWN);
        }
        if !bindings.flexible.is_empty() {
            let flexible: Vec<GenericId> = bindings.flexible.iter().copied().collect();
            for generic in &flexible {
                bindings.types.entry(*generic).or_insert(UNKNOWN);
            }
            let only: unify::Bindings = unify::Bindings {
                types: flexible
                    .iter()
                    .filter_map(|generic| bindings.types.get(generic).map(|ty| (*generic, *ty)))
                    .collect(),
                ..Default::default()
            };
            let resolved: Vec<(GenericId, TypeId)> = bindings
                .types
                .iter()
                .map(|(generic, ty)| (*generic, *ty))
                .collect();
            for (generic, ty) in resolved {
                let ty = self.substitute(ty, &only);
                bindings.types.insert(generic, ty);
            }
            let packs: Vec<(GenericId, Pack)> = bindings
                .packs
                .iter()
                .map(|(generic, pack)| (*generic, pack.clone()))
                .collect();
            for (generic, pack) in packs {
                let pack = self.substitute_pack(&pack, &only);
                bindings.packs.insert(generic, pack);
            }
            for ty in &mut arg_types {
                *ty = self.substitute(*ty, &only);
            }
        }
        let instantiated_owned: Option<Vec<Param>> = (!bindings.is_empty()).then(|| {
            params
                .iter()
                .map(|param| Param {
                    name: param.name.clone(),
                    ty: self.substitute(param.ty, &bindings),
                })
                .collect()
        });
        let instantiated: &[Param] = instantiated_owned.as_deref().unwrap_or(params);
        let vararg = signature.vararg.map(|ty| self.substitute(ty, &bindings));
        self.check_arguments(
            signature,
            instantiated,
            vararg,
            args,
            &arg_types,
            arg_pack_tail.as_ref(),
            expr,
            name,
        );

        if let Some(magic) = signature.magic
            && let Some(result) = self.magic(magic, self_arg, args, &arg_types, expr)
        {
            return result;
        }

        let returns = self.function_returns(id, signature);
        self.substitute_pack(&returns, &bindings)
    }

    fn check_arguments(
        &mut self,
        signature: &FunctionType,
        params: &[Param],
        vararg: Option<TypeId>,
        args: &'a [Expr],
        arg_types: &[TypeId],
        tail: Option<&Tail>,
        expr: &'a Expr,
        name: &str,
    ) {
        if self.defining
            || signature.def.is_none()
                && signature.magic.is_none()
                && signature.doc.is_none()
                && signature.params.is_empty()
        {
            return;
        }
        let variadic = vararg.is_some() || signature.vararg_pack.is_some();
        let open_ended = tail.is_some();
        let required = params
            .iter()
            .rposition(|param| !self.store.admits_nil(param.ty))
            .map(|last| last + 1)
            .unwrap_or(0);
        let given = arg_types.len();
        let ExprKind::Call { args_span, .. } = &expr.kind else {
            return;
        };
        if !variadic && given > params.len() && !open_ended {
            let label = if name.is_empty() {
                "Function".to_owned()
            } else {
                format!("'{name}'")
            };
            let span = args
                .get(params.len())
                .map(|arg| arg.span.cover(args.last().expect("more").span))
                .unwrap_or(*args_span);
            self.report(
                span,
                Severity::Warning,
                "argument-count",
                format!(
                    "{label} takes {} argument{}, but {given} {} given",
                    params.len(),
                    if params.len() == 1 { "" } else { "s" },
                    if given == 1 { "was" } else { "were" }
                ),
            );
        } else if given < required && !open_ended {
            let label = if name.is_empty() {
                "Function".to_owned()
            } else {
                format!("'{name}'")
            };
            let missing: Vec<String> = params[given..required]
                .iter()
                .map(|param| param.name.clone().unwrap_or_else(|| "?".to_owned()))
                .collect();
            self.report(
                *args_span,
                Severity::Warning,
                "argument-count",
                format!(
                    "{label} takes {} argument{}, but {given} {} given (missing {})",
                    required,
                    if required == 1 { "" } else { "s" },
                    if given == 1 { "was" } else { "were" },
                    missing.join(", ")
                ),
            );
        }
        if self.mode == Mode::Strict {
            for (index, &ty) in arg_types.iter().enumerate() {
                let expected = params.get(index).map(|param| param.ty).or(vararg);
                if let Some(expected) = expected
                    && !matches!(self.store.get(expected), Type::Generic(..))
                    && let Some(arg) = args.get(index).or_else(|| args.last())
                {
                    self.expect_assignable(ty, expected, arg.span);
                }
            }
            if let (Some(Tail::Variadic(ty)), Some(expected), Some(arg)) =
                (tail, vararg, args.last())
                && !matches!(self.store.get(expected), Type::Generic(..))
            {
                self.expect_assignable(*ty, expected, arg.span);
            }
        }
    }
}
