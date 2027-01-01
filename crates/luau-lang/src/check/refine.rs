use super::*;
use crate::ast::{Visitor, walk_block, walk_expr};

#[derive(Clone, Debug)]
pub(crate) enum Subject {
    Local(DeclId),
    Path(DeclId, String, ExprId),
}

pub(crate) struct LoopEntry {
    scope: Scope,
    first_write: usize,
}

impl<'a> Checker<'a> {
    pub(crate) fn apply_refinements(&mut self, condition: &Expr, truthy: bool) {
        let mut out = Vec::new();
        self.refinements(condition, truthy, &mut out);
        self.refine_all(&out);
    }

    pub(crate) fn refine_all(&mut self, refined: &[(Subject, TypeId)]) {
        for (subject, ty) in refined {
            match subject {
                Subject::Local(decl) => self.refine_decl(*decl, *ty),
                Subject::Path(decl, path, _) => self.refine_path(*decl, path, Some(*ty)),
            }
        }
    }

    pub(crate) fn enter_loop(&self) -> LoopEntry {
        LoopEntry {
            scope: self.scope.clone(),
            first_write: self.writes.len(),
        }
    }

    pub(crate) fn loop_exit(
        &mut self,
        entry: &LoopEntry,
        body: &Block,
        condition: &Expr,
        truthy: bool,
    ) -> Vec<(Subject, TypeId)> {
        let mut tested = Tested {
            checker: self,
            subjects: Vec::new(),
        };
        walk_expr(&mut tested, condition);
        let subjects = tested.subjects;
        if subjects.is_empty() || breaks(body) {
            return Vec::new();
        }
        let mut before = entry.scope.clone();
        for (decl, path) in &self.writes[entry.first_write..] {
            if path.is_empty() {
                let name = self.decls[decl.0 as usize].name.clone();
                before = before.push(name, *decl, None);
            }
            before = before.push_path(*decl, path, None);
        }
        let mut known = Vec::new();
        for subject in subjects {
            let ty = match &subject {
                Subject::Local(decl) => Some(self.local_before(&before, *decl)),
                Subject::Path(decl, path, _) => self.path_before(&before, *decl, path),
            };
            known.extend(ty.map(|ty| (subject, ty)));
        }
        let mut out = Vec::new();
        self.within(&known, |checker| {
            checker.refinements(condition, truthy, &mut out)
        });
        out.retain(|(subject, ty)| {
            let (Subject::Local(decl) | Subject::Path(decl, ..)) = subject;
            let name = &self.decls[decl.0 as usize].name;
            let outside = entry
                .scope
                .lookup(name)
                .is_some_and(|(found, _)| found == *decl);
            outside && !self.never_truthy(*ty)
        });
        out
    }

    fn local_before(&mut self, before: &Scope, decl: DeclId) -> TypeId {
        match before.refined(decl) {
            Some(ty) if !self.never_truthy(ty) => ty,
            _ => self.decls[decl.0 as usize].ty,
        }
    }

    fn path_before(&mut self, before: &Scope, decl: DeclId, path: &str) -> Option<TypeId> {
        let mut ty = self.local_before(before, decl);
        let mut end = 0;
        for name in path.split('.') {
            end += name.len();
            ty = match before.path_refined(decl, &path[..end]) {
                Some(refined) if !self.never_truthy(refined) => refined,
                _ => self.lookup_member(ty, name)?.ty,
            };
            end += 1;
        }
        Some(ty)
    }

    fn never_truthy(&mut self, ty: TypeId) -> bool {
        self.store.without_nil(ty, true) == NEVER
    }

    fn local_of(&self, expr: &Expr) -> Option<Subject> {
        match &expr.kind {
            ExprKind::Name(name) => self
                .scope
                .lookup(&name.text)
                .map(|(decl, _)| Subject::Local(decl)),
            ExprKind::Paren(inner) => self.local_of(inner),
            ExprKind::Member { .. } => self
                .path_of(expr)
                .map(|(decl, path)| Subject::Path(decl, path, expr.id)),
            _ => None,
        }
    }

    fn subject_type(&self, subject: &Subject) -> TypeId {
        match subject {
            Subject::Local(decl) => self.decl_type(*decl),
            Subject::Path(decl, path, expr) => self
                .scope
                .path_refined(*decl, path)
                .unwrap_or(self.expr_types.get(expr.0 as usize).copied().unwrap_or(ANY)),
        }
    }

