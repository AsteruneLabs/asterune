use super::*;

#[derive(Clone, Debug, Default)]
pub(crate) struct Bindings {
    pub types: FxHashMap<GenericId, TypeId>,
    pub packs: FxHashMap<GenericId, Pack>,
    pub preserve_literals: bool,
    pub flexible: FxHashSet<GenericId>,
}

impl Bindings {
    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.packs.is_empty()
    }
}

impl<'a> Checker<'a> {
    pub(crate) fn instantiate_argument(&mut self, ty: TypeId, bindings: &mut Bindings) -> TypeId {
        let Some(function) = self.store.function_arc(ty) else {
            return ty;
        };
        if function.generics.is_empty() {
            return ty;
        }
        let mut fresh = Bindings::default();
        for (id, name) in &function.generics {
            let made = self.fresh_generic();
            let generic = self.store.add(Type::Generic(made, name.clone()));
            fresh.types.insert(*id, generic);
            bindings.flexible.insert(made);
        }
        self.substitute(ty, &fresh)
    }
}

impl<'a> Checker<'a> {
    pub(crate) fn unify(&mut self, param: TypeId, arg: TypeId, bindings: &mut Bindings) {
        if param == arg {
            return;
        }
        if !matches!(
            self.store.get(param),
            Type::Generic(..) | Type::Union(_) | Type::Table(_) | Type::Function(_)
        ) {
            return;
        }
        let mut seen = std::mem::take(&mut self.unify_seen);
        seen.clear();
        self.unify_depth(param, arg, bindings, 0, false, &mut seen);
        self.unify_seen = seen;
    }

