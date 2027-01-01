use std::collections::{BTreeMap, BTreeSet};

use super::types::{ApiClass, ApiDataType, ApiMember, ApiMemberKind, ApiParameter, ApiSource};
use crate::api;

pub(super) const SIGNATURES: &str = include_str!("signatures.api");

pub(super) const DECLARED_LINES: usize = 1_000_000;

pub(super) fn declared() -> Result<Vec<Signature>, String> {
    let text: Vec<String> = crate::world_api::FAMILIES
        .iter()
        .flat_map(|family| {
            family
                .members
                .iter()
                .filter_map(move |member| member.signature(family.class))
        })
        .collect();
    let mut parsed = parse(&text.join("\n"))?;
    for signature in &mut parsed {
        signature.line += DECLARED_LINES;
    }
    Ok(parsed)
}

#[derive(Clone, Debug)]
pub(super) enum Shape {
    Call {
        parameters: Vec<ApiParameter>,
        returns: Option<String>,
    },
    Value(String),
    Raw(String),
}

#[derive(Clone, Debug)]
pub(super) struct Signature {
    pub owner: String,
    pub name: String,
    pub method: bool,
    pub shape: Shape,
    pub line: usize,
}

fn identifier(text: &str) -> (&str, &str) {
    let end = text
        .char_indices()
        .find(|(_, character)| !(character.is_ascii_alphanumeric() || *character == '_'))
        .map_or(text.len(), |(index, _)| index);
    (&text[..end], &text[end..])
}

