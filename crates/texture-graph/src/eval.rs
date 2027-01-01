use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use glam::Vec4;

use crate::model::{Graph, Node, Value};
use crate::nodes::{Run, ShaderRunner, Unmade, node_def};
use crate::picture::Picture;

pub type Overrides = BTreeMap<String, Value>;

pub struct Env<'a> {
    pub load: &'a (dyn Fn(&str) -> Result<Picture, Unmade> + Sync),
    pub shader: Option<&'a dyn ShaderRunner>,
}

#[derive(Default)]
pub struct Evaluation {
    pub pictures: HashMap<u32, Arc<Picture>>,
    pub issues: Vec<(u32, String)>,
    pub waiting: Vec<u32>,
}

#[derive(Default)]
pub struct Evaluator {
    cache: HashMap<u64, (Arc<Picture>, Option<String>, u64)>,
    round: u64,
}

const KEPT: usize = 192;

impl Evaluator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn evaluate(
        &mut self,
        graph: &Graph,
        wanted: &[u32],
        size: (u32, u32),
        overrides: &Overrides,
        env: &Env,
    ) -> Evaluation {
        self.round += 1;
        let mut order = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let roots: Vec<u32> = if wanted.is_empty() {
            graph.nodes.iter().map(|node| node.id).collect()
        } else {
            wanted.to_vec()
        };
        for id in roots {
            visit(graph, id, &mut seen, &mut order, 0);
        }
        let seed = match overrides.get("seed").and_then(Value::number) {
            Some(seed) => seed as i64 as u32,
            None => graph.seed,
        };
        let (width, height) = (
            size.0.clamp(1, crate::model::MAX_SIDE),
            size.1.clamp(1, crate::model::MAX_SIDE),
        );
        let mut keys: HashMap<u32, u64> = HashMap::new();
        let mut out = Evaluation::default();
        for id in order {
            let Some(node) = graph.node(id) else {
                continue;
            };
            let Some(def) = node_def(&node.kind) else {
                out.issues
                    .push((id, format!("there is no {} node", node.kind)));
                out.pictures.insert(
                    id,
                    Arc::new(Picture::filled(
                        width,
                        height,
                        Vec4::new(1.0, 0.0, 1.0, 1.0),
                    )),
                );
                continue;
            };
            let values = resolve(graph, node, overrides);
            let inputs: Vec<Option<u32>> = def
                .inputs
                .iter()
                .map(|name| {
                    node.inputs
                        .get(*name)
                        .copied()
                        .filter(|from| graph.node(*from).is_some())
                })
                .collect();
            let key = {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                node.kind.hash(&mut hasher);
                serde_json::to_string(&values)
                    .unwrap_or_default()
                    .hash(&mut hasher);
                for input in &inputs {
                    input.and_then(|from| keys.get(&from)).hash(&mut hasher);
                }
                (width, height, seed).hash(&mut hasher);
                if node.kind == "Image" {
                    asterune_core_types::assets::library_generation().hash(&mut hasher);
                    asterune_core_types::assets::touched_count().hash(&mut hasher);
                }
                hasher.finish()
            };
            keys.insert(id, key);
            if let Some((picture, issue, used)) = self.cache.get_mut(&key) {
                *used = self.round;
                out.pictures.insert(id, Arc::clone(picture));
                if let Some(issue) = issue {
                    out.issues.push((id, issue.clone()));
                }
                continue;
            }
            if inputs
                .iter()
                .flatten()
                .any(|from| out.waiting.contains(from))
            {
                out.waiting.push(id);
                continue;
            }
            let run = Run {
                width,
                height,
                seed,
                values: &values,
                inputs: inputs
                    .iter()
                    .map(|input| input.and_then(|from| out.pictures.get(&from).cloned()))
                    .collect(),
                key,
                load: env.load,
                shader: env.shader,
                issue: Mutex::new(None),
                later: AtomicBool::new(false),
            };
            let picture = Arc::new((def.run)(&run));
            if run.later.into_inner() {
                out.waiting.push(id);
                continue;
            }
            let issue = run.issue.into_inner().ok().flatten();
            if let Some(issue) = &issue {
                out.issues.push((id, issue.clone()));
            }
            self.cache
                .insert(key, (Arc::clone(&picture), issue, self.round));
            out.pictures.insert(id, picture);
        }
        self.trim();
        out
    }

    fn trim(&mut self) {
        if self.cache.len() <= KEPT {
            return;
        }
        let mut rounds: Vec<u64> = self.cache.values().map(|(_, _, used)| *used).collect();
        rounds.sort_unstable();
        let keep_from = rounds[rounds.len() - KEPT];
        self.cache.retain(|_, (_, _, used)| *used >= keep_from);
    }

    pub fn cached(&self) -> usize {
        self.cache.len()
    }
}

