use super::*;

const RECIPE_SETTINGS: &[&str] = &["Physics", "Size", "Color", "Material", "Transparency"];

impl<'a> Checker<'a> {
    pub(crate) fn component_handle_class(
        &self,
        arg: Option<&Expr>,
        ty: Option<TypeId>,
    ) -> Option<ClassId> {
        let ExprKind::Name(name) = &arg?.kind else {
            return None;
        };
        if self.scope.lookup(&name.text).is_some() {
            return None;
        }
        let Type::Class(class) = self.store.get(ty?) else {
            return None;
        };
        if self.env.class(*class).name != "Component" {
            return None;
        }
        let handle = self.env.class_named(&name.text)?;
        (self.env.class(handle).name != "Component").then_some(handle)
    }

    pub(crate) fn check_table_keys(
        &mut self,
        class: ClassId,
        table: &'a Expr,
        table_ty: Option<TypeId>,
        extra: &[&str],
    ) {
        let ExprKind::Table(fields) = &table.kind else {
            return;
        };
        let class_name = self.env.class(class).name.clone();
        for field in fields {
            let TableField::Named { name, value } = field else {
                continue;
            };
            if extra.contains(&name.text.as_str()) {
                let value_ty = table_ty
                    .and_then(|ty| self.store.table_ref(ty))
                    .and_then(|table| table.props.get(&name.text))
                    .map(|prop| prop.ty);
                self.check_setting(&name.text, value, value_ty);
                continue;
            }
            let Some((_, member)) = self.env.member(class, &name.text) else {
                let candidates: Vec<String> = self
                    .env
                    .members(class)
                    .into_iter()
                    .filter(|(_, _, member)| !member.read_only)
                    .map(|(_, name, _)| name.to_owned())
                    .chain(extra.iter().map(|name| (*name).to_owned()))
                    .collect();
                let hint = did_you_mean(&name.text, candidates.iter().map(String::as_str))
                    .map(|found| format!("; did you mean {found}?"))
                    .unwrap_or_default();
                self.report(
                    name.span,
                    Severity::Error,
                    "unknown-field",
                    format!(
                        "'{}' is not a valid member of {class_name}{hint}",
                        name.text
                    ),
                );
                continue;
            };
            let (member_ty, read_only) = (member.ty, member.read_only);
            if read_only {
                self.report(
                    name.span,
                    Severity::Error,
                    "read-only",
                    format!("'{}' of {class_name} is read-only", name.text),
                );
                continue;
            }
            let value_ty = table_ty
                .and_then(|ty| self.store.table_ref(ty))
                .and_then(|table| table.props.get(&name.text))
                .map(|prop| prop.ty);
            if let Some(value_ty) = value_ty {
                if self.enum_by_name(value, value_ty, member_ty) {
                    continue;
                }
                self.expect_assignable(value_ty, member_ty, value.span);
            }
        }
    }

    fn enum_by_name(&mut self, value: &Expr, value_ty: TypeId, target: TypeId) -> bool {
        if !matches!(
            self.store.get(value_ty),
            Type::String | Type::StringLiteral(_)
        ) {
            return false;
        }
        let Type::Class(class) = self.store.get(target) else {
            return false;
        };
        let class = self.env.class(*class);
        if class.kind != ClassKind::EnumItem {
            return false;
        }
        let Some(enum_name) = class.enum_name.clone() else {
            return false;
        };
        if let ExprKind::String(text) = &value.kind
            && let Some(items) = self.env.enum_type_class(&enum_name)
            && self.env.member(items, text).is_none()
        {
            self.report(
                value.span,
                Severity::Error,
                "type-mismatch",
                format!("'{text}' is not a valid item of Enum.{enum_name}"),
            );
        }
        true
    }