    fn refinements(&mut self, condition: &Expr, truthy: bool, out: &mut Vec<(Subject, TypeId)>) {
        match &condition.kind {
            ExprKind::Name(_) | ExprKind::Paren(_) | ExprKind::Member { .. }
                if self.local_of(condition).is_some() =>
            {
                if let ExprKind::Paren(inner) = &condition.kind
                    && !matches!(inner.kind, ExprKind::Name(_) | ExprKind::Member { .. })
                {
                    self.refinements(inner, truthy, out);
                    return;
                }
                let decl = self.local_of(condition).expect("checked");
                let current = self.subject_type(&decl);
                let refined = if truthy {
                    self.store.without_nil(current, true)
                } else {
                    self.falsy_only(current)
                };
                if refined != NEVER {
                    out.push((decl, refined));
                }
                if let ExprKind::Member { object, name } = &condition.kind {
                    self.discriminate(object, &name.text, out, |checker, field| {
                        let part = if truthy {
                            checker.store.without_nil(field, true)
                        } else {
                            checker.falsy_only(field)
                        };
                        part != NEVER
                    });
                }
            }
            ExprKind::Paren(inner) => self.refinements(inner, truthy, out),
            ExprKind::Unary {
                op: UnaryOp::Not,
                operand,
            } => self.refinements(operand, !truthy, out),
            ExprKind::Binary { op, left, right } => match (op, truthy) {
                (BinaryOp::And, true) | (BinaryOp::Or, false) => {
                    self.refinements(left, truthy, out);
                    let mut after = Vec::new();
                    self.within(out, |checker| {
                        checker.refinements(right, truthy, &mut after)
                    });
                    out.extend(after);
                }
                (BinaryOp::Or, true) | (BinaryOp::And, false) => {
                    let mut first = Vec::new();
                    self.refinements(left, truthy, &mut first);
                    let mut otherwise = Vec::new();
                    self.refinements(left, !truthy, &mut otherwise);
                    let mut second = Vec::new();
                    self.within(&otherwise, |checker| {
                        checker.refinements(right, truthy, &mut second)
                    });
                    for (subject, ty) in first {
                        let Some((_, other)) = second
                            .iter()
                            .rev()
                            .find(|(candidate, _)| same_subject(candidate, &subject))
                        else {
                            continue;
                        };
                        let joined = self.store.union(vec![ty, *other]);
                        out.push((subject, joined));
                    }
                }
                (BinaryOp::Equal | BinaryOp::NotEqual, _) => {
                    let equal = (*op == BinaryOp::Equal) == truthy;
                    self.equality_refinement(left, right, equal, out);
                }
                _ => {}
            },
            ExprKind::Call {
                callee,
                method: Some(method),
                args,
                ..
            } if method.text == "IsA" => {
                let (Some(decl), Some(ExprKind::String(class))) =
                    (self.local_of(callee), args.first().map(|arg| &arg.kind))
                else {
                    return;
                };
                let Some(class_id) = self.env.class_named(class) else {
                    return;
                };
                if !truthy {
                    return;
                }
                let current = self.subject_type(&decl);
                let refined = self.narrow_to_class(current, class_id);
                out.push((decl, refined));
            }
            _ => {}
        }
    }

    fn within(&mut self, refined: &[(Subject, TypeId)], work: impl FnOnce(&mut Self)) {
        let saved = self.scope.clone();
        self.refine_all(refined);
        work(self);
        self.scope = saved;
    }

    fn discriminate(
        &mut self,
        object: &Expr,
        field: &str,
        out: &mut Vec<(Subject, TypeId)>,
        keep: impl Fn(&mut Self, TypeId) -> bool,
    ) {
        let Some(parent) = self.local_of(object) else {
            return;
        };
        let current = self.subject_type(&parent);
        let parts: Vec<TypeId> = match self.store.get(current) {
            Type::Union(parts) => parts.to_vec(),
            Type::Table(table) if !table.unsealed => vec![current],
            _ => return,
        };
        let kept: Vec<TypeId> = parts
            .into_iter()
            .filter(|part| {
                let field_type = match self.store.get(*part) {
                    Type::Table(table) if table.unsealed => return true,
                    Type::Table(table) => match (table.props.get(field), table.indexer) {
                        (Some(prop), _) => prop.ty,
                        (None, Some((key, value)))
                            if matches!(
                                self.store.get(key),
                                Type::String | Type::Any | Type::Unknown
                            ) =>
                        {
                            value
                        }
                        (None, _) if table.metatable.is_some() => return true,
                        (None, _) => NIL,
                    },
                    Type::Nil => return false,
                    _ => return true,
                };
                keep(self, field_type)
            })
            .collect();
        let narrowed = self.store.union(kept);
        if narrowed != current {
            out.push((parent, narrowed));
        }
    }