    fn unify_depth(
        &mut self,
        param: TypeId,
        arg: TypeId,
        bindings: &mut Bindings,
        depth: u32,
        inside: bool,
        seen: &mut FxHashSet<(TypeId, TypeId)>,
    ) {
        if depth > 16 || param == arg || !seen.insert((param, arg)) {
            return;
        }
        match (self.store.get(param).clone(), self.store.get(arg).clone()) {
            (Type::Generic(id, _), _) => {
                let arg = if bindings.preserve_literals
                    || inside
                    || matches!(self.store.get(arg), Type::Union(_))
                {
                    arg
                } else {
                    self.store.widen(arg)
                };
                match bindings.types.get(&id).copied() {
                    Some(existing) if existing != arg && !bindings.flexible.is_empty() => {
                        let mut inner = Bindings::default();
                        self.unify_depth(existing, arg, &mut inner, depth + 1, inside, seen);
                        for (generic, ty) in inner.types {
                            if bindings.flexible.contains(&generic) {
                                bindings.types.entry(generic).or_insert(ty);
                            }
                        }
                    }
                    Some(existing) if existing != arg => {
                        if !self.loosely_assignable(arg, existing)
                            && self.loosely_assignable(existing, arg)
                        {
                            bindings.types.insert(id, arg);
                        } else if matches!(self.store.get(existing), Type::Nil) {
                            let merged = self.store.union(vec![existing, arg]);
                            bindings.types.insert(id, merged);
                        }
                    }
                    Some(_) => {}
                    None => {
                        bindings.types.insert(id, arg);
                    }
                }
            }
            (Type::Union(parts), _) => {
                let generics: Vec<TypeId> = parts
                    .iter()
                    .copied()
                    .filter(|part| !matches!(self.store.get(*part), Type::Nil))
                    .collect();
                if generics.len() == 1 {
                    let arg = self.store.without_nil(arg, false);
                    self.unify_depth(generics[0], arg, bindings, depth + 1, inside, seen);
                    return;
                }
                let given: Vec<TypeId> = match self.store.get(arg) {
                    Type::Union(given) => given.to_vec(),
                    _ => vec![arg],
                };
                let bare: Vec<TypeId> = generics
                    .iter()
                    .copied()
                    .filter(|want| matches!(self.store.get(*want), Type::Generic(..)))
                    .collect();
                let mut to_bare: Vec<TypeId> = Vec::new();
                let wants_nil = parts
                    .iter()
                    .any(|part| matches!(self.store.get(*part), Type::Nil));
                for part in given {
                    if matches!(self.store.get(part), Type::Nil) {
                        if !wants_nil && bare.len() == 1 {
                            to_bare.push(part);
                        }
                        continue;
                    }
                    let given_function = matches!(self.store.get(part), Type::Function(_));
                    let matching: Vec<TypeId> = generics
                        .iter()
                        .copied()
                        .filter(|want| {
                            self.same_shape(*want, part)
                                || (given_function
                                    && matches!(self.store.get(*want), Type::Function(_)))
                        })
                        .collect();
                    if matching.is_empty() && bare.len() == 1 {
                        to_bare.push(part);
                        continue;
                    }
                    if let [want] = matching.as_slice() {
                        self.unify_depth(*want, part, bindings, depth + 1, inside, seen);
                    }
                }
                if let ([want], false) = (bare.as_slice(), to_bare.is_empty()) {
                    let reached = self.store.union(to_bare);
                    self.unify_depth(*want, reached, bindings, depth + 1, inside, seen);
                }
            }
            (Type::Table(_), Type::Union(given)) => {
                let matching: Vec<TypeId> = given
                    .iter()
                    .copied()
                    .filter(|part| self.same_shape(param, *part))
                    .collect();
                if let [part] = matching.as_slice() {
                    self.unify_depth(param, *part, bindings, depth + 1, inside, seen);
                }
            }
            (Type::Table(want), Type::Table(have)) => {
                if let Some((key, value)) = want.indexer {
                    match have.indexer {
                        Some((have_key, have_value)) => {
                            self.unify_depth(key, have_key, bindings, depth + 1, true, seen);
                            self.unify_depth(value, have_value, bindings, depth + 1, true, seen);
                        }
                        None if !have.props.is_empty() => {
                            let values: Vec<TypeId> =
                                have.props.values().map(|prop| prop.ty).collect();
                            let value_ty = self.store.union(values);
                            self.unify_depth(key, STRING, bindings, depth + 1, true, seen);
                            self.unify_depth(value, value_ty, bindings, depth + 1, true, seen);
                        }
                        None => {}
                    }
                }
                for (name, prop) in &want.props {
                    if let Some(have) = have.props.get(name) {
                        self.unify_depth(prop.ty, have.ty, bindings, depth + 1, true, seen);
                    }
                }
            }
            (Type::Function(want), Type::Function(have)) => {
                for (want_param, have_param) in want.params.iter().zip(&have.params) {
                    self.unify_depth(
                        want_param.ty,
                        have_param.ty,
                        bindings,
                        depth + 1,
                        true,
                        seen,
                    );
                }
                if let Some((id, _)) = &want.vararg_pack
                    && !bindings.packs.contains_key(id)
                {
                    let rest = Pack {
                        head: have
                            .params
                            .iter()
                            .skip(want.params.len())
                            .map(|param| param.ty)
                            .collect(),
                        tail: match (&have.vararg, &have.vararg_pack) {
                            (_, Some((pack, name))) => Some(Tail::Generic(*pack, name.clone())),
                            (Some(vararg), None) => Some(Tail::Variadic(*vararg)),
                            (None, None) => None,
                        },
                    };
                    bindings.packs.insert(*id, rest);
                }
                let returns = self.function_returns(arg, &have);
                for (index, want_return) in want.returns.head.iter().enumerate() {
                    let have_return = returns.at(index, &mut self.store);
                    self.unify_depth(*want_return, have_return, bindings, depth + 1, true, seen);
                }
                if let Some(Tail::Generic(id, _)) = &want.returns.tail
                    && !bindings.packs.contains_key(id)
                {
                    let rest = Pack {
                        head: returns
                            .head
                            .iter()
                            .skip(want.returns.head.len())
                            .copied()
                            .collect(),
                        tail: returns.tail.clone(),
                    };
                    bindings.packs.insert(*id, rest);
                }
            }
            _ => {}
        }
    }

    fn same_shape(&self, want: TypeId, have: TypeId) -> bool {
        let (Some(want), Some(have)) = (self.store.table_ref(want), self.store.table_ref(have))
        else {
            return false;
        };
        let literal = |ty: TypeId| match self.store.get(ty) {
            Type::StringLiteral(_) | Type::BooleanLiteral(_) => Some(self.store.get(ty).clone()),
            _ => None,
        };
        let mut tagged = false;
        for (name, prop) in &want.props {
            if let Some(tag) = literal(prop.ty) {
                tagged = true;
                let given = have.props.get(name).and_then(|prop| literal(prop.ty));
                if given != Some(tag) {
                    return false;
                }
            }
        }
        tagged || want.props.keys().eq(have.props.keys())
    }