fn split_top(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut previous = ' ';
    for (index, character) in text.char_indices() {
        let arrow = character == '>' && previous == '-';
        previous = character;
        match character {
            _ if arrow => {}
            '(' | '{' | '[' | '<' => depth += 1,
            ')' | '}' | ']' | '>' => depth -= 1,
            _ if character == separator && depth == 0 => {
                parts.push(&text[start..index]);
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

fn closing(text: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut previous = ' ';
    for (index, character) in text.char_indices() {
        let arrow = character == '>' && previous == '-';
        previous = character;
        match character {
            _ if arrow => {}
            '(' | '{' | '[' | '<' => depth += 1,
            ')' | '}' | ']' | '>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn parameters(text: &str) -> Result<Vec<ApiParameter>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    split_top(text, ',')
        .into_iter()
        .map(|parameter| {
            let parameter = parameter.trim();
            let (name, ty) = match split_top(parameter, ':').as_slice() {
                [name, rest @ ..] if !rest.is_empty() => {
                    (name.trim().to_owned(), rest.join(":").trim().to_owned())
                }
                _ => return Err(format!("`{parameter}` has no type")),
            };
            if name == "..." {
                return Ok(ApiParameter {
                    name: Some("args".to_owned()),
                    r#type: format!("...{ty}"),
                });
            }
            if identifier(&name).1.is_empty() && !name.is_empty() {
                Ok(ApiParameter {
                    name: Some(name),
                    r#type: ty,
                })
            } else {
                Err(format!("`{name}` is not a parameter name"))
            }
        })
        .collect()
}

pub(super) fn parse(text: &str) -> Result<Vec<Signature>, String> {
    let mut out = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let body = raw.trim();
        if body.is_empty() || body.starts_with("--") {
            continue;
        }
        let body = match body.find(" --") {
            Some(at) => body[..at].trim_end(),
            None => body,
        };
        let fail = |why: String| format!("signatures.api:{line}: {why}: {raw}");
        let (owner, rest) = identifier(body);
        if owner.is_empty() {
            return Err(fail("expected a class".into()));
        }
        let method = rest.starts_with(':');
        if !method && !rest.starts_with('.') {
            return Err(fail("expected `.` or `:` after the class".into()));
        }
        let (name, rest) = identifier(&rest[1..]);
        if name.is_empty() {
            return Err(fail("expected a member name".into()));
        }
        let rest = rest.trim_start();
        let shape = if rest.starts_with('(') {
            let close = closing(rest).ok_or_else(|| fail("unclosed `(`".into()))?;
            let parameters = parameters(&rest[1..close]).map_err(fail)?;
            let after = rest[close + 1..].trim();
            let returns = match after.strip_prefix(':') {
                Some(returns) => Some(returns.trim().to_owned()),
                None if after.is_empty() => None,
                None => return Err(fail("expected `:` before the return type".into())),
            };
            Shape::Call {
                parameters,
                returns,
            }
        } else if let Some(value) = rest.strip_prefix(':') {
            if method {
                return Err(fail("a method needs parameters".into()));
            }
            Shape::Value(value.trim().to_owned())
        } else if let Some(raw) = rest.strip_prefix('=') {
            Shape::Raw(raw.trim().to_owned())
        } else {
            return Err(fail("expected `(`, `:` or `=` after the name".into()));
        };
        out.push(Signature {
            owner: owner.to_owned(),
            name: name.to_owned(),
            method,
            shape,
            line,
        });
    }
    Ok(out)
}

fn fit(member: &mut ApiMember, signature: &Signature) -> bool {
    if signature.method && member.kind != ApiMemberKind::Method {
        return false;
    }
    let fitted = match (&signature.shape, member.kind) {
        (
            Shape::Call {
                parameters,
                returns,
            },
            ApiMemberKind::Method | ApiMemberKind::Function | ApiMemberKind::Callback,
        ) => {
            member.parameters = Some(parameters.clone());
            member.returns = Some(returns.clone().unwrap_or_else(|| "()".to_owned()));
            true
        }
        (Shape::Call { parameters, .. }, ApiMemberKind::Event) => {
            member.parameters = Some(parameters.clone());
            true
        }
        (Shape::Value(value), ApiMemberKind::Property | ApiMemberKind::Constant) => {
            member.value_type = Some(value.clone());
            true
        }
        (Shape::Value(value), ApiMemberKind::Function) => {
            member.kind = ApiMemberKind::Constant;
            member.value_type = Some(value.clone());
            member.parameters = None;
            member.returns = None;
            true
        }
        (
            Shape::Raw(raw),
            ApiMemberKind::Function | ApiMemberKind::Method | ApiMemberKind::Callback,
        ) => {
            member.value_type = Some(raw.clone());
            member.parameters = None;
            member.returns = None;
            true
        }
        _ => false,
    };
    if fitted && !member.sources.contains(&ApiSource::Signature) {
        member.sources.push(ApiSource::Signature);
    }
    fitted
}

pub(super) fn apply(
    classes: &mut BTreeMap<String, ApiClass>,
    data_types: &mut BTreeMap<String, ApiDataType>,
    signatures: &[Signature],
) -> Vec<String> {
    let mut by_owner: BTreeMap<(&str, &str), &Signature> = BTreeMap::new();
    for signature in signatures {
        by_owner.insert(
            (signature.owner.as_str(), signature.name.as_str()),
            signature,
        );
    }
    let mut used: BTreeSet<usize> = BTreeSet::new();
    let parents: BTreeMap<String, Option<String>> = classes
        .iter()
        .map(|(name, class)| (name.clone(), class.superclass.clone()))
        .collect();
    for (name, class) in classes.iter_mut() {
        for member in &mut class.members {
            let mut cursor = Some(name.clone());
            let mut guard = 0;
            while let Some(owner) = cursor.take() {
                guard += 1;
                if guard > 64 {
                    break;
                }
                let wanted = member.name.clone();
                if let Some(signature) = by_owner.get(&(owner.as_str(), wanted.as_str())).copied() {
                    if fit(member, signature) {
                        used.insert(signature.line);
                    }
                    break;
                }
                cursor = parents.get(&owner).cloned().flatten();
            }
        }
    }
    for (name, data_type) in data_types.iter_mut() {
        for member in data_type
            .members
            .iter_mut()
            .chain(data_type.constructors.iter_mut())
        {
            let wanted = member.name.clone();
            if let Some(signature) = by_owner.get(&(name.as_str(), wanted.as_str())).copied()
                && fit(member, signature)
            {
                used.insert(signature.line);
            }
        }
    }
    signatures
        .iter()
        .filter(|signature| !used.contains(&signature.line))
        .map(|signature| {
            format!(
                "signatures.api:{} {}.{}",
                signature.line, signature.owner, signature.name
            )
        })
        .collect()
}

#[cfg(all(
    test,
    feature = "terrain",
    feature = "physics",
    feature = "foliage",
    feature = "ui"
))]
pub(super) fn weak(ty: Option<&str>) -> bool {
    match ty.map(str::trim) {
        None | Some("") => true,
        Some(text) => text == "any" || text == "any?" || text == "...any" || text.contains("{any}"),
    }
}

#[cfg(all(
    test,
    feature = "terrain",
    feature = "physics",
    feature = "foliage",
    feature = "ui"
))]
pub(super) fn untyped(classes: &[ApiClass], data_types: &[ApiDataType]) -> Vec<String> {
    let mut out = Vec::new();
    let mut check = |owner: &str, member: &ApiMember| {
        if !member.scriptable {
            return;
        }
        let loose = match member.kind {
            ApiMemberKind::Method | ApiMemberKind::Function | ApiMemberKind::Callback => {
                member.value_type.is_none()
                    && (member
                        .parameters
                        .as_ref()
                        .is_none_or(|list| list.iter().any(|p| weak(Some(&p.r#type))))
                        || weak(member.returns.as_deref()))
            }
            ApiMemberKind::Event => member.parameters.is_none(),
            ApiMemberKind::Property | ApiMemberKind::Constant => weak(member.value_type.as_deref()),
        };
        if loose {
            out.push(format!("{owner}.{}", member.name));
        }
    };
    for class in classes {
        for member in &class.members {
            check(&class.name, member);
        }
    }
    for data_type in data_types {
        for member in data_type.members.iter().chain(&data_type.constructors) {
            check(&data_type.name, member);
        }
    }
    out
}

pub fn reference_class(class: &str, property: &str) -> Option<&'static str> {
    static TYPES: std::sync::OnceLock<std::collections::HashMap<(String, String), String>> =
        std::sync::OnceLock::new();
    let types = TYPES.get_or_init(|| {
        parse(SIGNATURES)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|signature| match signature.shape {
                Shape::Value(ty) if !signature.method => {
                    Some(((signature.owner, signature.name), ty))
                }
                _ => None,
            })
            .collect()
    });
    api::ancestry(class).find_map(|owner| {
        let ty = types.get(&(owner.to_owned(), property.to_owned()))?;
        let name = ty.trim().strip_suffix('?').unwrap_or(ty.trim());
        api::class_by_name(name).map(|spec| spec.name())
    })
}