    fn falsy_only(&mut self, ty: TypeId) -> TypeId {
        match self.store.get(ty).clone() {
            Type::Nil => NIL,
            Type::Boolean | Type::BooleanLiteral(false) => FALSE,
            Type::Any | Type::Unknown | Type::Error => ty,
            Type::Union(types) => {
                let parts: Vec<TypeId> = types
                    .iter()
                    .map(|&part| self.falsy_only(part))
                    .filter(|part| *part != NEVER)
                    .collect();
                self.store.union(parts)
            }
            _ => NEVER,
        }
    }

    fn equality_refinement(
        &mut self,
        left: &Expr,
        right: &Expr,
        equal: bool,
        out: &mut Vec<(Subject, TypeId)>,
    ) {
        for (subject, other) in [(left, right), (right, left)] {
            if let Some(decl) = self.local_of(subject)
                && matches!(other.kind, ExprKind::Nil)
            {
                let current = self.subject_type(&decl);
                let refined = if equal {
                    NIL
                } else {
                    self.store.without_nil(current, false)
                };
                if refined != NEVER {
                    out.push((decl, refined));
                }
                return;
            }
        }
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
            let ExprKind::Name(function) = &callee.kind else {
                continue;
            };
            if !matches!(function.text.as_str(), "typeof" | "type") {
                continue;
            }
            let Some(decl) = args.first().and_then(|arg| self.local_of(arg)) else {
                continue;
            };
            let current = self.subject_type(&decl);
            let refined = self.narrow_by_tag(current, tag, equal, function.text == "typeof");
            if refined != NEVER {
                out.push((decl, refined));
            }
            return;
        }
        for (subject, other) in [(left, right), (right, left)] {
            let literal = match &other.kind {
                ExprKind::String(text) => Some(Type::StringLiteral(text.clone())),
                ExprKind::True => Some(Type::BooleanLiteral(true)),
                ExprKind::False => Some(Type::BooleanLiteral(false)),
                _ => None,
            };
            let (Some(decl), Some(literal)) = (self.local_of(subject), literal) else {
                continue;
            };
            let literal = match literal {
                Type::StringLiteral(text) => self.store.string_literal(&text),
                Type::BooleanLiteral(true) => TRUE,
                _ => FALSE,
            };
            if let ExprKind::Member { object, name } = &subject.kind {
                let wanted = self.store.get(literal).clone();
                self.discriminate(object, &name.text, out, |checker, field| {
                    if equal {
                        checker.loosely_assignable(literal, field)
                    } else {
                        *checker.store.get(field) != wanted
                    }
                });
            }
            let current = self.subject_type(&decl);
            if equal && matches!(self.store.get(current), Type::Unknown | Type::Any) {
                out.push((decl, literal));
                return;
            }
            let Type::Union(parts) = self.store.get(current).clone() else {
                if equal && self.loosely_assignable(literal, current) {
                    out.push((decl, literal));
                } else if !equal && *self.store.get(current) == *self.store.get(literal) {
                    out.push((decl, NEVER));
                }
                return;
            };
            if equal {
                out.push((decl, literal));
            } else {
                let wanted = self.store.get(literal).clone();
                let kept: Vec<TypeId> = parts
                    .iter()
                    .copied()
                    .filter(|part| *self.store.get(*part) != wanted)
                    .map(|part| match (self.store.get(part), &wanted) {
                        (Type::Boolean, Type::BooleanLiteral(value)) => {
                            if *value {
                                FALSE
                            } else {
                                TRUE
                            }
                        }
                        _ => part,
                    })
                    .collect();
                let rest = if kept.is_empty() {
                    NEVER
                } else {
                    self.store.union(kept)
                };
                out.push((decl, rest));
            }
            return;
        }
    }

    fn narrow_by_tag(&mut self, ty: TypeId, tag: &str, equal: bool, typeof_: bool) -> TypeId {
        let tag_type = |checker: &mut Self| -> Option<TypeId> {
            Some(match tag {
                "string" => STRING,
                "number" => NUMBER,
                "boolean" => BOOLEAN,
                "nil" => NIL,
                "thread" => THREAD,
                "buffer" => BUFFER,
                "integer" => INTEGER,
                "vector" => VECTOR,
                "function" => checker.store.function(FunctionType {
                    vararg: Some(UNKNOWN),
                    returns: Pack {
                        head: Vec::new(),
                        tail: Some(Tail::Variadic(UNKNOWN)),
                    },
                    ..FunctionType::default()
                }),
                "table" => checker.store.table(TableType {
                    indexer: Some((UNKNOWN, UNKNOWN)),
                    ..TableType::default()
                }),
                other if typeof_ => {
                    if let Some(alias) = checker.env.aliases.get(other).cloned() {
                        let mut bindings = unify::Bindings::default();
                        for (id, _) in &alias.generics {
                            bindings.types.insert(*id, UNKNOWN);
                        }
                        for (id, _) in &alias.packs {
                            bindings.packs.insert(
                                *id,
                                Pack {
                                    head: Vec::new(),
                                    tail: Some(Tail::Variadic(UNKNOWN)),
                                },
                            );
                        }
                        checker.substitute(alias.body, &bindings)
                    } else {
                        checker.env.class_type(checker.env.class_named(other)?)
                    }
                }
                _ => return None,
            })
        };
        let parts: Vec<TypeId> = match self.store.get(ty) {
            Type::Union(types) => types.to_vec(),
            Type::Any | Type::Unknown | Type::Error => {
                return if equal {
                    tag_type(self).unwrap_or(ty)
                } else {
                    ty
                };
            }
            _ => vec![ty],
        };
        let kept: Vec<TypeId> = parts
            .into_iter()
            .filter(|part| self.matches_tag(*part, tag, typeof_) == equal)
            .collect();
        if kept.is_empty() && equal {
            return tag_type(self).unwrap_or(ty);
        }
        self.store.union(kept)
    }

    pub(crate) fn matches_tag(&self, ty: TypeId, tag: &str, typeof_: bool) -> bool {
        match self.store.get(ty) {
            Type::String | Type::StringLiteral(_) => tag == "string",
            Type::Number => tag == "number",
            Type::Boolean | Type::BooleanLiteral(_) => tag == "boolean",
            Type::Nil => tag == "nil",
            Type::Thread => tag == "thread",
            Type::Buffer => tag == "buffer",
            Type::Integer => tag == "integer",
            Type::Vector => tag == "vector",
            Type::Function(_) => tag == "function",
            Type::Table(_) => tag == "table",
            Type::Instance(_) => {
                if typeof_ {
                    tag == "Instance"
                } else {
                    tag == "userdata"
                }
            }
            Type::Class(class) => {
                let env = self.env.as_ref();
                if typeof_ {
                    if env.is_instance_class(*class) {
                        tag == "Instance"
                    } else {
                        env.class(*class).name == tag
                            || (env.class(*class).kind == ClassKind::EnumItem && tag == "EnumItem")
                    }
                } else {
                    tag == "userdata"
                }
            }
            _ => true,
        }
    }

    fn narrow_to_class(&mut self, ty: TypeId, class: ClassId) -> TypeId {
        let fits = |checker: &Self, part: TypeId| -> Option<bool> {
            let env = checker.env.as_ref();
            match checker.store.get(part) {
                Type::Instance(node) => {
                    let entry = checker.tree.get(*node)?;
                    let own = env.class_named(&entry.class)?;
                    Some(env.is_a(own, class))
                }
                Type::Class(own) => Some(env.is_a(*own, class)),
                _ => None,
            }
        };
        let parts: Vec<TypeId> = match self.store.get(ty) {
            Type::Union(types) => types.to_vec(),
            _ => vec![ty],
        };
        let kept: Vec<TypeId> = parts
            .iter()
            .copied()
            .filter(|part| fits(self, *part) == Some(true))
            .collect();
        if kept.is_empty() {
            if parts
                .iter()
                .all(|part| matches!(self.store.get(*part), Type::Table(_)))
            {
                return ty;
            }
            return self.env.class_type(class);
        }
        self.store.union(kept)
    }
}