    fn check_setting(&mut self, name: &str, value: &Expr, value_ty: Option<TypeId>) {
        let Some(value_ty) = value_ty else {
            return;
        };
        if name == "Physics" {
            let known = ["Static", "Dynamic", "Kinematic"];
            match &value.kind {
                ExprKind::String(text) if !known.contains(&text.as_str()) => self.report(
                    value.span,
                    Severity::Error,
                    "type-mismatch",
                    format!("Physics is \"Static\", \"Dynamic\" or \"Kinematic\", not \"{text}\""),
                ),
                _ => self.expect_assignable(value_ty, crate::types::STRING, value.span),
            }
            return;
        }
        let target = match name {
            "Parent" => self
                .env
                .class_named("Instance")
                .map(|class| self.env.class_type(class))
                .map(|ty| self.store.make_optional(ty)),
            "Size" => self
                .env
                .class_named("Vector3")
                .map(|class| self.env.class_type(class)),
            "Color" => self
                .env
                .class_named("Color")
                .map(|class| self.env.class_type(class)),
            "Transparency" => Some(crate::types::NUMBER),
            "Material" => self
                .env
                .enum_item_class("Material")
                .map(|class| self.env.class_type(class)),
            _ => None,
        };
        if let Some(target) = target {
            if self.enum_by_name(value, value_ty, target) {
                return;
            }
            self.expect_assignable(value_ty, target, value.span);
        }
    }

    pub(crate) fn component_call(
        &mut self,
        add: bool,
        args: &'a [Expr],
        arg_types: &[TypeId],
    ) -> Option<Pack> {
        let handle = self.component_handle_class(args.first(), arg_types.first().copied())?;
        if add && let Some(values) = args.get(1) {
            self.check_table_keys(handle, values, arg_types.get(1).copied(), &[]);
        }
        let ty = self.env.class_type(handle);
        Some(Pack::one(if add {
            ty
        } else {
            self.store.make_optional(ty)
        }))
    }

    pub(crate) fn component_spec_call(
        &mut self,
        expr: &'a Expr,
        args: &'a [Expr],
        arg_types: &[TypeId],
        self_arg: Option<TypeId>,
    ) {
        let ExprKind::Call { callee, .. } = &expr.kind else {
            return;
        };
        let Some(handle) = self.component_handle_class(Some(callee), self_arg) else {
            return;
        };
        if let Some(values) = args.first() {
            self.check_table_keys(handle, values, arg_types.first().copied(), &[]);
        }
    }

    pub(crate) fn constructor_table(
        &mut self,
        class: ClassId,
        table: &'a Expr,
        table_ty: Option<TypeId>,
        recipe: bool,
    ) {
        let extra: &[&str] = if recipe { RECIPE_SETTINGS } else { &[] };
        let mut names = vec!["Parent"];
        names.extend_from_slice(extra);
        self.check_table_keys(class, table, table_ty, &names);
    }
}

pub(crate) fn did_you_mean<'n>(
    name: &str,
    candidates: impl IntoIterator<Item = &'n str>,
) -> Option<&'n str> {
    let wanted = name.to_ascii_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let budget = (wanted.len() / 3).max(1);
    let mut best: Option<((u8, usize), &'n str)> = None;
    for candidate in candidates {
        if candidate == name {
            continue;
        }
        let lower = candidate.to_ascii_lowercase();
        let score = if lower == wanted {
            (0, 0)
        } else {
            let distance = edit_distance(&wanted, &lower);
            if distance <= budget {
                (1, distance)
            } else if lower.len() >= 3
                && wanted.len() >= 3
                && (wanted.contains(&lower) || lower.contains(&wanted))
            {
                (2, wanted.len().abs_diff(lower.len()))
            } else {
                continue;
            }
        };
        if best.is_none_or(|(held, _)| score < held) {
            best = Some((score, candidate));
        }
    }
    best.map(|(_, candidate)| candidate)
}

fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut before: Vec<usize> = (0..=b.len()).collect();
    let mut previous = before.clone();
    let mut current = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        current[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut value = (previous[j] + 1)
                .min(current[j - 1] + 1)
                .min(previous[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                value = value.min(before[j - 2] + 1);
            }
            current[j] = value;
        }
        std::mem::swap(&mut before, &mut previous);
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}
