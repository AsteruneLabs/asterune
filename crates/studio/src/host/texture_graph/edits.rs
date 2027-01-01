use std::collections::BTreeMap;

use asterune_luau_contract::AstraType;
use asterune_texture_graph::{Graph, MAX_SIDE, Node, Parameter, Value, ValueKind, node_def};
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, AstraType)]
pub(crate) struct Placed {
    pub id: u32,
    pub at: [f32; 2],
}

#[derive(Clone, Debug, Deserialize, AstraType)]
#[serde(tag = "op", rename_all = "camelCase")]
pub(crate) enum Edit {
    #[serde(rename_all = "camelCase")]
    Add {
        kind: String,
        at: [f32; 2],
        #[serde(default)]
        values: Option<BTreeMap<String, serde_json::Value>>,
        #[serde(default)]
        from: Option<u32>,
    },
    Remove {
        ids: Vec<u32>,
    },
    Move {
        moves: Vec<Placed>,
    },
    Set {
        id: u32,
        name: String,
        value: serde_json::Value,
    },
    Connect {
        from: u32,
        to: u32,
        input: String,
    },
    Disconnect {
        to: u32,
        input: String,
    },
    Duplicate {
        ids: Vec<u32>,
    },
    Settings {
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
        #[serde(default)]
        seed: Option<u32>,
    },
    AddParameter {
        name: String,
        default: serde_json::Value,
        #[serde(default)]
        min: Option<f64>,
        #[serde(default)]
        max: Option<f64>,
    },
    RemoveParameter {
        name: String,
    },
    SetParameter {
        name: String,
        #[serde(default)]
        rename: Option<String>,
        #[serde(default)]
        default: Option<serde_json::Value>,
        #[serde(default)]
        min: Option<f64>,
        #[serde(default)]
        max: Option<f64>,
    },
    Expose {
        id: u32,
        name: String,
        #[serde(default)]
        parameter: Option<String>,
    },
    Unexpose {
        id: u32,
        name: String,
    },
}

pub(crate) fn apply(graph: &mut Graph, edits: Vec<Edit>) -> Result<Vec<u32>, String> {
    let mut made = Vec::new();
    for edit in edits {
        apply_one(graph, edit, &mut made)?;
    }
    graph.check()?;
    Ok(made)
}

fn node_mut(graph: &mut Graph, id: u32) -> Result<&mut Node, String> {
    graph
        .node_mut(id)
        .ok_or_else(|| format!("Node {id} not found"))
}

