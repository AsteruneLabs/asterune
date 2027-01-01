use crate::env::GlobalEnv;
use crate::instances::InstanceTree;
use crate::lexer;
use crate::types::*;

const MAX_PROPS: usize = 8;
const MAX_DEPTH: u32 = 3;

pub fn display(store: &TypeStore, env: &GlobalEnv, tree: &InstanceTree, ty: TypeId) -> String {
    let mut out = String::new();
    Printer {
        store,
        env,
        tree,
        expand_root: false,
    }
    .write(&mut out, ty, 0);
    out
}

pub fn display_expanded(
    store: &TypeStore,
    env: &GlobalEnv,
    tree: &InstanceTree,
    ty: TypeId,
) -> String {
    let mut out = String::new();
    Printer {
        store,
        env,
        tree,
        expand_root: true,
    }
    .write(&mut out, ty, 0);
    out
}

pub fn signature(
    store: &TypeStore,
    env: &GlobalEnv,
    tree: &InstanceTree,
    name: &str,
    function: &FunctionType,
    skip_self: bool,
) -> String {
    let printer = Printer {
        store,
        env,
        tree,
        expand_root: false,
    };
    let mut out = String::new();
    out.push_str(name);
    printer.generics(&mut out, function);
    out.push('(');
    let params = printer.param_list(function, skip_self);
    out.push_str(&params.join(", "));
    out.push(')');
    let returns = printer.pack(&function.returns, 1);
    if returns != "()" {
        out.push_str(": ");
        out.push_str(&returns);
    }
    out
}

pub fn event_parameters(
    store: &TypeStore,
    env: &GlobalEnv,
    tree: &InstanceTree,
    signal: TypeId,
) -> Option<String> {
    let function = |ty: TypeId| match store.get(ty) {
        Type::Function(function) => Some(function.clone()),
        Type::Intersection(parts) => parts.iter().find_map(|part| store.function_arc(*part)),
        _ => None,
    };
    let connect = function(store.table_ref(signal)?.props.get("Connect")?.ty)?;
    let callback = connect
        .params
        .iter()
        .find(|param| param.name.as_deref() != Some("self"))?
        .ty;
    let callback = function(callback)?;
    Some(parameters(store, env, tree, &callback, false).join(", "))
}

pub fn parameters(
    store: &TypeStore,
    env: &GlobalEnv,
    tree: &InstanceTree,
    function: &FunctionType,
    skip_self: bool,
) -> Vec<String> {
    Printer {
        store,
        env,
        tree,
        expand_root: false,
    }
    .param_list(function, skip_self)
}

struct Printer<'a> {
    store: &'a TypeStore,
    env: &'a GlobalEnv,
    tree: &'a InstanceTree,
    expand_root: bool,
}

