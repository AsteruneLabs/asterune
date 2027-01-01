use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const MAX_SIDE: u32 = 4096;
pub const MAX_NODES: usize = 512;
pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Graph {
    #[serde(default = "version")]
    pub version: u32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub seed: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<Parameter>,
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exports: Vec<Export>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Export {
    pub output: String,
    pub format: String,
    pub file: String,
    pub made_from: u64,
}

fn version() -> u32 {
    VERSION
}

impl Default for Graph {
    fn default() -> Self {
        Self {
            version: VERSION,
            width: 1024,
            height: 1024,
            seed: 0,
            parameters: Vec::new(),
            nodes: Vec::new(),
            exports: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Parameter {
    pub name: String,
    pub default: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub id: u32,
    pub kind: String,
    #[serde(default)]
    pub position: [f32; 2],
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Value>,
    /// The node feeding each input, by input name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    pub at: f32,
    pub color: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Number(f64),
    Bool(bool),
    Color([f32; 4]),
    Stops(Vec<Stop>),
    Parameter { parameter: String },
    Text(String),
}

impl Value {
    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            Self::Bool(value) => Some(f64::from(u8::from(*value))),
            _ => None,
        }
    }
}

impl Graph {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let graph: Self = serde_json::from_slice(bytes)
            .map_err(|error| format!("not a texture graph: {error}"))?;
        graph.check()?;
        Ok(graph)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a graph serialises")
    }

    pub fn check(&self) -> Result<(), String> {
        if self.version > VERSION {
            return Err(format!(
                "made by a newer Asterune (graph version {})",
                self.version
            ));
        }
        if !(1..=MAX_SIDE).contains(&self.width) || !(1..=MAX_SIDE).contains(&self.height) {
            return Err(format!("its size must be 1 to {MAX_SIDE} a side"));
        }
        if self.nodes.len() > MAX_NODES {
            return Err(format!("it has more than {MAX_NODES} nodes"));
        }
        let mut ids = std::collections::HashSet::new();
        for node in &self.nodes {
            if !ids.insert(node.id) {
                return Err(format!("two nodes are numbered {}", node.id));
            }
        }
        if let Some(loop_at) = self.cycle() {
            return Err(format!("node {loop_at} feeds itself"));
        }
        Ok(())
    }

    pub fn content_hash(&self) -> u64 {
        let mut plain = self.clone();
        plain.exports.clear();
        for node in &mut plain.nodes {
            node.position = [0.0; 2];
        }
        serde_json::to_string(&plain)
            .unwrap_or_default()
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
            })
    }

    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn node_mut(&mut self, id: u32) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    pub fn next_id(&self) -> u32 {
        self.nodes.iter().map(|node| node.id + 1).max().unwrap_or(1)
    }

    pub fn outputs(&self) -> Vec<String> {
        self.nodes
            .iter()
            .filter(|node| node.kind == "Output")
            .map(output_name)
            .collect()
    }

    pub fn output_node(&self, name: &str) -> Option<&Node> {
        self.nodes
            .iter()
            .filter(|node| node.kind == "Output")
            .find(|node| name.is_empty() || output_name(node) == name)
    }

    pub fn cycle(&self) -> Option<u32> {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            Open,
            Done,
        }
        fn visit(graph: &Graph, id: u32, marks: &mut BTreeMap<u32, Mark>) -> Option<u32> {
            match marks.get(&id) {
                Some(Mark::Open) => return Some(id),
                Some(Mark::Done) => return None,
                None => {}
            }
            marks.insert(id, Mark::Open);
            if let Some(node) = graph.node(id) {
                for from in node.inputs.values() {
                    if let Some(found) = visit(graph, *from, marks) {
                        return Some(found);
                    }
                }
            }
            marks.insert(id, Mark::Done);
            None
        }
        let mut marks = BTreeMap::new();
        self.nodes
            .iter()
            .find_map(|node| visit(self, node.id, &mut marks))
    }
}

pub fn surface_map(name: &str, usage: &str) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    Some(if has(&["normal"]) || usage == "Normal" {
        "NormalMap"
    } else if has(&["rough"]) {
        "RoughnessMap"
    } else if has(&["metal"]) {
        "MetalnessMap"
    } else if has(&["emiss", "emit", "glow"]) {
        "EmissiveMask"
    } else if has(&["occlusion", "ao"]) {
        "OcclusionMap"
    } else if has(&["color", "colour", "albedo", "diffuse", "base"]) || usage == "Color" {
        "ColorMap"
    } else {
        return None;
    })
}