fn apply_one(graph: &mut Graph, edit: Edit, made: &mut Vec<u32>) -> Result<(), String> {
    match edit {
        Edit::Add {
            kind,
            at,
            values,
            from,
        } => {
            let def = node_def(&kind).ok_or_else(|| format!("Unknown node type: {kind}"))?;
            let id = graph.next_id();
            let mut node = Node {
                id,
                kind,
                position: at,
                values: BTreeMap::new(),
                inputs: BTreeMap::new(),
            };
            for (name, value) in values.unwrap_or_default() {
                let value = value_for(&node.kind, &name, value)?;
                node.values.insert(name, value);
            }
            if let Some(from) = from {
                graph
                    .node(from)
                    .ok_or_else(|| format!("Source node {from} not found"))?;
                if let Some(first) = def.inputs.first() {
                    node.inputs.insert((*first).to_owned(), from);
                }
            }
            if kind_is_output(&node.kind) && !node.values.contains_key("name") {
                node.values
                    .insert("name".into(), Value::Text(free_output_name(graph)));
            }
            graph.nodes.push(node);
            made.push(id);
        }
        Edit::Remove { ids } => {
            graph.nodes.retain(|node| !ids.contains(&node.id));
            for node in &mut graph.nodes {
                node.inputs.retain(|_, from| !ids.contains(from));
            }
        }
        Edit::Move { moves } => {
            for placed in moves {
                node_mut(graph, placed.id)?.position = placed.at;
            }
        }
        Edit::Set { id, name, value } => {
            let kind = node_mut(graph, id)?.kind.clone();
            let value = if let Some(parameter) = value.get("parameter").and_then(|p| p.as_str()) {
                if !graph.parameters.iter().any(|p| p.name == parameter) {
                    return Err(format!("Graph parameter {parameter} not found"));
                }
                Value::Parameter {
                    parameter: parameter.to_owned(),
                }
            } else {
                value_for(&kind, &name, value)?
            };
            node_mut(graph, id)?.values.insert(name, value);
        }
        Edit::Connect { from, to, input } => {
            graph
                .node(from)
                .ok_or_else(|| format!("Source node {from} not found"))?;
            if from == to {
                return Err("node cannot connect to itself".into());
            }
            let node = node_mut(graph, to)?;
            let def =
                node_def(&node.kind).ok_or_else(|| format!("Unknown node type: {}", node.kind))?;
            if !def.inputs.contains(&input.as_str()) {
                return Err(format!("{} has no input {input}", node.kind));
            }
            node.inputs.insert(input, from);
            if let Some(at) = graph.cycle() {
                return Err(format!("connection creates a cycle through node {at}"));
            }
        }
        Edit::Disconnect { to, input } => {
            node_mut(graph, to)?.inputs.remove(&input);
        }
        Edit::Duplicate { ids } => {
            let mut renamed = BTreeMap::new();
            for (next, id) in (graph.next_id()..).zip(&ids) {
                graph
                    .node(*id)
                    .ok_or_else(|| format!("Node {id} not found"))?;
                renamed.insert(*id, next);
            }
            let copies: Vec<Node> = ids
                .iter()
                .filter_map(|id| graph.node(*id))
                .map(|node| {
                    let mut copy = node.clone();
                    copy.id = renamed[&node.id];
                    copy.position = [node.position[0] + 40.0, node.position[1] + 40.0];
                    for from in copy.inputs.values_mut() {
                        if let Some(new) = renamed.get(from) {
                            *from = *new;
                        }
                    }
                    copy
                })
                .collect();
            for mut copy in copies {
                if kind_is_output(&copy.kind) {
                    copy.values
                        .insert("name".into(), Value::Text(free_output_name(graph)));
                }
                made.push(copy.id);
                graph.nodes.push(copy);
            }
        }
        Edit::Settings {
            width,
            height,
            seed,
        } => {
            if let Some(width) = width {
                graph.width = width.clamp(1, MAX_SIDE);
            }
            if let Some(height) = height {
                graph.height = height.clamp(1, MAX_SIDE);
            }
            if let Some(seed) = seed {
                graph.seed = seed;
            }
        }
        Edit::AddParameter {
            name,
            default,
            min,
            max,
        } => {
            let name = parameter_name(&name)?;
            if graph.parameters.iter().any(|p| p.name == name) {
                return Err(format!("Parameter {name} already exists"));
            }
            graph.parameters.push(Parameter {
                name,
                default: literal(default)?,
                min,
                max,
            });
        }
        Edit::RemoveParameter { name } => {
            let at = graph
                .parameters
                .iter()
                .position(|p| p.name == name)
                .ok_or_else(|| format!("Graph parameter {name} not found"))?;
            let removed = graph.parameters.remove(at);
            for node in &mut graph.nodes {
                for value in node.values.values_mut() {
                    if matches!(value, Value::Parameter { parameter } if *parameter == name) {
                        *value = removed.default.clone();
                    }
                }
            }
        }
        Edit::SetParameter {
            name,
            rename,
            default,
            min,
            max,
        } => {
            let renamed = match rename {
                Some(to) if to != name => {
                    let to = parameter_name(&to)?;
                    if graph.parameters.iter().any(|p| p.name == to) {
                        return Err(format!("Parameter {to} already exists"));
                    }
                    Some(to)
                }
                _ => None,
            };
            let parameter = graph
                .parameters
                .iter_mut()
                .find(|p| p.name == name)
                .ok_or_else(|| format!("Graph parameter {name} not found"))?;
            if let Some(default) = default {
                parameter.default = literal(default)?;
            }
            if min.is_some() {
                parameter.min = min;
            }
            if max.is_some() {
                parameter.max = max;
            }
            if let Some(to) = renamed {
                parameter.name = to.clone();
                for node in &mut graph.nodes {
                    for value in node.values.values_mut() {
                        if let Value::Parameter { parameter } = value
                            && *parameter == name
                        {
                            *parameter = to.clone();
                        }
                    }
                }
            }
        }
        Edit::Expose {
            id,
            name,
            parameter,
        } => {
            let node = graph
                .node(id)
                .ok_or_else(|| format!("Node {id} not found"))?;
            let def =
                node_def(&node.kind).ok_or_else(|| format!("Unknown node type: {}", node.kind))?;
            let value_def = def
                .values
                .iter()
                .find(|value| value.name == name)
                .ok_or_else(|| format!("{} has no value {name}", node.kind))?;
            let current = asterune_texture_graph::resolve(graph, node, &Default::default())
                .remove(value_def.name)
                .unwrap_or_else(|| value_def.default.value());
            let wanted = match parameter {
                Some(parameter) => parameter_name(&parameter)?,
                None => {
                    let base = title(&name);
                    let mut candidate = base.clone();
                    let mut count = 2;
                    while graph.parameters.iter().any(|p| p.name == candidate) {
                        candidate = format!("{base}{count}");
                        count += 1;
                    }
                    candidate
                }
            };
            if !graph.parameters.iter().any(|p| p.name == wanted) {
                let (min, max) = match value_def.kind {
                    ValueKind::Number { min, max } | ValueKind::Whole { min, max } => {
                        (Some(min), Some(max))
                    }
                    _ => (None, None),
                };
                graph.parameters.push(Parameter {
                    name: wanted.clone(),
                    default: current,
                    min,
                    max,
                });
            }
            node_mut(graph, id)?
                .values
                .insert(name, Value::Parameter { parameter: wanted });
        }
        Edit::Unexpose { id, name } => {
            let bound = match graph.node(id).and_then(|node| node.values.get(&name)) {
                Some(Value::Parameter { parameter }) => parameter.clone(),
                _ => return Err(format!("{name} on node {id} is not bound to a parameter")),
            };
            let default = graph
                .parameters
                .iter()
                .find(|p| p.name == bound)
                .map(|p| p.default.clone());
            let node = node_mut(graph, id)?;
            match default {
                Some(default) => {
                    node.values.insert(name, default);
                }
                None => {
                    node.values.remove(&name);
                }
            }
        }
    }
    Ok(())
}