impl Printer<'_> {
    fn write(&self, out: &mut String, ty: TypeId, depth: u32) {
        if depth > MAX_DEPTH + 2 {
            out.push_str("...");
            return;
        }
        let expand = depth == 0 && self.expand_root;
        if !expand
            && depth > 0
            && let Some(name) = self.store.name_of(ty)
            && matches!(
                self.store.get(ty),
                Type::Table(_)
                    | Type::Union(_)
                    | Type::Intersection(_)
                    | Type::Function(_)
                    | Type::Pending
            )
        {
            out.push_str(name);
            return;
        }
        match self.store.get(ty) {
            Type::Any => out.push_str("any"),
            Type::Unknown => out.push_str("unknown"),
            Type::Never => out.push_str("never"),
            Type::Error => out.push_str("*error*"),
            Type::Nil => out.push_str("nil"),
            Type::Boolean => out.push_str("boolean"),
            Type::Number => out.push_str("number"),
            Type::String => out.push_str("string"),
            Type::Thread => out.push_str("thread"),
            Type::Buffer => out.push_str("buffer"),
            Type::Integer => out.push_str("integer"),
            Type::Vector => out.push_str("vector"),
            Type::BooleanLiteral(value) => out.push_str(if *value { "true" } else { "false" }),
            Type::StringLiteral(text) => {
                out.push('"');
                for character in text.chars().take(40) {
                    match character {
                        '"' => out.push_str("\\\""),
                        '\n' => out.push_str("\\n"),
                        other => out.push(other),
                    }
                }
                if text.chars().count() > 40 {
                    out.push_str("...");
                }
                out.push('"');
            }
            Type::Function(function) => self.function(out, function, depth),
            Type::Table(table) => {
                if !expand && let Some(name) = self.store.name_of(ty) {
                    out.push_str(name);
                    return;
                }
                self.table(out, table, depth)
            }
            Type::Class(class) => out.push_str(&self.class_name(*class)),
            Type::Instance(node) => match self.tree.get(*node) {
                Some(entry) => out.push_str(&entry.class),
                None => out.push_str("Instance"),
            },
            Type::Union(types) => self.union(out, types, depth),
            Type::Intersection(types) => {
                for (index, part) in types.iter().enumerate() {
                    if index > 0 {
                        out.push_str(" & ");
                    }
                    let wrap = matches!(self.store.get(*part), Type::Function(_) | Type::Union(_));
                    if wrap {
                        out.push('(');
                    }
                    self.write(out, *part, depth + 1);
                    if wrap {
                        out.push(')');
                    }
                }
            }
            Type::Generic(_, name) => out.push_str(name),
            Type::Opaque(opaque) => out.push_str(&opaque.name),
            Type::Pending => match self.store.name_of(ty) {
                Some(name) => out.push_str(name),
                None => out.push_str("any"),
            },
        }
    }

    pub(crate) fn class_name(&self, class: ClassId) -> String {
        let def = self.env.class(class);
        match (&def.kind, &def.enum_name) {
            (ClassKind::EnumItem, Some(name)) => format!("Enum.{name}"),
            (ClassKind::EnumType, Some(name)) => format!("typeof(Enum.{name})"),
            _ => def.name.clone(),
        }
    }

    fn union(&self, out: &mut String, types: &[TypeId], depth: u32) {
        let without_nil: Vec<TypeId> = types.iter().copied().filter(|ty| *ty != NIL).collect();
        let optional = without_nil.len() < types.len();
        if optional && without_nil.len() == 1 {
            let inner = without_nil[0];
            let wrap = matches!(
                self.store.get(inner),
                Type::Function(_) | Type::Intersection(_)
            ) && self.store.name_of(inner).is_none();
            if wrap {
                out.push('(');
            }
            self.write(out, inner, depth + 1);
            if wrap {
                out.push(')');
            }
            out.push('?');
            return;
        }
        for (index, part) in without_nil.iter().enumerate() {
            if index > 0 {
                out.push_str(" | ");
            }
            let wrap = matches!(self.store.get(*part), Type::Function(_))
                && self.store.name_of(*part).is_none();
            if wrap {
                out.push('(');
            }
            self.write(out, *part, depth + 1);
            if wrap {
                out.push(')');
            }
        }
        if optional {
            out.push_str(" | nil");
        }
    }

    fn table(&self, out: &mut String, table: &TableType, depth: u32) {
        if depth >= MAX_DEPTH {
            out.push_str("{...}");
            return;
        }
        if table.props.is_empty()
            && let Some((key, value)) = table.indexer
        {
            if key == NUMBER {
                out.push_str("{ ");
                self.write(out, value, depth + 1);
                out.push_str(" }");
            } else {
                out.push_str("{ [");
                self.write(out, key, depth + 1);
                out.push_str("]: ");
                self.write(out, value, depth + 1);
                out.push_str(" }");
            }
            return;
        }
        let mut fields: Vec<String> = Vec::new();
        for (name, prop) in table
            .props
            .iter()
            .filter(|(name, _)| !name.starts_with("__"))
            .take(MAX_PROPS)
        {
            let mut field = String::new();
            if prop.read_only {
                field.push_str("read ");
            }
            if is_identifier(name) {
                field.push_str(name);
            } else {
                field.push_str(&format!("[{name:?}]"));
            }
            field.push_str(": ");
            self.write(&mut field, prop.ty, depth + 1);
            fields.push(field);
        }
        let shown = table
            .props
            .keys()
            .filter(|name| !name.starts_with("__"))
            .count();
        if shown > MAX_PROPS {
            fields.push(format!("... {} more", shown - MAX_PROPS));
        }
        if let Some((key, value)) = table.indexer {
            let mut field = String::from("[");
            self.write(&mut field, key, depth + 1);
            field.push_str("]: ");
            self.write(&mut field, value, depth + 1);
            fields.push(field);
        }
        if fields.is_empty() {
            out.push_str("{}");
            return;
        }
        out.push_str("{ ");
        out.push_str(&fields.join(", "));
        out.push_str(" }");
    }

    fn generics(&self, out: &mut String, function: &FunctionType) {
        let mut names: Vec<String> = function
            .generics
            .iter()
            .map(|(_, name)| name.clone())
            .collect();
        names.extend(
            function
                .generic_packs
                .iter()
                .filter(|(id, _)| !loose_pack(self.store, function, *id))
                .map(|(_, name)| format!("{name}...")),
        );
        if names.is_empty() {
            return;
        }
        out.push('<');
        out.push_str(&names.join(", "));
        out.push('>');
    }

    fn param_list(&self, function: &FunctionType, skip_self: bool) -> Vec<String> {
        self.params_as(function, skip_self, false)
    }

    fn params_as(&self, function: &FunctionType, skip_self: bool, type_form: bool) -> Vec<String> {
        let skip = usize::from(skip_self);
        let mut params: Vec<String> = function
            .params
            .iter()
            .skip(skip)
            .map(|param| {
                let mut text = String::new();
                if let Some(name) = &param.name {
                    text.push_str(name);
                    if name == "self" && matches!(self.store.get(param.ty), Type::Any) {
                        return text;
                    }
                    text.push_str(": ");
                }
                self.write(&mut text, param.ty, 1);
                text
            })
            .collect();
        if let Some(vararg) = function.vararg {
            let mut text = String::from(if type_form { "..." } else { "...: " });
            self.write(&mut text, vararg, 1);
            params.push(text);
        }
        if let Some((id, name)) = &function.vararg_pack {
            params.push(match (loose_pack(self.store, function, *id), type_form) {
                (true, true) => "...any".to_owned(),
                (true, false) => "...: any".to_owned(),
                (false, true) => format!("{name}..."),
                (false, false) => format!("...: {name}..."),
            });
        }
        params
    }

    fn function(&self, out: &mut String, function: &FunctionType, depth: u32) {
        let printer = Printer {
            store: self.store,
            env: self.env,
            tree: self.tree,
            expand_root: false,
        };
        printer.generics(out, function);
        out.push('(');
        out.push_str(&printer.params_as(function, false, true).join(", "));
        out.push_str(") -> ");
        let returns = self.pack(&function.returns, depth + 1);
        out.push_str(&returns);
    }

    fn pack(&self, pack: &Pack, depth: u32) -> String {
        let mut parts: Vec<String> = pack
            .head
            .iter()
            .map(|ty| {
                let mut text = String::new();
                self.write(&mut text, *ty, depth);
                text
            })
            .collect();
        match &pack.tail {
            Some(Tail::Variadic(ty)) => {
                let mut text = String::from("...");
                self.write(&mut text, *ty, depth);
                parts.push(text);
            }
            Some(Tail::Generic(_, name)) => parts.push(format!("{name}...")),
            None => {}
        }
        if parts.len() == 1 && pack.tail.is_none() {
            let only = &parts[0];
            if only.contains("->") {
                return format!("({only})");
            }
            return only.clone();
        }
        if parts.len() == 1
            && matches!(pack.tail, Some(Tail::Variadic(_)) | Some(Tail::Generic(..)))
        {
            return parts.remove(0);
        }
        format!("({})", parts.join(", "))
    }
}