fn visit(
    graph: &Graph,
    id: u32,
    seen: &mut std::collections::HashSet<u32>,
    order: &mut Vec<u32>,
    depth: usize,
) {
    if depth > crate::model::MAX_NODES || !seen.insert(id) {
        return;
    }
    if let Some(node) = graph.node(id) {
        for from in node.inputs.values() {
            visit(graph, *from, seen, order, depth + 1);
        }
        order.push(id);
    }
}

pub fn resolve(graph: &Graph, node: &Node, overrides: &Overrides) -> BTreeMap<&'static str, Value> {
    let mut values = BTreeMap::new();
    let Some(def) = node_def(&node.kind) else {
        return values;
    };
    for value in def.values {
        let set = match node.values.get(value.name) {
            Some(Value::Parameter { parameter }) => {
                overrides.get(parameter).cloned().or_else(|| {
                    graph
                        .parameters
                        .iter()
                        .find(|p| &p.name == parameter)
                        .map(|p| p.default.clone())
                })
            }
            other => other.cloned(),
        };
        values.insert(value.name, set.unwrap_or_else(|| value.default.value()));
    }
    values
}

pub fn parse_overrides(graph: &Graph, query: &str) -> (Overrides, Option<u32>) {
    let mut overrides = Overrides::new();
    let mut size = None;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (name, text) = pair.split_once('=').unwrap_or((pair, ""));
        if name == "size" {
            size = text
                .parse::<u32>()
                .ok()
                .map(|side| side.clamp(1, crate::model::MAX_SIDE));
            continue;
        }
        if name == "seed" {
            if let Ok(seed) = text.parse::<f64>() {
                overrides.insert("seed".into(), Value::Number(seed));
            }
            continue;
        }
        let Some(parameter) = graph.parameters.iter().find(|p| p.name == name) else {
            continue;
        };
        let value = match parameter.default {
            Value::Color(_) => parse_color(text).map(Value::Color),
            Value::Bool(_) => Some(Value::Bool(matches!(text, "1" | "true"))),
            Value::Text(_) => Some(Value::Text(text.to_owned())),
            _ => text
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .map(|value| {
                    let low = parameter.min.unwrap_or(f64::MIN);
                    let high = parameter.max.unwrap_or(f64::MAX);
                    Value::Number(value.clamp(low, high))
                }),
        };
        if let Some(value) = value {
            overrides.insert(name.to_owned(), value);
        }
    }
    (overrides, size)
}