    pub(crate) fn is_result(&self, ty: TypeId) -> bool {
        let Type::Union(parts) = self.store.get(ty) else {
            return false;
        };
        let tags: Vec<Option<bool>> = parts
            .iter()
            .map(|part| {
                let prop = self.store.table_ref(*part)?.props.get("ok")?;
                match self.store.get(prop.ty) {
                    Type::BooleanLiteral(value) => Some(*value),
                    _ => None,
                }
            })
            .collect();
        tags.len() >= 2
            && tags.iter().all(Option::is_some)
            && tags.contains(&Some(true))
            && tags.contains(&Some(false))
    }

    pub(crate) fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
            .count()
    }

    pub(crate) fn expect_assignable(&mut self, value: TypeId, target: TypeId, span: Span) {
        if self.mode != Mode::Strict || self.defining || self.elaborated.contains(&span) {
            return;
        }
        let errors = self.error_count();
        if !self.loosely_assignable(value, target) {
            if self.error_count() > errors {
                return;
            }
            let span = self.misfit_field(value, target, span).unwrap_or(span);
            let (mut shown, mut wanted) = (self.display(value), self.display(target));
            if shown == wanted {
                shown = crate::display::display_expanded(&self.store, &self.env, self.tree, value);
                wanted =
                    crate::display::display_expanded(&self.store, &self.env, self.tree, target);
            }
            let mut message = format!("Type '{shown}' could not be converted into '{wanted}'");
            if let Some(reason) = self.mismatch_reason(value, target, 0) {
                message.push_str(": ");
                message.push_str(&reason);
            }
            self.report(span, Severity::Error, "type-mismatch", message);
        }
    }

    fn misfit_field(&mut self, value: TypeId, target: TypeId, span: Span) -> Option<Span> {
        let fields = self.literal_fields.get(&span)?.clone();
        let target = match self.store.get(target).clone() {
            Type::Union(parts) => match parts
                .iter()
                .filter(|part| **part != NIL)
                .collect::<Vec<_>>()[..]
            {
                [only] => *only,
                _ => return None,
            },
            Type::Intersection(parts) => self.merged_tables(&parts)?,
            _ => target,
        };
        let have = self.store.table_arc(value)?;
        let want = self.store.table_arc(target)?;
        want.props.iter().find_map(|(name, prop)| {
            let given = have.props.get(name)?;
            if self.loosely_assignable(given.ty, prop.ty) {
                return None;
            }
            fields
                .iter()
                .find(|(field, _)| field == name)
                .map(|(_, at)| *at)
        })
    }

    fn mismatch_reason(&mut self, value: TypeId, target: TypeId, depth: u32) -> Option<String> {
        if depth > 3 {
            return None;
        }
        if let Type::Union(parts) = self.store.get(target).clone() {
            let rest: Vec<TypeId> = parts.iter().copied().filter(|part| *part != NIL).collect();
            if let [only] = rest.as_slice() {
                return self.mismatch_reason(value, *only, depth);
            }
            let tagged: Vec<TypeId> = rest
                .iter()
                .copied()
                .filter(|part| self.shares_tags(value, *part))
                .collect();
            return match tagged.as_slice() {
                [only] => self.mismatch_reason(value, *only, depth),
                _ => None,
            };
        }
        if let (Type::Function(have), Type::Function(want)) = (
            self.store.get(value).clone(),
            self.store.get(target).clone(),
        ) {
            return self.function_mismatch(&have, &want, depth);
        }
        let value = match self.store.get(value).clone() {
            Type::Intersection(parts) => self.merged_tables(&parts)?,
            _ => value,
        };
        let target = match self.store.get(target).clone() {
            Type::Intersection(parts) => self.merged_tables(&parts)?,
            _ => target,
        };
        let have = self.store.table_arc(value)?;
        let want = self.store.table_arc(target)?;
        for (name, prop) in &want.props {
            match have.props.get(name) {
                None if self.loosely_assignable(NIL, prop.ty) => {}
                None => return Some(format!("it has no '{name}'")),
                Some(given) if !self.loosely_assignable(given.ty, prop.ty) => {
                    let detail = match self.mismatch_reason(given.ty, prop.ty, depth + 1) {
                        Some(inner) => format!(" ({inner})"),
                        None => String::new(),
                    };
                    return Some(format!(
                        "its '{name}' is '{}', not '{}'{detail}",
                        self.display(given.ty),
                        self.display(prop.ty)
                    ));
                }
                Some(_) => {}
            }
        }
        None
    }

    fn shares_tags(&mut self, value: TypeId, variant: TypeId) -> bool {
        let value = match self.store.get(value).clone() {
            Type::Intersection(parts) => match self.merged_tables(&parts) {
                Some(merged) => merged,
                None => return false,
            },
            _ => value,
        };
        let (Some(have), Some(want)) = (self.store.table_arc(value), self.store.table_arc(variant))
        else {
            return false;
        };
        let mut tags = 0;
        for (name, prop) in &want.props {
            let wanted = self.store.get(prop.ty).clone();
            if !matches!(wanted, Type::StringLiteral(_) | Type::BooleanLiteral(_)) {
                continue;
            }
            match have.props.get(name) {
                Some(given) if *self.store.get(given.ty) == wanted => tags += 1,
                _ => return false,
            }
        }
        tags > 0
    }

    fn function_mismatch(
        &mut self,
        have: &crate::types::FunctionType,
        want: &crate::types::FunctionType,
        depth: u32,
    ) -> Option<String> {
        for (index, wanted) in want.params.iter().enumerate() {
            let Some(taken) = have.params.get(index) else {
                break;
            };
            if !self.loosely_assignable(wanted.ty, taken.ty) {
                let name = match &taken.name {
                    Some(name) => format!("'{name}'"),
                    None => format!("{}", index + 1),
                };
                let detail = match self.mismatch_reason(wanted.ty, taken.ty, depth + 1) {
                    Some(inner) => format!(" ({inner})"),
                    None => String::new(),
                };
                return Some(format!(
                    "its parameter {name} takes '{}', not '{}'{detail}",
                    self.display(taken.ty),
                    self.display(wanted.ty)
                ));
            }
        }
        for (index, wanted) in want.returns.head.iter().enumerate() {
            let Some(given) = have.returns.head.get(index) else {
                break;
            };
            if !self.loosely_assignable(*given, *wanted) {
                let detail = match self.mismatch_reason(*given, *wanted, depth + 1) {
                    Some(inner) => format!(" ({inner})"),
                    None => String::new(),
                };
                return Some(format!(
                    "its result {} is '{}', not '{}'{detail}",
                    index + 1,
                    self.display(*given),
                    self.display(*wanted)
                ));
            }
        }
        None
    }

    pub(crate) fn loosely_assignable(&mut self, value: TypeId, target: TypeId) -> bool {
        let mut seen = std::mem::take(&mut self.assignable_seen);
        seen.clear();
        let result = self.assignable(value, target, 0, &mut seen);
        self.assignable_seen = seen;
        result
    }

    pub(crate) fn is_subtype_cheap(&self, value: TypeId, target: TypeId) -> bool {
        match (self.store.get(value), self.store.get(target)) {
            (Type::Class(a), Type::Class(b)) => self.env.is_a(*a, *b),
            (Type::Instance(_), Type::Class(_)) => true,
            _ => false,
        }
    }

    fn function_assignable(
        &mut self,
        value: TypeId,
        have: &FunctionType,
        want: &FunctionType,
        depth: u32,
        seen: &mut FxHashMap<(TypeId, TypeId), Option<bool>>,
    ) -> bool {
        if !have.generics.is_empty()
            || !want.generics.is_empty()
            || !have.generic_packs.is_empty()
            || !want.generic_packs.is_empty()
        {
            return true;
        }
        let count = have.params.len().max(want.params.len());
        for index in 0..count {
            if index >= want.params.len() && want.vararg_pack.is_some() {
                break;
            }
            let wanted = want.params.get(index).map(|param| param.ty).or(want.vararg);
            let given = have.params.get(index).map(|param| param.ty).or(have.vararg);
            let is_self = index == 0
                && (have.method
                    || want.method
                    || have.params.first().and_then(|param| param.name.as_deref()) == Some("self"));
            match (wanted, given) {
                (Some(wanted), Some(given)) if is_self => {
                    if !self.assignable(wanted, given, depth + 1, seen)
                        && !self.assignable(given, wanted, depth + 1, seen)
                    {
                        return false;
                    }
                }
                (Some(wanted), Some(given)) => {
                    if !self.assignable(wanted, given, depth + 1, seen) {
                        return false;
                    }
                }
                (None, Some(given)) => {
                    if index < have.params.len() && !self.store.admits_nil(given) {
                        return false;
                    }
                }
                (Some(_), None) | (None, None) => {}
            }
        }
        if want
            .returns
            .tail
            .as_ref()
            .is_some_and(|tail| matches!(tail, Tail::Generic(..)))
        {
            return true;
        }
        let returns = self.function_returns(value, have);
        if matches!(returns.tail, Some(Tail::Generic(..))) {
            return true;
        }
        for (index, wanted) in want.returns.head.iter().enumerate() {
            let given = match (returns.head.get(index), &returns.tail) {
                (Some(given), _) => *given,
                (None, Some(Tail::Variadic(rest))) => self.store.make_optional(*rest),
                _ => NIL,
            };
            if !self.assignable(given, *wanted, depth + 1, seen) {
                return false;
            }
        }
        if let Some(Tail::Variadic(rest)) = &want.returns.tail {
            for given in returns.head.iter().skip(want.returns.head.len()) {
                if !self.assignable(*given, *rest, depth + 1, seen) {
                    return false;
                }
            }
        }
        true
    }

    fn merged_tables(&mut self, parts: &[TypeId]) -> Option<TypeId> {
        let mut merged = TableType::default();
        for part in parts {
            let table = self.store.table_arc(*part)?;
            if table.metatable.is_some() || table.indexer.is_some() {
                return None;
            }
            for (name, prop) in &table.props {
                match merged.props.get_mut(name) {
                    Some(existing) => {
                        existing.ty = self.store.intersection(vec![existing.ty, prop.ty]);
                        existing.read_only &= prop.read_only;
                    }
                    None => {
                        merged.props.insert(name.clone(), prop.clone());
                    }
                }
            }
        }
        Some(self.store.table(merged))
    }

    fn assignable(
        &mut self,
        value: TypeId,
        target: TypeId,
        depth: u32,
        seen: &mut FxHashMap<(TypeId, TypeId), Option<bool>>,
    ) -> bool {
        if value == target || depth > 12 {
            return true;
        }
        match (self.store.get(value), self.store.get(target)) {
            (_, Type::Any | Type::Unknown | Type::Error | Type::Pending)
            | (Type::Any | Type::Error | Type::Pending | Type::Never, _) => return true,
            (Type::Generic(a, _), Type::Generic(b, _)) => return a == b,
            (Type::Unknown, _) => return false,
            (
                Type::Union(_)
                | Type::Intersection(_)
                | Type::Opaque(_)
                | Type::Function(_)
                | Type::Table(_),
                _,
            )
            | (
                _,
                Type::Union(_)
                | Type::Intersection(_)
                | Type::Opaque(_)
                | Type::Function(_)
                | Type::Table(_),
            ) => {}
            (Type::Nil, Type::Nil)
            | (Type::Boolean, Type::Boolean)
            | (Type::Number, Type::Number)
            | (Type::String, Type::String)
            | (Type::Thread, Type::Thread)
            | (Type::Buffer, Type::Buffer)
            | (Type::Integer, Type::Integer)
            | (Type::Vector, Type::Vector)
            | (Type::BooleanLiteral(_), Type::Boolean)
            | (Type::StringLiteral(_), Type::String)
            | (Type::Class(_), Type::Instance(_)) => return true,
            (Type::BooleanLiteral(a), Type::BooleanLiteral(b)) => return a == b,
            (Type::StringLiteral(a), Type::StringLiteral(b)) => return a == b,
            (Type::Class(a), Type::Class(b)) => return self.env.is_a(*a, *b),
            (Type::Instance(node), Type::Class(b)) => {
                let class = self
                    .tree
                    .get(*node)
                    .and_then(|entry| self.env.class_named(&entry.class));
                return class.is_none_or(|class| self.env.is_a(class, *b));
            }
            (Type::Instance(a), Type::Instance(b)) => return a == b,
            _ => return false,
        }
        match seen.get(&(value, target)) {
            Some(Some(known)) => return *known,
            Some(None) => return true,
            None => {}
        }
        seen.insert((value, target), None);
        let result = self.assignable_uncached(value, target, depth, seen);
        seen.insert((value, target), Some(result));
        result
    }

    fn each_tag_fits(
        &mut self,
        value: TypeId,
        target: TypeId,
        depth: u32,
        seen: &mut FxHashMap<(TypeId, TypeId), Option<bool>>,
    ) -> bool {
        let Some(table) = self.store.table_arc(value) else {
            return false;
        };
        let tag = table
            .props
            .iter()
            .find_map(|(name, prop)| match self.store.get(prop.ty) {
                Type::Union(members)
                    if members.len() > 1
                        && members.iter().all(|member| {
                            matches!(
                                self.store.get(*member),
                                Type::StringLiteral(_) | Type::BooleanLiteral(_)
                            )
                        }) =>
                {
                    Some((name.clone(), members.clone()))
                }
                _ => None,
            });
        let Some((name, members)) = tag else {
            return false;
        };
        members.iter().copied().all(|member| {
            let mut one = (*table).clone();
            if let Some(prop) = one.props.get_mut(&name) {
                prop.ty = member;
            }
            let narrowed = self.store.table(one);
            self.assignable(narrowed, target, depth + 1, seen)
        })
    }

    fn assignable_uncached(
        &mut self,
        value: TypeId,
        target: TypeId,
        depth: u32,
        seen: &mut FxHashMap<(TypeId, TypeId), Option<bool>>,
    ) -> bool {
        let value_ty = self.store.get(value).clone();
        let target_ty = self.store.get(target).clone();
        match (&value_ty, &target_ty) {
            (Type::Union(parts), _) => parts
                .iter()
                .all(|&part| self.assignable(part, target, depth + 1, seen)),
            (_, Type::Union(parts)) => {
                parts
                    .iter()
                    .any(|&part| self.assignable(value, part, depth + 1, seen))
                    || self.each_tag_fits(value, target, depth, seen)
            }
            (_, Type::Intersection(parts)) => parts
                .iter()
                .all(|&part| self.assignable(value, part, depth + 1, seen)),
            (Type::Intersection(parts), _) => {
                if parts
                    .iter()
                    .any(|&part| self.assignable(part, target, depth + 1, seen))
                {
                    return true;
                }
                matches!(target_ty, Type::Table(_))
                    && match self.merged_tables(parts) {
                        Some(merged) => self.assignable(merged, target, depth + 1, seen),
                        None => false,
                    }
            }
            (Type::Opaque(a), Type::Opaque(b)) if a.def == b.def => true,
            (Type::Opaque(a), _) => {
                a.def.doc == self.doc && self.assignable(a.underlying, target, depth + 1, seen)
            }
            (_, Type::Opaque(b)) => {
                b.def.doc == self.doc && self.assignable(value, b.underlying, depth + 1, seen)
            }
            (Type::Function(have), Type::Function(want)) => {
                self.function_assignable(value, have, want, depth, seen)
            }
            (Type::Table(have), Type::Table(want)) => {
                for (name, prop) in &want.props {
                    match have.props.get(name) {
                        Some(found) => {
                            if found.read_only && !prop.read_only {
                                return false;
                            }
                            if !self.assignable(found.ty, prop.ty, depth + 1, seen) {
                                return false;
                            }
                        }
                        None => {
                            if self.store.admits_nil(prop.ty) || have.metatable.is_some() {
                                continue;
                            }
                            let Some((key, value)) = have.indexer else {
                                return false;
                            };
                            let name = self.store.string_literal(name);
                            if !self.assignable(name, key, depth + 1, seen)
                                || !self.assignable(value, prop.ty, depth + 1, seen)
                            {
                                return false;
                            }
                        }
                    }
                }
                if let (Some((_, want_value)), Some((_, have_value))) = (want.indexer, have.indexer)
                    && !self.assignable(have_value, want_value, depth + 1, seen)
                {
                    return false;
                }
                true
            }
            _ => false,
        }
    }
}