pub fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
        && lexer::keyword(text).is_none()
}

fn loose_pack(store: &TypeStore, function: &FunctionType, id: GenericId) -> bool {
    function.generic_packs.iter().any(|(pack, _)| *pack == id)
        && function
            .vararg_pack
            .as_ref()
            .is_some_and(|(pack, _)| *pack == id)
        && !pack_mentions(store, &function.returns, id, 0)
        && !function
            .params
            .iter()
            .any(|param| type_mentions(store, param.ty, id, 0))
}

fn pack_mentions(store: &TypeStore, pack: &Pack, id: GenericId, depth: u32) -> bool {
    matches!(&pack.tail, Some(Tail::Generic(tail, _)) if *tail == id)
        || pack
            .head
            .iter()
            .any(|ty| type_mentions(store, *ty, id, depth + 1))
}

fn type_mentions(store: &TypeStore, ty: TypeId, id: GenericId, depth: u32) -> bool {
    if depth > 6 {
        return false;
    }
    match store.get(ty) {
        Type::Function(function) => {
            function
                .vararg_pack
                .as_ref()
                .is_some_and(|(pack, _)| *pack == id)
                || pack_mentions(store, &function.returns, id, depth + 1)
                || function
                    .params
                    .iter()
                    .any(|param| type_mentions(store, param.ty, id, depth + 1))
        }
        Type::Union(parts) | Type::Intersection(parts) => parts
            .iter()
            .any(|part| type_mentions(store, *part, id, depth + 1)),
        _ => false,
    }
}