fn kind_is_output(kind: &str) -> bool {
    kind == "Output"
}

fn free_output_name(graph: &Graph) -> String {
    let taken = graph.outputs();
    if !taken.iter().any(|name| name == "BaseColor") {
        return "BaseColor".into();
    }
    (2..)
        .map(|count| format!("Output{count}"))
        .find(|name| !taken.contains(name))
        .expect("an unused name")
}

fn title(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Value".into(),
    }
}

fn parameter_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    let valid = !name.is_empty()
        && name.len() <= 48
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.starts_with(|c: char| c.is_ascii_digit());
    if !valid {
        return Err(format!(
            "invalid parameter name {name:?}: use ASCII letters, digits, and '_'"
        ));
    }
    if matches!(name, "seed" | "size") {
        return Err(format!("{name:?} is a reserved graph parameter"));
    }
    Ok(name.to_owned())
}

fn literal(value: serde_json::Value) -> Result<Value, String> {
    let value: Value = serde_json::from_value(value).map_err(|error| error.to_string())?;
    match value {
        Value::Parameter { .. } => Err("A parameter cannot reference another parameter".into()),
        Value::Color(color) => Ok(Value::Color(color)),
        other => Ok(other),
    }
}

fn value_for(kind: &str, name: &str, value: serde_json::Value) -> Result<Value, String> {
    let def = node_def(kind).ok_or_else(|| format!("Unknown node type: {kind}"))?;
    let value_def = def
        .values
        .iter()
        .find(|value| value.name == name)
        .ok_or_else(|| format!("{kind} has no value {name}"))?;
    let refused = || format!("Invalid value {value} for {kind}.{name}");
    Ok(match value_def.kind {
        ValueKind::Number { min, max } => {
            Value::Number(value.as_f64().ok_or_else(refused)?.clamp(min, max))
        }
        ValueKind::Whole { min, max } => {
            Value::Number(value.as_f64().ok_or_else(refused)?.round().clamp(min, max))
        }
        ValueKind::Bool => Value::Bool(value.as_bool().ok_or_else(refused)?),
        ValueKind::Color => {
            let channels: Vec<f32> = value
                .as_array()
                .ok_or_else(refused)?
                .iter()
                .map(|channel| channel.as_f64().map(|c| c as f32))
                .collect::<Option<_>>()
                .ok_or_else(refused)?;
            match channels.as_slice() {
                [r, g, b] => Value::Color([*r, *g, *b, 1.0]),
                [r, g, b, a] => Value::Color([*r, *g, *b, *a]),
                _ => return Err(refused()),
            }
        }
        ValueKind::Choice { options } => {
            let text = value.as_str().ok_or_else(refused)?;
            if !options.contains(&text) {
                return Err(format!(
                    "{kind}.{name} must be one of {}",
                    options.join(", ")
                ));
            }
            Value::Text(text.to_owned())
        }
        ValueKind::Text | ValueKind::Code | ValueKind::Image => {
            Value::Text(value.as_str().ok_or_else(refused)?.to_owned())
        }
        ValueKind::Stops => {
            let stops: Vec<asterune_texture_graph::Stop> =
                serde_json::from_value(value.clone()).map_err(|_| refused())?;
            if stops.is_empty() {
                return Err(format!("{kind}.{name} requires at least one gradient stop"));
            }
            Value::Stops(stops)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn edits(value: serde_json::Value) -> Vec<Edit> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn add_connect_and_set_build_chain() {
        let mut graph = Graph::default();
        let made = apply(
            &mut graph,
            edits(json!([
                { "op": "add", "kind": "Noise", "at": [0, 0], "values": { "scale": 900 } },
                { "op": "add", "kind": "Output", "at": [200, 0], "from": 1 },
                { "op": "set", "id": 1, "name": "octaves", "value": 3.6 },
            ])),
        )
        .unwrap();
        assert_eq!(made, vec![1, 2]);
        let noise = graph.node(1).unwrap();
        assert_eq!(
            noise.values["scale"],
            Value::Number(256.0),
            "clamped to the node's range"
        );
        assert_eq!(
            noise.values["octaves"],
            Value::Number(4.0),
            "a whole number"
        );
        assert_eq!(graph.node(2).unwrap().inputs["input"], 1);
        assert_eq!(graph.outputs(), vec!["BaseColor".to_owned()]);
    }

    #[test]
    fn invalid_list_is_rejected_atomically() {
        let mut graph = Graph::default();
        apply(
            &mut graph,
            edits(json!([{ "op": "add", "kind": "Invert", "at": [0, 0] }])),
        )
        .unwrap();
        apply(
            &mut graph,
            edits(json!([{ "op": "add", "kind": "Invert", "at": [0, 0], "from": 1 }])),
        )
        .unwrap();
        let before = graph.clone();
        let mut trial = graph.clone();
        let loop_back = apply(
            &mut trial,
            edits(json!([
                { "op": "move", "moves": [{ "id": 1, "at": [50, 50] }] },
                { "op": "connect", "from": 2, "to": 1, "input": "input" },
            ])),
        );
        assert!(loop_back.unwrap_err().contains("cycle"));
        assert_eq!(graph, before, "the caller keeps its graph on a refusal");
        assert!(
            apply(
                &mut trial.clone(),
                edits(json!([{ "op": "connect", "from": 1, "to": 2, "input": "nope" }]))
            )
            .unwrap_err()
            .contains("no input nope")
        );
        assert!(
            apply(
                &mut trial,
                edits(json!([{ "op": "set", "id": 1, "name": "x", "value": 1 }]))
            )
            .is_err()
        );
    }

    #[test]
    fn exposed_parameter_inherits_current_value() {
        let mut graph = Graph::default();
        apply(
            &mut graph,
            edits(json!([
                { "op": "add", "kind": "Color", "at": [0, 0], "values": { "color": [0.2, 0.4, 0.6] } },
                { "op": "expose", "id": 1, "name": "color" },
            ])),
        )
        .unwrap();
        assert_eq!(graph.parameters.len(), 1);
        assert_eq!(graph.parameters[0].name, "Color");
        assert_eq!(
            graph.parameters[0].default,
            Value::Color([0.2, 0.4, 0.6, 1.0])
        );
        assert_eq!(
            graph.node(1).unwrap().values["color"],
            Value::Parameter {
                parameter: "Color".into()
            }
        );
        apply(
            &mut graph,
            edits(json!([{ "op": "setParameter", "name": "Color", "rename": "Tint", "default": [1, 0, 0, 1] }])),
        )
        .unwrap();
        assert_eq!(
            graph.node(1).unwrap().values["color"],
            Value::Parameter {
                parameter: "Tint".into()
            },
            "a rename follows its uses"
        );
        apply(
            &mut graph,
            edits(json!([{ "op": "removeParameter", "name": "Tint" }])),
        )
        .unwrap();
        assert!(graph.parameters.is_empty());
        assert_eq!(
            graph.node(1).unwrap().values["color"],
            Value::Color([1.0, 0.0, 0.0, 1.0]),
            "its uses keep its default"
        );
        assert!(
            apply(
                &mut graph,
                edits(json!([{ "op": "addParameter", "name": "seed", "default": 1 }]))
            )
            .unwrap_err()
            .contains("reserved graph parameter")
        );
    }

    #[test]
    fn duplicate_nodes_remap_connections_and_rename_outputs() {
        let mut graph = Graph::default();
        apply(
            &mut graph,
            edits(json!([
                { "op": "add", "kind": "Noise", "at": [0, 0] },
                { "op": "add", "kind": "Invert", "at": [100, 0], "from": 1 },
                { "op": "add", "kind": "Output", "at": [200, 0], "from": 2 },
            ])),
        )
        .unwrap();
        let made = apply(
            &mut graph,
            edits(json!([{ "op": "duplicate", "ids": [2, 3] }])),
        )
        .unwrap();
        assert_eq!(made, vec![4, 5]);
        assert_eq!(
            graph.node(4).unwrap().inputs["input"],
            1,
            "fed from outside as before"
        );
        assert_eq!(graph.node(5).unwrap().inputs["input"], 4, "fed by the copy");
        assert_eq!(
            graph.outputs(),
            vec!["BaseColor".to_owned(), "Output2".to_owned()]
        );
        apply(&mut graph, edits(json!([{ "op": "remove", "ids": [4] }]))).unwrap();
        assert!(
            graph.node(5).unwrap().inputs.is_empty(),
            "wires from a removed node go"
        );
    }
}