pub fn parse_color(text: &str) -> Option<[f32; 4]> {
    let text = text.trim().trim_start_matches('#');
    if text.contains(',') {
        let parts: Vec<f32> = text
            .split(',')
            .map(|part| part.trim().parse::<f32>())
            .collect::<Result<_, _>>()
            .ok()?;
        return match parts.as_slice() {
            [r, g, b] => Some([*r, *g, *b, 1.0]),
            [r, g, b, a] => Some([*r, *g, *b, *a]),
            _ => None,
        };
    }
    if !(text.len() == 6 || text.len() == 8) || !text.is_ascii() {
        return None;
    }
    let byte = |at: usize| {
        u8::from_str_radix(&text[at..at + 2], 16)
            .ok()
            .map(|byte| f32::from(byte) / 255.0)
    };
    Some([
        byte(0)?,
        byte(2)?,
        byte(4)?,
        if text.len() == 8 { byte(6)? } else { 1.0 },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Parameter;

    fn no_images(source: &str) -> Result<Picture, Unmade> {
        Err(Unmade::Failed(format!("no {source}")))
    }

    fn env() -> Env<'static> {
        Env {
            load: &no_images,
            shader: None,
        }
    }

    fn node(id: u32, kind: &str, values: &[(&str, Value)], inputs: &[(&str, u32)]) -> Node {
        Node {
            id,
            kind: kind.into(),
            position: [0.0; 2],
            values: values
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.clone()))
                .collect(),
            inputs: inputs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
        }
    }

    fn graph(nodes: Vec<Node>) -> Graph {
        Graph {
            width: 32,
            height: 32,
            nodes,
            ..Graph::default()
        }
    }

    #[test]
    fn chain_evaluates_in_order() {
        let graph = graph(vec![
            node(3, "Output", &[], &[("input", 2)]),
            node(2, "Invert", &[], &[("input", 1)]),
            node(
                1,
                "Color",
                &[("color", Value::Color([0.25, 0.5, 1.0, 1.0]))],
                &[],
            ),
        ]);
        let done = Evaluator::new().evaluate(&graph, &[3], (8, 8), &Overrides::new(), &env());
        assert_eq!(done.pictures[&3].texels[0], Vec4::new(0.75, 0.5, 0.0, 1.0));
        assert!(done.issues.is_empty());
    }

    #[test]
    fn graph_edit_recomputes_only_downstream_nodes() {
        let mut graph = graph(vec![
            node(1, "Noise", &[("scale", Value::Number(4.0))], &[]),
            node(
                2,
                "Color",
                &[("color", Value::Color([1.0, 0.0, 0.0, 1.0]))],
                &[],
            ),
            node(
                3,
                "Blend",
                &[("mode", Value::Text("Multiply".into()))],
                &[("background", 1), ("foreground", 2)],
            ),
        ]);
        let mut evaluator = Evaluator::new();
        let first = evaluator.evaluate(&graph, &[3], (16, 16), &Overrides::new(), &env());
        graph
            .node_mut(2)
            .unwrap()
            .values
            .insert("color".into(), Value::Color([0.0, 1.0, 0.0, 1.0]));
        let second = evaluator.evaluate(&graph, &[3], (16, 16), &Overrides::new(), &env());
        assert!(
            Arc::ptr_eq(&first.pictures[&1], &second.pictures[&1]),
            "the noise was kept"
        );
        assert!(
            !Arc::ptr_eq(&first.pictures[&3], &second.pictures[&3]),
            "the blend was remade"
        );
        let texel = second.pictures[&3].texels[5];
        assert_eq!(
            (texel.x, texel.z),
            (0.0, 0.0),
            "noise times green has no red or blue"
        );
        assert!(texel.y > 0.0);
    }

    #[test]
    fn parameter_values_are_per_use() {
        let mut graph = graph(vec![node(
            1,
            "Color",
            &[(
                "color",
                Value::Parameter {
                    parameter: "Tint".into(),
                },
            )],
            &[],
        )]);
        graph.parameters.push(Parameter {
            name: "Tint".into(),
            default: Value::Color([1.0, 0.0, 0.0, 1.0]),
            min: None,
            max: None,
        });
        let mut evaluator = Evaluator::new();
        let plain = evaluator.evaluate(&graph, &[], (4, 4), &Overrides::new(), &env());
        assert_eq!(
            plain.pictures[&1].texels[0],
            Vec4::new(1.0, 0.0, 0.0, 1.0),
            "the default"
        );
        let (overrides, size) = parse_overrides(&graph, "Tint=00ff80&size=64&Unknown=3");
        assert_eq!(size, Some(64));
        let tinted = evaluator.evaluate(&graph, &[], (4, 4), &overrides, &env());
        let texel = tinted.pictures[&1].texels[0];
        assert!(
            texel.distance(Vec4::new(0.0, 1.0, 128.0 / 255.0, 1.0)) < 1e-6,
            "{texel}"
        );
    }

    #[test]
    fn seed_changes_generators() {
        let graph = graph(vec![node(1, "Noise", &[], &[])]);
        let mut evaluator = Evaluator::new();
        let a = evaluator.evaluate(&graph, &[], (16, 16), &Overrides::new(), &env());
        let b = evaluator.evaluate(
            &graph,
            &[],
            (16, 16),
            &[("seed".to_owned(), Value::Number(5.0))].into(),
            &env(),
        );
        assert_ne!(a.pictures[&1].texels, b.pictures[&1].texels);
    }

    #[test]
    fn problems_are_reported_per_node() {
        let graph = graph(vec![
            node(
                1,
                "Image",
                &[("image", Value::Text("asset://Images/missing.png".into()))],
                &[],
            ),
            node(2, "Nonsense", &[], &[]),
            node(3, "Custom", &[], &[("a", 1)]),
        ]);
        let done = Evaluator::new().evaluate(&graph, &[], (4, 4), &Overrides::new(), &env());
        let issue = |id: u32| {
            done.issues
                .iter()
                .find(|(at, _)| *at == id)
                .map(|(_, text)| text.clone())
        };
        assert!(issue(1).unwrap().contains("missing.png"));
        assert!(issue(2).unwrap().contains("Nonsense"));
        assert!(
            issue(3).unwrap().contains("GPU"),
            "no GPU: the custom node says so"
        );
        assert_eq!(
            done.pictures[&3].texels, done.pictures[&1].texels,
            "and passes its first input through"
        );
    }

    #[derive(Default)]
    struct AnswersLater(Mutex<crate::ShadingQueue>);

    impl ShaderRunner for AnswersLater {
        fn run(&self, shading: crate::Shading) -> Result<Picture, Unmade> {
            self.0.lock().unwrap().ask(shading)
        }
    }

    #[test]
    fn downstream_nodes_wait_for_pending_custom_node() {
        let grey = [0.25, 0.25, 0.25, 1.0];
        let graph = graph(vec![
            node(1, "Color", &[("color", Value::Color(grey))], &[]),
            node(2, "Custom", &[], &[("a", 1)]),
            node(3, "Invert", &[], &[("input", 2)]),
            node(4, "Output", &[], &[("input", 3)]),
        ]);
        let runner = AnswersLater::default();
        let env = Env {
            load: &no_images,
            shader: Some(&runner),
        };
        let mut evaluator = Evaluator::new();
        let mut evaluate = || evaluator.evaluate(&graph, &[], (4, 4), &Overrides::new(), &env);

        let early = evaluate();
        assert_eq!(early.waiting, [2, 3, 4]);
        assert_eq!(early.pictures.keys().copied().collect::<Vec<_>>(), [1]);
        assert!(early.issues.is_empty());
        assert_eq!(evaluate().waiting, [2, 3, 4]);

        let asked = runner.0.lock().unwrap().start().unwrap();
        assert_eq!(
            asked.inputs[0].as_ref().unwrap().texels[0],
            Vec4::from_array(grey)
        );
        assert!(
            runner.0.lock().unwrap().start().is_none(),
            "asking twice queues it once"
        );
        let red = Picture::filled(4, 4, Vec4::new(1.0, 0.0, 0.0, 1.0));
        runner.0.lock().unwrap().finish(Ok(red));

        for _ in 0..2 {
            let done = evaluate();
            assert!(done.waiting.is_empty());
            assert_eq!(done.pictures[&4].texels[0], Vec4::new(0.0, 1.0, 1.0, 1.0));
        }
        assert!(
            runner.0.lock().unwrap().start().is_none(),
            "the made picture is kept"
        );
    }

    #[test]
    fn deferred_compile_error_identifies_node() {
        let graph = graph(vec![node(7, "Custom", &[], &[])]);
        let runner = AnswersLater::default();
        let env = Env {
            load: &no_images,
            shader: Some(&runner),
        };
        let mut evaluator = Evaluator::new();
        evaluator.evaluate(&graph, &[], (4, 4), &Overrides::new(), &env);
        {
            let mut queue = runner.0.lock().unwrap();
            queue.start().unwrap();
            queue.finish(Err("expected ')'".into()));
        }
        let done = evaluator.evaluate(&graph, &[], (4, 4), &Overrides::new(), &env);
        assert_eq!(done.issues, [(7, "expected ')'".to_owned())]);
        assert!(done.pictures.contains_key(&7));
    }

    #[test]
    fn colours_parse_three_ways() {
        assert_eq!(parse_color("ff0000"), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(
            parse_color("#00000080").map(|c| (c[3] * 255.0).round()),
            Some(128.0)
        );
        assert_eq!(parse_color("0.5,0.25,1"), Some([0.5, 0.25, 1.0, 1.0]));
        assert_eq!(parse_color("red"), None);
    }
}