fn same_subject(a: &Subject, b: &Subject) -> bool {
    match (a, b) {
        (Subject::Local(a), Subject::Local(b)) => a == b,
        (Subject::Path(a, path_a, _), Subject::Path(b, path_b, _)) => a == b && path_a == path_b,
        _ => false,
    }
}

struct Tested<'c, 'a> {
    checker: &'c Checker<'a>,
    subjects: Vec<Subject>,
}

impl Visitor for Tested<'_, '_> {
    fn expr(&mut self, expr: &Expr) -> bool {
        if matches!(expr.kind, ExprKind::Name(_) | ExprKind::Member { .. }) {
            self.subjects.extend(self.checker.local_of(expr));
        }
        true
    }

    fn function(&mut self, _body: &FunctionBody) -> bool {
        false
    }
}

fn breaks(body: &Block) -> bool {
    struct Breaks(bool);
    impl Visitor for Breaks {
        fn expr(&mut self, _expr: &Expr) -> bool {
            false
        }
        fn function(&mut self, _body: &FunctionBody) -> bool {
            false
        }
        fn stat(&mut self, stat: &Stat) -> bool {
            self.0 |= matches!(stat.kind, StatKind::Break);
            !matches!(
                stat.kind,
                StatKind::While { .. }
                    | StatKind::Repeat { .. }
                    | StatKind::NumericFor { .. }
                    | StatKind::GenericFor { .. }
            )
        }
    }
    let mut found = Breaks(false);
    walk_block(&mut found, body);
    found.0
}
