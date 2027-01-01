use std::collections::BTreeMap;
use std::fmt::Write as _;

pub use asterune_macros::AstraType;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    Boolean,
    Number,
    String,
    Unknown,
    Id(&'static str),
    Optional(Box<Shape>),
    Clearable(Box<Shape>),
    Array(Box<Shape>),
    Map(Box<Shape>),
    Named(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    pub shape: Shape,
    pub doc: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Declaration {
    Record {
        doc: &'static str,
        fields: Vec<Field>,
    },
    Union {
        doc: &'static str,
        tag: &'static str,
        variants: Vec<(&'static str, Vec<Field>)>,
    },
    Enum {
        doc: &'static str,
        values: Vec<&'static str>,
    },
}

#[derive(Default, Debug)]
pub struct Registry {
    declared: BTreeMap<&'static str, Declaration>,
    order: Vec<&'static str>,
}

impl Registry {
    pub fn declare(
        &mut self,
        name: &'static str,
        make: impl FnOnce(&mut Registry) -> Declaration,
    ) -> Shape {
        if !self.declared.contains_key(name) && !self.order.contains(&name) {
            self.order.push(name);
            let declaration = make(self);
            self.declared.insert(name, declaration);
        }
        Shape::Named(name)
    }

    pub fn forget(&mut self, name: &'static str) -> Option<Declaration> {
        self.order.retain(|declared| *declared != name);
        self.declared.remove(name)
    }

    pub fn declarations(&self) -> impl Iterator<Item = (&'static str, &Declaration)> {
        self.order.iter().filter_map(|name| {
            self.declared
                .get(name)
                .map(|declaration| (*name, declaration))
        })
    }
}

pub trait AstraType {
    fn shape(registry: &mut Registry) -> Shape;
}

macro_rules! plain {
    ($shape:expr => $($ty:ty),*) => {
        $(impl AstraType for $ty {
            fn shape(_: &mut Registry) -> Shape {
                $shape
            }
        })*
    };
}

plain!(Shape::Boolean => bool);
plain!(Shape::Number => f32, f64, i8, i16, i32, i64, u8, u16, u32, u64, usize);
plain!(Shape::String => String, &str, std::path::PathBuf);
plain!(Shape::Unknown => serde_json::Value);

impl<T: AstraType> AstraType for Option<T> {
    fn shape(registry: &mut Registry) -> Shape {
        Shape::Optional(Box::new(T::shape(registry)))
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Clearable<T> {
    #[default]
    Keep,
    Clear,
    Set(T),
}

impl<'de, T: serde::de::DeserializeOwned> serde::Deserialize<'de> for Clearable<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::Null | serde_json::Value::Bool(false) => Ok(Self::Clear),
            value => serde_json::from_value(value)
                .map(Self::Set)
                .map_err(D::Error::custom),
        }
    }
}

impl<T: AstraType> AstraType for Clearable<T> {
    fn shape(registry: &mut Registry) -> Shape {
        Shape::Clearable(Box::new(T::shape(registry)))
    }
}

impl<T: AstraType> AstraType for Vec<T> {
    fn shape(registry: &mut Registry) -> Shape {
        Shape::Array(Box::new(T::shape(registry)))
    }
}

impl<T: AstraType, const N: usize> AstraType for [T; N] {
    fn shape(registry: &mut Registry) -> Shape {
        Shape::Array(Box::new(T::shape(registry)))
    }
}

impl<T: AstraType> AstraType for BTreeMap<String, T> {
    fn shape(registry: &mut Registry) -> Shape {
        Shape::Map(Box::new(T::shape(registry)))
    }
}

pub trait Params {
    fn params(registry: &mut Registry) -> Vec<Field>;
}

impl Params for () {
    fn params(_: &mut Registry) -> Vec<Field> {
        Vec::new()
    }
}

impl<T: AstraType> Params for T {
    fn params(registry: &mut Registry) -> Vec<Field> {
        match T::shape(registry) {
            Shape::Named(name) => match registry.forget(name) {
                Some(Declaration::Record { fields, .. }) => fields,
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }
}

pub struct Operation<H: 'static, F: 'static> {
    pub wire: &'static str,
    pub client: &'static str,
    pub doc: &'static str,
    pub params: fn(&mut Registry) -> Vec<Field>,
    pub reply: fn(&mut Registry) -> Shape,
    pub call: fn(&H, &serde_json::Value) -> Result<serde_json::Value, F>,
}

#[macro_export]
macro_rules! operation {
    ($wire:literal => $client:literal, $doc:literal, $request:ty => $reply:ty, $handler:expr, $bad:expr $(,)?) => {
        $crate::Operation {
            wire: $wire,
            client: $client,
            doc: $doc,
            params: <$request as $crate::Params>::params,
            reply: $crate::shape_of::<$reply>,
            call: |host, payload| {
                let request: $request =
                    $crate::decode_request(payload).map_err(|problem| $bad($wire, problem))?;
                let reply: $reply = $handler(host, request)?;
                Ok($crate::encode_reply(&reply))
            },
        }
    };
}

pub fn decode_request<T: serde::de::DeserializeOwned>(
    payload: &serde_json::Value,
) -> Result<T, String> {
    let empty = payload.is_null()
        || payload.as_array().is_some_and(Vec::is_empty)
        || payload.as_object().is_some_and(serde_json::Map::is_empty);
    let payload = if empty {
        serde_json::Value::Object(Default::default())
    } else {
        payload.clone()
    };
    match serde_json::from_value(payload) {
        Ok(request) => Ok(request),
        Err(error) if empty => {
            serde_json::from_value(serde_json::Value::Null).map_err(|_| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }
}

pub fn optional_map<'de, D, T>(deserializer: D) -> Result<Option<BTreeMap<String, T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    use serde::Deserialize as _;
    use serde::de::Error as _;
    match Option::<serde_json::Value>::deserialize(deserializer)? {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::Array(items)) if items.is_empty() => Ok(Some(BTreeMap::new())),
        Some(value) => serde_json::from_value(value)
            .map(Some)
            .map_err(D::Error::custom),
    }
}

pub fn map<'de, D, T>(deserializer: D) -> Result<BTreeMap<String, T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    optional_map(deserializer).map(Option::unwrap_or_default)
}

pub fn encode_reply<T: serde::Serialize>(reply: &T) -> serde_json::Value {
    serde_json::to_value(reply).unwrap_or(serde_json::Value::Null)
}

#[derive(Clone, Copy)]
pub struct Event {
    pub wire: &'static str,
    pub client: &'static str,
    pub doc: &'static str,
    pub payload: fn(&mut Registry) -> Shape,
}

pub struct Domain<H: 'static, F: 'static> {
    pub name: &'static str,
    pub doc: &'static str,
    pub source: &'static str,
    pub codes: &'static [&'static str],
    pub operations: &'static [Operation<H, F>],
    pub events: &'static [Event],
}

impl<H, F> Domain<H, F> {
    pub fn dispatch(
        &self,
        host: &H,
        wire: &str,
        payload: &serde_json::Value,
    ) -> Option<Result<serde_json::Value, F>> {
        let op = self.operations.iter().find(|op| op.wire == wire)?;
        Some((op.call)(host, payload))
    }
}

pub fn shape_of<T: AstraType>(registry: &mut Registry) -> Shape {
    T::shape(registry)
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
pub struct Nothing;

impl AstraType for Nothing {
    fn shape(_: &mut Registry) -> Shape {
        Shape::Named("Unit")
    }
}

fn astra_type(shape: &Shape) -> String {
    match shape {
        Shape::Boolean => "boolean".into(),
        Shape::Number => "number".into(),
        Shape::String => "string".into(),
        Shape::Unknown => "unknown".into(),

        Shape::Id(name) => (*name).to_owned(),
        Shape::Optional(inner) => format!("{}?", astra_type(inner)),
        Shape::Clearable(inner) => format!("({} | false)?", astra_type(inner)),
        Shape::Array(inner) => format!("{{ {} }}", astra_type(inner)),
        Shape::Map(inner) => format!("{{ [string]: {} }}", astra_type(inner)),
        Shape::Named("Unit") => "Runtime.Unit".into(),
        Shape::Named(name) => (*name).into(),
    }
}

fn ids(shape: &Shape, out: &mut Vec<&'static str>) {
    match shape {
        Shape::Id(name) => {
            if !out.contains(name) {
                out.push(name);
            }
        }
        Shape::Optional(inner)
        | Shape::Clearable(inner)
        | Shape::Array(inner)
        | Shape::Map(inner) => ids(inner, out),
        _ => {}
    }
}

fn doc_lines(out: &mut String, indent: &str, doc: &str) {
    for line in doc.lines().filter(|line| !line.trim().is_empty()) {
        let _ = writeln!(out, "{indent}-- {}", line.trim());
    }
}

fn decoder_call(shape: &Shape, value: &str) -> String {
    match shape {
        Shape::Boolean => format!("boolean({value})"),
        Shape::Number => format!("number({value})"),
        Shape::String => format!("text({value})"),
        Shape::Unknown => format!("Result.ok({value})"),
        Shape::Id(name) => format!("{name}.decode({value}, \"\")"),
        Shape::Named("Unit") => "Result.ok(Runtime.unit)".to_owned(),
        Shape::Named(name) => format!("decode{name}({value})"),
        Shape::Array(inner) => match **inner {
            Shape::Boolean => format!("booleans({value})"),
            Shape::Number => format!("numbers({value})"),
            Shape::String => format!("texts({value})"),
            Shape::Id(name) => format!("{name}.decodeList({value}, \"\")"),
            _ => format!("list({value}, {})", item_decoder(inner)),
        },
        Shape::Map(inner) => match **inner {
            Shape::String => format!("textMap({value})"),
            Shape::Unknown => format!("anyMap({value})"),
            _ => format!("map({value}, {})", item_decoder(inner)),
        },
        Shape::Optional(inner) => format!("optional({value}, {})", item_decoder(inner)),
        Shape::Clearable(inner) => format!("clearable({value}, {})", item_decoder(inner)),
    }
}

fn item_decoder(shape: &Shape) -> String {
    match shape {
        Shape::Boolean => "boolean".to_owned(),
        Shape::Number => "number".to_owned(),
        Shape::String => "text".to_owned(),
        Shape::Named(name) if *name != "Unit" => format!("decode{name}"),
        _ => format!(
            "function(item: unknown): Decoded<{}> return {} end",
            astra_type(shape),
            decoder_call(shape, "item")
        ),
    }
}

fn scalar(shape: &Shape) -> Option<(&'static str, &'static str)> {
    match shape {
        Shape::Boolean => Some(("boolean", "a boolean")),
        Shape::Number => Some(("number", "a number")),
        Shape::String => Some(("string", "a string")),
        _ => None,
    }
}

fn field_decode(out: &mut String, indent: &str, field: &Field) {
    let name = field.name;
    let local = format!("f_{name}");
    let source = format!("value.{name}");
    let at = format!("\".{name}\"");
    let check = |out: &mut String, optional: bool, (ty, what): (&str, &str)| {
        let _ = writeln!(out, "{indent}local {local} = {source}");
        let guard = if optional {
            format!("{local} ~= nil and type({local}) ~= \"{ty}\"")
        } else {
            format!("type({local}) ~= \"{ty}\"")
        };
        let _ = writeln!(
            out,
            "{indent}if {guard} then\n{indent}\treturn invalid({at}, \"expected {what}\")\n{indent}end"
        );
    };
    match &field.shape {
        Shape::Unknown => {
            let _ = writeln!(out, "{indent}local {local} = {source}");
        }
        Shape::Named("Unit") => {
            let _ = writeln!(out, "{indent}local {local} = Runtime.unit");
        }
        Shape::Optional(inner) => match scalar(inner) {
            Some(kind) => check(out, true, kind),
            None => {
                let _ = writeln!(
                    out,
                    "{indent}local {local} = if {source} == nil then nil else try within({}, {at})",
                    decoder_call(inner, &source)
                );
            }
        },
        shape => match scalar(shape) {
            Some(kind) => check(out, false, kind),
            None => {
                let _ = writeln!(
                    out,
                    "{indent}local {local} = try within({}, {at})",
                    decoder_call(shape, &source)
                );
            }
        },
    }
}

fn record_of(fields: &[Field], tag: Option<(&str, &str)>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some((tag, variant)) = tag {
        parts.push(format!("{tag} = \"{variant}\""));
    }
    parts.extend(
        fields
            .iter()
            .map(|field| format!("{0} = f_{0}", field.name)),
    );
    format!("table.freeze({{ {} }})", parts.join(", "))
}

fn encode_expr(shape: &Shape, value: &str) -> String {
    match shape {
        Shape::Id(name) => format!("{name}.encode({value})"),
        Shape::Optional(inner) if matches!(**inner, Shape::Id(_)) => {
            format!(
                "if {value} == nil then nil else {}",
                encode_expr(inner, value)
            )
        }
        _ => value.to_owned(),
    }
}

const RESERVED: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local",
    "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

fn field_line(field: &Field) -> String {
    format!("read {}: {}", field.name, astra_type(&field.shape))
}

pub fn generate<H, F>(domain: &Domain<H, F>) -> String {
    let mut registry = Registry::default();
    let params: Vec<Vec<(&'static str, Shape)>> = domain
        .operations
        .iter()
        .map(|op| {
            (op.params)(&mut registry)
                .into_iter()
                .map(|field| (field.name, field.shape))
                .collect()
        })
        .collect();
    let replies: Vec<Shape> = domain
        .operations
        .iter()
        .map(|op| (op.reply)(&mut registry))
        .collect();
    let events: Vec<Shape> = domain
        .events
        .iter()
        .map(|event| (event.payload)(&mut registry))
        .collect();

    let mut used_ids = Vec::new();
    for shape in params
        .iter()
        .flatten()
        .map(|(_, shape)| shape)
        .chain(&replies)
        .chain(&events)
    {
        ids(shape, &mut used_ids);
    }
    for (_, declaration) in registry.declarations() {
        let fields: Vec<&Field> = match declaration {
            Declaration::Record { fields, .. } => fields.iter().collect(),
            Declaration::Union { variants, .. } => {
                variants.iter().flat_map(|(_, fields)| fields).collect()
            }
            Declaration::Enum { .. } => Vec::new(),
        };
        for field in fields {
            ids(&field.shape, &mut used_ids);
        }
    }
    used_ids.sort_unstable();
    for (type_name, declaration) in registry.declarations() {
        let fields: Vec<&Field> = match declaration {
            Declaration::Record { fields, .. } => fields.iter().collect(),
            Declaration::Union { variants, .. } => {
                variants.iter().flat_map(|(_, fields)| fields).collect()
            }
            Declaration::Enum { .. } => Vec::new(),
        };
        for field in fields {
            assert!(
                !RESERVED.contains(&field.name),
                "{}: {type_name}.{} is an Astra reserved word; rename it",
                domain.name,
                field.name
            );
        }
    }

    let name = domain.name;
    let mut out = String::new();
    let _ = writeln!(out, "--!strict\n");
    let _ = writeln!(
        out,
        "-- Generated from {}. Edit the Rust contract to make changes.",
        domain.source
    );
    let _ = writeln!(
        out,
        "-- Regenerate with `ASTERUNE_UPDATE_HOST_CONTRACT=1 cargo nextest run -p asterune-studio host_contract`."
    );
    let _ = writeln!(out);
    doc_lines(&mut out, "", domain.doc);
    let _ = writeln!(out);
    let _ = writeln!(out, "local Runtime = require(\"@asterune/runtime\")");
    let _ = writeln!(out, "local Transport = require(\"../Transport\")");
    for id in &used_ids {
        let _ = writeln!(out, "local {id} = require(\"../ids/{id}\")");
    }
    let _ = writeln!(out, "\nlocal Result = Runtime.Result\n");
    let _ = writeln!(out, "type Decoded<T> = Runtime.Decoded<T>");
    let _ = writeln!(out);
    for id in &used_ids {
        let _ = writeln!(out, "export type {id} = {id}.{id}");
    }
    let codes: Vec<&str> = domain.codes.iter().copied().chain(["failed"]).collect();
    let union = codes
        .iter()
        .map(|code| format!("\"{code}\""))
        .collect::<Vec<_>>()
        .join(" | ");
    let _ = writeln!(out, "export type Code = {union}");
    let _ = writeln!(out, "export type Failure = Transport.Failure<Code>\n");
    let entries = codes
        .iter()
        .map(|code| format!("{code} = \"{code}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let _ = writeln!(
        out,
        "local CODES: {{ [string]: Code }} = table.freeze({{ {entries} }})\n"
    );

    for (type_name, declaration) in registry.declarations() {
        match declaration {
            Declaration::Record { doc, fields } => {
                doc_lines(&mut out, "", doc);
                let _ = writeln!(out, "export type {type_name} = {{");
                for field in fields {
                    doc_lines(&mut out, "\t", field.doc);
                    let _ = writeln!(out, "\t{},", field_line(field));
                }
                let _ = writeln!(out, "}}\n");
            }
            Declaration::Union { doc, tag, variants } => {
                doc_lines(&mut out, "", doc);
                let _ = writeln!(out, "export type {type_name} =");
                for (index, (variant, fields)) in variants.iter().enumerate() {
                    let mut parts = vec![format!("read {tag}: \"{variant}\"")];
                    parts.extend(fields.iter().map(field_line));
                    let _ = writeln!(
                        out,
                        "\t{}{{ {} }}",
                        if index == 0 { "" } else { "| " },
                        parts.join(", ")
                    );
                }
                let _ = writeln!(out);
            }
            Declaration::Enum { doc, values } => {
                doc_lines(&mut out, "", doc);
                let union = values
                    .iter()
                    .map(|value| format!("\"{value}\""))
                    .collect::<Vec<_>>()
                    .join(" | ");
                let _ = writeln!(out, "export type {type_name} = {union}\n");
            }
        }
    }

    let _ = writeln!(out, "export type Client = {{");
    for (op, params) in domain.operations.iter().zip(&params) {
        doc_lines(&mut out, "\t", op.doc);
        let args: Vec<String> = params
            .iter()
            .map(|(name, shape)| format!("{name}: {}", astra_type(shape)))
            .collect();
        let reply = astra_type(
            &replies[domain
                .operations
                .iter()
                .position(|o| o.wire == op.wire)
                .unwrap_or(0)],
        );
        let _ = writeln!(
            out,
            "\tread {}: ({}) -> Runtime.Result<{reply}, Failure>,",
            op.client,
            args.join(", ")
        );
    }
    for (event, payload) in domain.events.iter().zip(&events) {
        doc_lines(&mut out, "\t", event.doc);
        let _ = writeln!(
            out,
            "\tread {}: (scope: Runtime.Scope, handler: ({}) -> ()) -> (),",
            event.client,
            astra_type(payload)
        );
    }
    let _ = writeln!(out, "}}\n");

    let _ = writeln!(out, "local {name}Host = {{}}\n");
    let helpers_at = out.len();

    for (type_name, _) in registry.declarations() {
        let _ = writeln!(
            out,
            "local decode{type_name}: (value: unknown) -> Decoded<{type_name}>"
        );
    }
    let _ = writeln!(out);
    for (type_name, declaration) in registry.declarations() {
        if let Declaration::Enum { values, .. } = declaration {
            let entries: Vec<String> = values
                .iter()
                .map(|value| format!("[\"{value}\"] = \"{value}\""))
                .collect();
            let _ = writeln!(
                out,
                "local {type_name}Values: {{ [string]: {type_name} }} = table.freeze({{ {} }})",
                entries.join(", ")
            );
        }
        let _ = writeln!(
            out,
            "decode{type_name} = function(value: unknown): Decoded<{type_name}>"
        );
        match declaration {
            Declaration::Record { fields, .. } => {
                let _ = writeln!(
                    out,
                    "\tif type(value) ~= \"table\" then\n\t\treturn invalid(\"\", \"expected a table\")\n\tend"
                );
                for field in fields {
                    field_decode(&mut out, "\t", field);
                }
                let _ = writeln!(out, "\treturn Result.ok({})", record_of(fields, None));
            }
            Declaration::Union { tag, variants, .. } => {
                let _ = writeln!(
                    out,
                    "\tif type(value) ~= \"table\" then\n\t\treturn invalid(\"\", \"expected a table\")\n\tend"
                );
                for (index, (variant, fields)) in variants.iter().enumerate() {
                    let _ = writeln!(
                        out,
                        "\t{}if value.{tag} == \"{variant}\" then",
                        if index == 0 { "" } else { "else" }
                    );
                    for field in fields {
                        field_decode(&mut out, "\t\t", field);
                    }
                    let _ = writeln!(
                        out,
                        "\t\treturn Result.ok({})",
                        record_of(fields, Some((tag, variant)))
                    );
                }
                let _ = writeln!(
                    out,
                    "\tend\n\treturn invalid(\".{tag}\", \"expected one of its kinds\")"
                );
            }
            Declaration::Enum { .. } => {
                let _ = writeln!(
                    out,
                    "\tlocal found = if type(value) == \"string\" then {type_name}Values[value] else nil"
                );
                let _ = writeln!(out, "\tif found then\n\t\treturn Result.ok(found)\n\tend");
                let _ = writeln!(
                    out,
                    "\treturn invalid(\"\", \"expected one of its values\")"
                );
            }
        }
        let _ = writeln!(out, "end\n");
    }

    let _ = writeln!(
        out,
        "-- Use these schemas to validate command targets and stored values."
    );
    let _ = writeln!(out, "{name}Host.schema = table.freeze({{");
    for (type_name, _) in registry.declarations() {
        let _ = writeln!(
            out,
            "\t{type_name} = Runtime.Schema.make(function(value: unknown, at: string): Decoded<{type_name}>\n\t\treturn within(decode{type_name}(value), at)\n\tend),"
        );
    }
    let _ = writeln!(out, "}})\n");
    let _ = writeln!(
        out,
        "-- Calls return a Result. Event handlers receive only validated payloads."
    );
    let _ = writeln!(
        out,
        "function {name}Host.client(transport: Transport.Transport): Client"
    );
    let _ = writeln!(out, "\treturn table.freeze({{");
    for ((op, params), reply) in domain.operations.iter().zip(&params).zip(&replies) {
        let args: Vec<String> = params
            .iter()
            .map(|(name, shape)| format!("{name}: {}", astra_type(shape)))
            .collect();
        let payload = if params.is_empty() {
            "nil".to_owned()
        } else {
            let fields: Vec<String> = params
                .iter()
                .map(|(name, shape)| format!("{name} = {}", encode_expr(shape, name)))
                .collect();
            format!("{{ {} }}", fields.join(", "))
        };
        let reply_type = astra_type(reply);
        let _ = writeln!(
            out,
            "\t\t{} = function({}): Runtime.Result<{reply_type}, Failure>",
            op.client,
            args.join(", ")
        );
        let _ = writeln!(
            out,
            "\t\t\tlocal answer = transport.call(\"{}\", {payload})",
            op.wire
        );
        let _ = writeln!(
            out,
            "\t\t\tif not answer.ok then\n\t\t\t\treturn Transport.refusal(answer.error, CODES)\n\t\t\tend"
        );
        let _ = writeln!(
            out,
            "\t\t\tlocal decoded: Decoded<{reply_type}> = within({}, \"{}\")",
            decoder_call(reply, "answer.value"),
            op.wire
        );
        let _ = writeln!(
            out,
            "\t\t\treturn decoded |> Result.mapError(Transport.invalidReply<<Code>>)"
        );
        let _ = writeln!(out, "\t\tend,");
    }
    for (event, payload) in domain.events.iter().zip(&events) {
        let ty = astra_type(payload);
        let _ = writeln!(
            out,
            "\t\t{} = function(scope: Runtime.Scope, handler: ({ty}) -> ())",
            event.client
        );
        let _ = writeln!(
            out,
            "\t\t\ttransport.subscribe(\"{}\", scope, function(event: unknown): Transport.Delivery",
            event.wire
        );
        let _ = writeln!(
            out,
            "\t\t\t\tlocal decoded: Decoded<{ty}> = within({}, \"{}\")",
            decoder_call(payload, "event"),
            event.wire
        );
        let _ = writeln!(
            out,
            "\t\t\t\tif not decoded.ok then\n\t\t\t\t\treturn Transport.malformed(decoded.error)\n\t\t\t\tend"
        );
        let _ = writeln!(
            out,
            "\t\t\t\thandler(decoded.value)\n\t\t\t\treturn Transport.delivered"
        );
        let _ = writeln!(out, "\t\t\tend)");
        let _ = writeln!(out, "\t\tend,");
    }
    let _ = writeln!(out, "\t}})\nend\n");
    let _ = writeln!(out, "return table.freeze({name}Host)");
    let helpers = helpers_used_by(&out[helpers_at..]);
    out.insert_str(helpers_at, &helpers);
    out
}

fn helpers_used_by(code: &str) -> String {
    let mut used: Vec<&str> = Vec::new();
    let helpers: Vec<&str> = DECODE_HELPERS
        .split_inclusive(
            "
end

",
        )
        .collect();
    for helper in helpers.into_iter().rev() {
        let (_, declared) = helper
            .split_once("local function ")
            .expect("each helper is a local function");
        let name = declared.split(['<', '(']).next().unwrap_or(declared);
        if uses(code, name) || used.iter().any(|later| uses(later, name)) {
            used.push(helper);
        }
    }
    used.into_iter().rev().collect()
}

fn uses(code: &str, function: &str) -> bool {
    code.match_indices(function).any(|(at, _)| {
        let (before, after) = (&code[..at], &code[at + function.len()..]);
        let whole = !before.ends_with(|c: char| c.is_alphanumeric() || "_.:".contains(c));
        (whole && after.starts_with('(')) || (before.ends_with(", ") && after.starts_with(')'))
    })
}

const DECODE_HELPERS: &str = r#"local function invalid<T>(path: string, message: string): Decoded<T>
	return Result.err({ path = path, message = message })
end

local function within<T>(decoded: Decoded<T>, at: string): Decoded<T>
	if decoded.ok then
		return decoded
	end
	return invalid(at .. decoded.error.path, decoded.error.message)
end

local function boolean(value: unknown): Decoded<boolean>
	if type(value) == "boolean" then
		return Result.ok(value)
	end
	return invalid("", "expected a boolean")
end

local function number(value: unknown): Decoded<number>
	if type(value) == "number" then
		return Result.ok(value)
	end
	return invalid("", "expected a number")
end

local function text(value: unknown): Decoded<string>
	if type(value) == "string" then
		return Result.ok(value)
	end
	return invalid("", "expected a string")
end

local function optional<T>(value: unknown, item: (unknown) -> Decoded<T>): Decoded<T?>
	if value == nil then
		return Result.ok(nil)
	end
	return item(value)
end

local function clearable<T>(value: unknown, item: (unknown) -> Decoded<T>): Decoded<(T | false)?>
	if value == nil then
		return Result.ok(nil)
	elseif value == false then
		return Result.ok(false)
	end
	return item(value)
end

-- Optional entries can leave holes before the last numeric key.
local function extent(value: { [unknown]: unknown }): number
	local count = 0
	for key in value do
		if type(key) == "number" and key > count then
			count = key
		end
	end
	return count
end

local function list<T>(value: unknown, item: (unknown) -> Decoded<T>): Decoded<{ T }>
	if type(value) ~= "table" then
		return invalid("", "expected an array")
	end
	local count = extent(value)
	local out: { T } = table.create(count)
	for index = 1, count do
		local entry = value[index]
		local decoded = item(entry)
		if not decoded.ok then
			return invalid(`[{index}]{decoded.error.path}`, decoded.error.message)
		end
		out[index] = decoded.value
	end
	return Result.ok(table.freeze(out))
end

local function booleans(value: unknown): Decoded<{ boolean }>
	if type(value) ~= "table" then
		return invalid("", "expected an array")
	end
	local count = extent(value)
	local out: { boolean } = table.create(count)
	for index = 1, count do
		local entry = value[index]
		if type(entry) ~= "boolean" then
			return invalid(`[{index}]`, "expected a boolean")
		end
		out[index] = entry
	end
	return Result.ok(table.freeze(out))
end

local function numbers(value: unknown): Decoded<{ number }>
	if type(value) ~= "table" then
		return invalid("", "expected an array")
	end
	local count = extent(value)
	local out: { number } = table.create(count)
	for index = 1, count do
		local entry = value[index]
		if type(entry) ~= "number" then
			return invalid(`[{index}]`, "expected a number")
		end
		out[index] = entry
	end
	return Result.ok(table.freeze(out))
end

local function texts(value: unknown): Decoded<{ string }>
	if type(value) ~= "table" then
		return invalid("", "expected an array")
	end
	local count = extent(value)
	local out: { string } = table.create(count)
	for index = 1, count do
		local entry = value[index]
		if type(entry) ~= "string" then
			return invalid(`[{index}]`, "expected a string")
		end
		out[index] = entry
	end
	return Result.ok(table.freeze(out))
end

local function textMap(value: unknown): Decoded<{ [string]: string }>
	if type(value) ~= "table" then
		return invalid("", "expected a table")
	end
	local out: { [string]: string } = {}
	for key, entry in value do
		if type(key) ~= "string" then
			return invalid("", "expected string keys")
		elseif type(entry) ~= "string" then
			return invalid(`.{key}`, "expected a string")
		end
		out[key] = entry
	end
	return Result.ok(table.freeze(out))
end

local function anyMap(value: unknown): Decoded<{ [string]: unknown }>
	if type(value) ~= "table" then
		return invalid("", "expected a table")
	end
	local out: { [string]: unknown } = {}
	for key, entry in value do
		if type(key) ~= "string" then
			return invalid("", "expected string keys")
		end
		out[key] = entry
	end
	return Result.ok(table.freeze(out))
end

local function map<T>(value: unknown, item: (unknown) -> Decoded<T>): Decoded<{ [string]: T }>
	if type(value) ~= "table" then
		return invalid("", "expected a table")
	end
	local out: { [string]: T } = {}
	for key, entry in value do
		if type(key) ~= "string" then
			return invalid("", "expected string keys")
		end
		local decoded = item(entry)
		if not decoded.ok then
			return invalid(`.{key}{decoded.error.path}`, decoded.error.message)
		end
		out[key] = decoded.value
	end
	return Result.ok(table.freeze(out))
end

"#;

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    #[test]
    fn generated_code_includes_only_used_helpers() {
        let written = |code: &str| -> Vec<String> {
            super::helpers_used_by(code)
                .lines()
                .filter_map(|line| line.strip_prefix("local function "))
                .map(|line| line.split(['<', '(']).next().unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            written("try within(texts(value.names), \".names\")"),
            ["invalid", "within", "extent", "texts"]
        );
        assert_eq!(
            written("optional(value.title, text)"),
            ["invalid", "text", "optional"]
        );
        assert!(written("value.text(1) -- a number, one map").is_empty());
    }

    #[derive(Debug, Deserialize, PartialEq)]
    struct Leave {
        to: Option<String>,
        path: Option<String>,
    }

    #[test]
    fn empty_payload_is_empty_request() {
        for payload in [
            serde_json::Value::Null,
            serde_json::json!([]),
            serde_json::json!({}),
        ] {
            assert_eq!(
                super::decode_request::<Leave>(&payload),
                Ok(Leave {
                    to: None,
                    path: None
                })
            );
        }
        assert!(super::decode_request::<()>(&serde_json::Value::Null).is_ok());
        assert!(super::decode_request::<()>(&serde_json::json!({})).is_ok());
        assert!(super::decode_request::<()>(&serde_json::json!({ "background": true })).is_err());
    }

    #[derive(Debug, Deserialize, PartialEq)]
    struct Weigh {
        #[serde(default)]
        weight: super::Clearable<f32>,
    }

    #[test]
    fn clearable_field_distinguishes_keep_clear_and_set() {
        use super::Clearable;
        let read = |payload: serde_json::Value| super::decode_request::<Weigh>(&payload);
        assert_eq!(
            read(serde_json::json!({})),
            Ok(Weigh {
                weight: Clearable::Keep
            })
        );
        assert_eq!(
            read(serde_json::json!({ "weight": false })),
            Ok(Weigh {
                weight: Clearable::Clear
            })
        );
        assert_eq!(
            read(serde_json::json!({ "weight": 0.5 })),
            Ok(Weigh {
                weight: Clearable::Set(0.5)
            })
        );
        assert!(read(serde_json::json!({ "weight": "heavy" })).is_err());
        assert!(read(serde_json::json!({ "weight": true })).is_err());
    }
}