impl Graph {
    pub fn reads(&self) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        for node in self.nodes.iter().filter(|node| node.kind == "Image") {
            let text = match node.values.get("image") {
                Some(Value::Text(text)) => Some(text.as_str()),
                Some(Value::Parameter { parameter }) => self
                    .parameters
                    .iter()
                    .find(|known| known.name == *parameter)
                    .and_then(|known| match &known.default {
                        Value::Text(text) => Some(text.as_str()),
                        _ => None,
                    }),
                _ => None,
            };
            let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
                continue;
            };
            let path = text
                .find(['#', '?'])
                .map_or(text, |at| &text[..at])
                .to_owned();
            if !found.contains(&path) {
                found.push(path);
            }
        }
        found
    }

    pub fn surface_outputs(&self) -> Vec<(&'static str, String)> {
        let mut found: Vec<(&'static str, String)> = Vec::new();
        for node in self.nodes.iter().filter(|node| node.kind == "Output") {
            let name = output_name(node);
            let usage = match node.values.get("usage") {
                Some(Value::Text(usage)) => usage.as_str(),
                _ => "Color",
            };
            if let Some(map) = surface_map(&name, usage)
                && !found.iter().any(|(taken, _)| *taken == map)
            {
                found.push((map, name));
            }
        }
        found
    }
}

pub fn output_name(node: &Node) -> String {
    match node.values.get("name") {
        Some(Value::Text(name)) if !name.trim().is_empty() => name.trim().to_owned(),
        _ => format!("Output{}", node.id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphs_round_trip_through_json() {
        let json = r#"{
            "width": 256, "height": 128, "seed": 7,
            "parameters": [{ "name": "Tint", "default": [1, 0.5, 0, 1] }],
            "nodes": [
                { "id": 1, "kind": "Noise", "position": [0, 0], "values": { "scale": 4, "tint": { "parameter": "Tint" } } },
                { "id": 2, "kind": "Ramp", "values": { "stops": [{ "at": 0, "color": [0, 0, 0, 1] }, { "at": 1, "color": [1, 1, 1, 1] }] }, "inputs": { "input": 1 } },
                { "id": 3, "kind": "Output", "values": { "name": "BaseColor" }, "inputs": { "input": 2 } }
            ]
        }"#;
        let graph = Graph::parse(json.as_bytes()).unwrap();
        assert_eq!(
            graph.node(1).unwrap().values["tint"],
            Value::Parameter {
                parameter: "Tint".into()
            }
        );
        assert!(
            matches!(graph.node(2).unwrap().values["stops"], Value::Stops(ref stops) if stops.len() == 2)
        );
        assert_eq!(
            graph.parameters[0].default,
            Value::Color([1.0, 0.5, 0.0, 1.0])
        );
        assert_eq!(graph.outputs(), vec!["BaseColor".to_owned()]);
        assert_eq!(Graph::parse(graph.to_json().as_bytes()).unwrap(), graph);
    }

    #[test]
    fn outputs_fill_surface_maps_by_name_then_usage() {
        let output = |id: u32, name: &str, usage: &str| Node {
            id,
            kind: "Output".into(),
            position: [0.0; 2],
            values: [
                ("name".to_owned(), Value::Text(name.into())),
                ("usage".to_owned(), Value::Text(usage.into())),
            ]
            .into(),
            inputs: BTreeMap::new(),
        };
        let graph = Graph {
            nodes: vec![
                output(1, "BaseColor", "Color"),
                output(2, "Height", "Data"),
                output(3, "Bump", "Normal"),
                output(4, "Roughness", "Data"),
                output(5, "Tint", "Color"),
                output(6, "AO", "Data"),
            ],
            ..Graph::default()
        };
        assert_eq!(
            graph.surface_outputs(),
            vec![
                ("ColorMap", "BaseColor".to_owned()),
                ("NormalMap", "Bump".to_owned()),
                ("RoughnessMap", "Roughness".to_owned()),
                ("OcclusionMap", "AO".to_owned()),
            ],
            "Height fills nothing; the second colour output loses to the first"
        );
    }

    #[test]
    fn moving_node_keeps_content_hash() {
        let mut graph = Graph::default();
        graph.nodes.push(Node {
            id: 1,
            kind: "Noise".into(),
            position: [0.0; 2],
            values: BTreeMap::new(),
            inputs: BTreeMap::new(),
        });
        let before = graph.content_hash();
        graph.nodes[0].position = [40.0, 80.0];
        assert_eq!(graph.content_hash(), before);
        graph.seed = 3;
        assert_ne!(graph.content_hash(), before);
    }

    #[test]
    fn loops_and_oversize_are_rejected() {
        let mut graph = Graph::default();
        graph.nodes.push(Node {
            id: 1,
            kind: "Invert".into(),
            position: [0.0; 2],
            values: BTreeMap::new(),
            inputs: [("input".into(), 2)].into(),
        });
        graph.nodes.push(Node {
            id: 2,
            kind: "Invert".into(),
            position: [0.0; 2],
            values: BTreeMap::new(),
            inputs: [("input".into(), 1)].into(),
        });
        assert!(graph.check().unwrap_err().contains("feeds itself"));
        let big = Graph {
            width: MAX_SIDE + 1,
            ..Graph::default()
        };
        assert!(big.check().is_err());
    }
}
