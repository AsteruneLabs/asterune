use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::fmt;

use asterune_runtime::world_api::WorldRead;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Resource {
    EntityVisibility,
    LocalShadows,
    SunShadows,
    Atmosphere,
    Clouds,
    Environment,
    Caustics,
    Ocean,
    ReflectionProbes,
    GlobalIllumination,
    VolumetricFog,
    Visibility,
    SceneDepth,
    DepthPyramid,
    ScreenLighting,
    CloudsInView,
    LightClusters,
    Particles,
    PlanarReflection,
    SceneColor,
    LensColor,
    Exposure,
    Display,
    SceneFrames,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    None,
    Read,
    Write,
}

impl Resource {
    pub const ALL: [Resource; 24] = [
        Self::EntityVisibility,
        Self::LocalShadows,
        Self::SunShadows,
        Self::Atmosphere,
        Self::Clouds,
        Self::Environment,
        Self::Caustics,
        Self::Ocean,
        Self::ReflectionProbes,
        Self::GlobalIllumination,
        Self::VolumetricFog,
        Self::Visibility,
        Self::SceneDepth,
        Self::DepthPyramid,
        Self::ScreenLighting,
        Self::CloudsInView,
        Self::LightClusters,
        Self::Particles,
        Self::PlanarReflection,
        Self::SceneColor,
        Self::LensColor,
        Self::Exposure,
        Self::Display,
        Self::SceneFrames,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::EntityVisibility => "entities.visible",
            Self::LocalShadows => "shadows.local",
            Self::SunShadows => "shadows.sun",
            Self::Atmosphere => "sky.atmosphere",
            Self::Clouds => "sky.clouds",
            Self::Environment => "sky.environment",
            Self::Caustics => "water.caustics",
            Self::Ocean => "water.ocean",
            Self::ReflectionProbes => "probes.reflection",
            Self::GlobalIllumination => "lighting.gi",
            Self::VolumetricFog => "fog.volume",
            Self::Visibility => "scene.visible",
            Self::SceneDepth => "scene.depth",
            Self::DepthPyramid => "scene.depth_pyramid",
            Self::ScreenLighting => "lighting.screen",
            Self::CloudsInView => "sky.clouds_in_view",
            Self::LightClusters => "lighting.clusters",
            Self::Particles => "particles",
            Self::PlanarReflection => "reflections.planar",
            Self::SceneColor => "scene.color",
            Self::LensColor => "lens.color",
            Self::Exposure => "lens.exposure",
            Self::Display => "display",
            Self::SceneFrames => "interface.scene_frames",
        }
    }

    pub const fn game_access(self) -> Access {
        match self {
            Self::SceneColor | Self::LensColor | Self::Display => Access::Write,
            Self::SceneDepth | Self::Exposure => Access::Read,
            _ => Access::None,
        }
    }
}

impl fmt::Display for Resource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    Shadows,
    World,
    Lens,
    Display,
    Interface,
}

impl Stage {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Shadows => "shadows",
            Self::World => "world",
            Self::Lens => "lens",
            Self::Display => "display",
            Self::Interface => "interface",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    View,
    Frame,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contract {
    pub(crate) reads: Vec<Resource>,
    pub(crate) writes: Vec<Resource>,
    pub(crate) after: Vec<String>,
    pub(crate) before: Vec<String>,
    pub(crate) scope: Scope,
    pub(crate) history: bool,
    pub(crate) side_effects: bool,
}

impl Contract {
    pub fn produces(resource: Resource) -> Self {
        Self::default().writes(resource)
    }

    pub fn modifies(resource: Resource) -> Self {
        Self::default().reads(resource).writes(resource)
    }

    pub fn reads(mut self, resource: Resource) -> Self {
        if !self.reads.contains(&resource) {
            self.reads.push(resource);
        }
        self
    }

    pub fn writes(mut self, resource: Resource) -> Self {
        if !self.writes.contains(&resource) {
            self.writes.push(resource);
        }
        self
    }

    pub fn after(mut self, id: impl Into<String>) -> Self {
        self.after.push(id.into());
        self
    }

    pub fn before(mut self, id: impl Into<String>) -> Self {
        self.before.push(id.into());
        self
    }

    pub fn per_frame(mut self) -> Self {
        self.scope = Scope::Frame;
        self
    }

    pub fn history(mut self) -> Self {
        self.history = true;
        self
    }

    pub fn side_effects(mut self) -> Self {
        self.side_effects = true;
        self
    }

    fn reads_resource(&self, resource: Resource) -> bool {
        self.reads.contains(&resource)
    }

    fn writes_resource(&self, resource: Resource) -> bool {
        self.writes.contains(&resource)
    }

    fn produces_resource(&self, resource: Resource) -> bool {
        self.writes_resource(resource) && !self.reads_resource(resource)
    }
}

#[derive(Default)]
pub struct Extracted {
    values: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl Extracted {
    pub fn insert<T: Any + Send + Sync>(&mut self, value: T) {
        self.values.insert(TypeId::of::<T>(), Box::new(value));
    }

    pub fn get<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.values
            .get(&TypeId::of::<T>())
            .and_then(|value| value.downcast_ref())
    }

    pub fn remove<T: Any + Send + Sync>(&mut self) -> Option<T> {
        self.values
            .remove(&TypeId::of::<T>())
            .and_then(|value| value.downcast().ok())
            .map(|value| *value)
    }
}

impl fmt::Debug for Extracted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Extracted")
            .field("values", &self.values.len())
            .finish()
    }
}

pub trait RenderExtract: Send + Sync + 'static {
    fn extract(&mut self, scene: WorldRead<'_>, frame: &mut Extracted);
}

pub struct PrepareContext<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub extracted: &'a Extracted,
    pub size: (u32, u32),
    pub time: f32,
}

pub trait RenderPrepare: Send + Sync + 'static {
    fn prepare(&mut self, context: &mut PrepareContext<'_>);
}

pub struct PassContext<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub encoder: &'a mut wgpu::CommandEncoder,
    pub input: Option<&'a wgpu::TextureView>,
    pub input_format: wgpu::TextureFormat,
    pub output: &'a wgpu::TextureView,
    pub output_format: wgpu::TextureFormat,
    pub depth: Option<&'a wgpu::TextureView>,
    pub size: (u32, u32),
    pub exposure: f32,
    pub time: f32,
    pub extracted: &'a Extracted,
}

pub trait RenderPass: Send + Sync + 'static {
    fn name(&self) -> &str;

    fn prepare(&mut self, _context: &mut PrepareContext<'_>) {}

    /// Records its work. Pipelines are the pass's to make (the first call
    /// is a good place); the formats it is given do not change while the
    /// renderer lives.
    fn record(&mut self, context: &mut PassContext<'_>);

    fn reset_history(&mut self) {}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphError {
    UnknownPass(String),
    DuplicateName(String),
    NotBuilt(String),
    NotAllowed {
        pass: String,
        resource: Resource,
        access: Access,
    },
    WritesNothing(String),
    NotReplaceable(String),
    AlreadyChanged(String),
    AfterInterface(String),
    MissingInput {
        pass: String,
        resource: Resource,
    },
    MultipleProducers {
        resource: Resource,
        first: String,
        second: String,
    },
    AmbiguousWrites {
        resource: Resource,
        first: String,
        second: String,
    },
    AmbiguousRead {
        resource: Resource,
        reader: String,
        writer: String,
    },
    Cycle(String),
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownPass(id) => write!(f, "no pass is called {id:?}"),
            Self::DuplicateName(id) => write!(f, "two passes are called {id:?}"),
            Self::NotBuilt(id) => write!(
                f,
                "the built-in pass {id:?} is not in this build (its module is left out)"
            ),
            Self::NotAllowed {
                pass,
                resource,
                access,
            } => match access {
                Access::None => write!(
                    f,
                    "{pass}: {resource} is the engine's; a game pass cannot use it"
                ),
                _ => write!(f, "{pass}: a game pass may only read {resource}"),
            },
            Self::WritesNothing(pass) => write!(
                f,
                "{pass}: a game pass writes one picture: scene.color, lens.color or display"
            ),
            Self::NotReplaceable(id) => write!(
                f,
                "{id:?} cannot be replaced: it works on resources only the engine's passes use"
            ),
            Self::AlreadyChanged(id) => {
                write!(
                    f,
                    "{id:?} is already replaced or removed; a game changes it once"
                )
            }
            Self::AfterInterface(pass) => write!(
                f,
                "{pass}: game passes run before the interface, which draws into the frame's own picture"
            ),
            Self::MissingInput { pass, resource } => {
                write!(f, "{pass} reads {resource}, which no pass produces")
            }
            Self::MultipleProducers {
                resource,
                first,
                second,
            } => write!(
                f,
                "{first} and {second} both produce {resource}: remove or replace one"
            ),
            Self::AmbiguousWrites {
                resource,
                first,
                second,
            } => write!(
                f,
                "{first} and {second} both write {resource} in no stated order: give one an after or before"
            ),
            Self::AmbiguousRead {
                resource,
                reader,
                writer,
            } => write!(
                f,
                "{reader} reads {resource}, which {writer} changes, in no stated order: give one an after or before"
            ),
            Self::Cycle(pass) => write!(f, "the stated orders go round in a circle through {pass}"),
        }
    }
}

impl std::error::Error for GraphError {}

#[derive(Clone, Debug)]
pub struct BuiltinPass {
    pub id: &'static str,
    pub stage: Stage,
    pub reads: Vec<Resource>,
    pub writes: Vec<Resource>,
    pub after: Vec<&'static str>,
}

impl BuiltinPass {
    fn contract(&self) -> Contract {
        Contract {
            reads: self.reads.clone(),
            writes: self.writes.clone(),
            after: self.after.iter().map(|id| (*id).to_owned()).collect(),
            ..Contract::default()
        }
    }

    pub fn replaceable(&self) -> bool {
        self.stage < Stage::Interface
            && self.writes.iter().all(|r| r.game_access() == Access::Write)
            && self.reads.iter().all(|r| r.game_access() != Access::None)
    }
}

enum Change {
    Replaced(usize),
    Removed,
}

struct GamePass {
    pass: Box<dyn RenderPass>,
    contract: Contract,
}

#[derive(Default)]
pub struct RenderGraphBuilder {
    passes: Vec<GamePass>,
    changes: Vec<(String, Change)>,
    removed_stages: Vec<Stage>,
    extractors: Vec<Box<dyn RenderExtract>>,
    preparers: Vec<Box<dyn RenderPrepare>>,
}

impl fmt::Debug for RenderGraphBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderGraphBuilder")
            .field(
                "passes",
                &self
                    .passes
                    .iter()
                    .map(|pass| pass.pass.name().to_owned())
                    .collect::<Vec<_>>(),
            )
            .field(
                "changed",
                &self.changes.iter().map(|(id, _)| id).collect::<Vec<_>>(),
            )
            .field("removed_stages", &self.removed_stages)
            .finish()
    }
}

impl RenderGraphBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    fn check_name(&self, name: &str) -> Result<(), GraphError> {
        if self.passes.iter().any(|pass| pass.pass.name() == name)
            || builtin_passes().iter().any(|pass| pass.id == name)
        {
            return Err(GraphError::DuplicateName(name.to_owned()));
        }
        Ok(())
    }

    fn check_access(name: &str, contract: &Contract) -> Result<(), GraphError> {
        for &resource in &contract.reads {
            if resource.game_access() == Access::None {
                return Err(GraphError::NotAllowed {
                    pass: name.to_owned(),
                    resource,
                    access: Access::None,
                });
            }
        }
        for &resource in &contract.writes {
            let access = resource.game_access();
            if access != Access::Write {
                return Err(GraphError::NotAllowed {
                    pass: name.to_owned(),
                    resource,
                    access,
                });
            }
        }
        if contract.writes.len() != 1 {
            return Err(GraphError::WritesNothing(name.to_owned()));
        }
        Ok(())
    }

    pub fn add(
        &mut self,
        pass: impl RenderPass,
        contract: Contract,
    ) -> Result<&mut Self, GraphError> {
        let name = pass.name().to_owned();
        self.check_name(&name)?;
        Self::check_access(&name, &contract)?;
        self.passes.push(GamePass {
            pass: Box::new(pass),
            contract,
        });
        Ok(self)
    }

    fn builtin(&self, id: &str) -> Result<BuiltinPass, GraphError> {
        if self.changes.iter().any(|(changed, _)| changed == id) {
            return Err(GraphError::AlreadyChanged(id.to_owned()));
        }
        builtin_passes()
            .into_iter()
            .find(|pass| pass.id == id)
            .ok_or_else(|| {
                if ALL_BUILTIN_IDS.contains(&id) {
                    GraphError::NotBuilt(id.to_owned())
                } else {
                    GraphError::UnknownPass(id.to_owned())
                }
            })
    }

    pub fn replace(&mut self, id: &str, pass: impl RenderPass) -> Result<&mut Self, GraphError> {
        let builtin = self.builtin(id)?;
        if !builtin.replaceable() {
            return Err(GraphError::NotReplaceable(id.to_owned()));
        }
        let name = pass.name().to_owned();
        self.check_name(&name)?;
        self.passes.push(GamePass {
            pass: Box::new(pass),
            contract: builtin.contract(),
        });
        self.changes
            .push((id.to_owned(), Change::Replaced(self.passes.len() - 1)));
        Ok(self)
    }

    pub fn remove(&mut self, id: &str) -> Result<&mut Self, GraphError> {
        self.builtin(id)?;
        self.changes.push((id.to_owned(), Change::Removed));
        Ok(self)
    }

    pub fn remove_stage(&mut self, stage: Stage) -> &mut Self {
        if !self.removed_stages.contains(&stage) {
            self.removed_stages.push(stage);
        }
        self
    }

    pub fn extract(&mut self, extract: impl RenderExtract) -> &mut Self {
        self.extractors.push(Box::new(extract));
        self
    }

    pub fn prepare(&mut self, prepare: impl RenderPrepare) -> &mut Self {
        self.preparers.push(Box::new(prepare));
        self
    }

    pub fn is_empty(&self) -> bool {
        self.passes.is_empty()
            && self.changes.is_empty()
            && self.removed_stages.is_empty()
            && self.extractors.is_empty()
            && self.preparers.is_empty()
    }

    pub fn compile(self) -> Result<RenderGraph, GraphError> {
        self.compile_over(builtin_passes())
    }

    pub(crate) fn compile_over(
        self,
        builtins: Vec<BuiltinPass>,
    ) -> Result<RenderGraph, GraphError> {
        let mut nodes: Vec<Node> = Vec::new();
        let mut replaced: Vec<Option<usize>> = vec![None; self.passes.len()];
        for builtin in &builtins {
            let change = self.changes.iter().find(|(id, _)| id == builtin.id);
            let removed = self.removed_stages.contains(&builtin.stage)
                || matches!(change, Some((_, Change::Removed)));
            match change {
                Some((_, Change::Replaced(index))) => {
                    replaced[*index] = Some(nodes.len());
                    nodes.push(Node {
                        name: self.passes[*index].pass.name().to_owned(),
                        stage: builtin.stage,
                        contract: self.passes[*index].contract.clone(),
                        step: Step::Game(*index),
                        builtin_id: Some(builtin.id),
                        removed: false,
                    });
                }
                _ => nodes.push(Node {
                    name: builtin.id.to_owned(),
                    stage: builtin.stage,
                    contract: builtin.contract(),
                    step: Step::Builtin(builtin.id),
                    builtin_id: Some(builtin.id),
                    removed,
                }),
            }
        }
        let base = nodes.len();
        let mut anchors: Vec<Option<usize>> = Vec::new();
        for (index, pass) in self.passes.iter().enumerate() {
            if replaced[index].is_some() {
                continue;
            }
            let name = pass.pass.name().to_owned();
            let anchor = if pass.contract.after.is_empty() && pass.contract.before.is_empty() {
                let modified: Vec<Resource> = pass
                    .contract
                    .writes
                    .iter()
                    .copied()
                    .filter(|r| pass.contract.reads_resource(*r))
                    .collect();
                (0..base).rev().find(|&at| {
                    !nodes[at].removed
                        && nodes[at].stage < Stage::Interface
                        && modified
                            .iter()
                            .any(|r| nodes[at].contract.writes_resource(*r))
                })
            } else {
                None
            };
            anchors.push(anchor);
            nodes.push(Node {
                name,
                stage: Stage::Display,
                contract: pass.contract.clone(),
                step: Step::Game(index),
                builtin_id: None,
                removed: false,
            });
        }
        let names: HashMap<&str, usize> = nodes
            .iter()
            .enumerate()
            .flat_map(|(at, node)| {
                std::iter::once((node.name.as_str(), at)).chain(node.builtin_id.map(|id| (id, at)))
            })
            .collect();
        let find = |id: &str| -> Result<usize, GraphError> {
            names.get(id).copied().ok_or_else(|| {
                if ALL_BUILTIN_IDS.contains(&id) {
                    GraphError::NotBuilt(id.to_owned())
                } else {
                    GraphError::UnknownPass(id.to_owned())
                }
            })
        };
        let count = nodes.len();
        let mut edges = vec![vec![false; count]; count];
        for (at, node) in nodes.iter().enumerate() {
            for id in &node.contract.after {
                edges[find(id)?][at] = true;
            }
            for id in &node.contract.before {
                edges[at][find(id)?] = true;
            }
        }
        for at in base..count {
            let anchor = anchors[at - base];
            let contract = &nodes[at].contract;
            let after: Vec<usize> = match anchor {
                Some(anchor) => vec![anchor],
                None => contract
                    .after
                    .iter()
                    .filter_map(|id| names.get(id.as_str()).copied())
                    .collect(),
            };
            if let Some(anchor) = anchor {
                edges[anchor][at] = true;
            }
            let before: Vec<usize> = contract
                .before
                .iter()
                .filter_map(|id| names.get(id.as_str()).copied())
                .collect();
            for &resource in &contract.writes {
                let users = (0..base).filter(|&user| {
                    !nodes[user].removed
                        && (nodes[user].contract.reads_resource(resource)
                            || nodes[user].contract.writes_resource(resource))
                });
                for user in users {
                    if after.iter().any(|&a| a < base && user > a) && before.is_empty() {
                        edges[at][user] = true;
                    }
                    if before.iter().any(|&b| b < base && user < b) && after.is_empty() {
                        edges[user][at] = true;
                    }
                }
            }
            for earlier in base..at {
                let same_place = anchors[earlier - base] == anchor
                    && nodes[earlier].contract.after == contract.after
                    && nodes[earlier].contract.before == contract.before;
                let shared = contract
                    .writes
                    .iter()
                    .any(|r| nodes[earlier].contract.writes_resource(*r));
                if same_place && shared {
                    edges[earlier][at] = true;
                }
            }
            for &resource in &contract.reads {
                if contract.writes_resource(resource) {
                    continue;
                }
                for writer in 0..base {
                    if !nodes[writer].removed && nodes[writer].contract.writes_resource(resource) {
                        edges[writer][at] = true;
                    }
                }
            }
        }
        for gone in (0..count).filter(|&at| nodes[at].removed) {
            for from in 0..count {
                if !edges[from][gone] {
                    continue;
                }
                for to in 0..count {
                    if edges[gone][to] {
                        edges[from][to] = true;
                    }
                }
            }
            for other in 0..count {
                edges[gone][other] = false;
                edges[other][gone] = false;
            }
        }
        let live: Vec<usize> = (0..count).filter(|&at| !nodes[at].removed).collect();
        for resource in Resource::ALL {
            let producers: Vec<usize> = live
                .iter()
                .copied()
                .filter(|&at| nodes[at].contract.produces_resource(resource))
                .collect();
            if producers.len() > 1 {
                return Err(GraphError::MultipleProducers {
                    resource,
                    first: nodes[producers[0]].name.clone(),
                    second: nodes[producers[1]].name.clone(),
                });
            }
            for &at in &live {
                let uses = nodes[at].contract.reads_resource(resource)
                    || nodes[at].contract.writes_resource(resource);
                if !uses || producers.contains(&at) {
                    continue;
                }
                match producers.first() {
                    Some(&producer) => edges[producer][at] = true,
                    None if nodes[at].contract.reads_resource(resource) => {
                        return Err(GraphError::MissingInput {
                            pass: nodes[at].name.clone(),
                            resource,
                        });
                    }
                    None => {}
                }
            }
        }
        let order = plan_order(&nodes, &live, &edges)?;
        let reach = reachability(count, &edges);
        let ordered = |a: usize, b: usize| reach[a][b] || reach[b][a];
        if let Some(interface) = live
            .iter()
            .copied()
            .find(|&at| nodes[at].builtin_id == Some("interface"))
        {
            for &at in &live {
                if matches!(nodes[at].step, Step::Game(_))
                    && nodes[at].builtin_id.is_none()
                    && reach[interface][at]
                {
                    return Err(GraphError::AfterInterface(nodes[at].name.clone()));
                }
            }
        }
        for resource in Resource::ALL {
            let writers: Vec<usize> = live
                .iter()
                .copied()
                .filter(|&at| nodes[at].contract.writes_resource(resource))
                .collect();
            for (i, &first) in writers.iter().enumerate() {
                for &second in &writers[i + 1..] {
                    if !ordered(first, second) {
                        return Err(GraphError::AmbiguousWrites {
                            resource,
                            first: nodes[first].name.clone(),
                            second: nodes[second].name.clone(),
                        });
                    }
                }
            }
            for &reader in &live {
                let contract = &nodes[reader].contract;
                if !contract.reads_resource(resource) || contract.writes_resource(resource) {
                    continue;
                }
                for &writer in &writers {
                    if nodes[writer].contract.produces_resource(resource) {
                        continue;
                    }
                    if !ordered(reader, writer) {
                        return Err(GraphError::AmbiguousRead {
                            resource,
                            reader: nodes[reader].name.clone(),
                            writer: nodes[writer].name.clone(),
                        });
                    }
                }
            }
        }
        let mut omitted = vec![false; count];
        loop {
            let mut dropped = false;
            for &at in &order {
                let contract = &nodes[at].contract;
                if omitted[at]
                    || matches!(nodes[at].step, Step::Game(_))
                    || contract.side_effects
                    || contract.writes.is_empty()
                    || contract.writes.iter().any(|resource| {
                        *resource == Resource::Display || contract.reads_resource(*resource)
                    })
                {
                    continue;
                }
                let read = contract.writes.iter().any(|resource| {
                    order.iter().any(|&other| {
                        other != at
                            && !omitted[other]
                            && nodes[other].contract.reads_resource(*resource)
                    })
                });
                if !read {
                    omitted[at] = true;
                    dropped = true;
                }
            }
            if !dropped {
                break;
            }
        }
        let omitted_names: Vec<String> = order
            .iter()
            .filter(|&&at| omitted[at])
            .map(|&at| nodes[at].name.clone())
            .collect();
        let order: Vec<usize> = order.into_iter().filter(|&at| !omitted[at]).collect();
        let steps: Vec<Step> = order.iter().map(|&at| nodes[at].step.clone()).collect();
        let contracts: Vec<(String, Contract)> = order
            .iter()
            .map(|&at| (nodes[at].name.clone(), nodes[at].contract.clone()))
            .collect();
        let transients = plan_transients(&steps, &contracts);
        Ok(RenderGraph {
            transients,
            steps,
            contracts,
            passes: self.passes.into_iter().map(|pass| pass.pass).collect(),
            extractors: self.extractors,
            preparers: self.preparers,
            extracted: Extracted::default(),
            omitted: omitted_names,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Builtin(&'static str),
    Game(usize),
}

struct Node {
    name: String,
    stage: Stage,
    contract: Contract,
    step: Step,
    builtin_id: Option<&'static str>,
    removed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransientKind {
    Lens,
    Scene,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transient {
    pub kind: TransientKind,
    pub first: usize,
    pub last: usize,
    pub slot: usize,
}

fn plan_transients(steps: &[Step], contracts: &[(String, Contract)]) -> Vec<Transient> {
    let mut wanted: Vec<(TransientKind, usize, usize, bool)> = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        if !matches!(step, Step::Game(_)) {
            continue;
        }
        let contract = &contracts[at].1;
        let Some(&picture) = contract.writes.first() else {
            continue;
        };
        match picture {
            Resource::LensColor => {
                let mut last = at;
                for (later, (_, other)) in contracts.iter().enumerate().skip(at + 1) {
                    if other.reads_resource(Resource::LensColor) {
                        last = later;
                    }
                    if other.writes_resource(Resource::LensColor) {
                        break;
                    }
                }
                wanted.push((TransientKind::Lens, at, last, contract.side_effects));
            }
            Resource::SceneColor if contract.reads_resource(Resource::SceneColor) => {
                wanted.push((TransientKind::Scene, at, at, contract.side_effects));
            }
            _ => {}
        }
    }
    let mut slots: HashMap<TransientKind, Vec<(usize, bool)>> = HashMap::new();
    wanted
        .into_iter()
        .map(|(kind, first, last, exclusive)| {
            let kind_slots = slots.entry(kind).or_default();
            let reuse = (!exclusive)
                .then(|| {
                    kind_slots
                        .iter()
                        .position(|&(ends, slot_exclusive)| !slot_exclusive && ends < first)
                })
                .flatten();
            let slot = match reuse {
                Some(slot) => {
                    kind_slots[slot].0 = last;
                    slot
                }
                None => {
                    kind_slots.push((last, exclusive));
                    kind_slots.len() - 1
                }
            };
            Transient {
                kind,
                first,
                last,
                slot,
            }
        })
        .collect()
}

fn plan_order(
    nodes: &[Node],
    live: &[usize],
    edges: &[Vec<bool>],
) -> Result<Vec<usize>, GraphError> {
    let count = nodes.len();
    let mut waiting: Vec<usize> = (0..count)
        .map(|to| live.iter().filter(|&&from| edges[from][to]).count())
        .collect();
    let mut placed = vec![false; count];
    let mut rank = vec![f64::MAX; count];
    for &at in live {
        if nodes[at].builtin_id.is_some() {
            rank[at] = at as f64;
        }
    }
    let mut order = Vec::with_capacity(live.len());
    let mut last_rank = -1.0f64;
    while order.len() < live.len() {
        let ready = live
            .iter()
            .copied()
            .filter(|&at| !placed[at] && waiting[at] == 0)
            .min_by(|&a, &b| {
                let ra = if rank[a] == f64::MAX {
                    last_rank + 0.5
                } else {
                    rank[a]
                };
                let rb = if rank[b] == f64::MAX {
                    last_rank + 0.5
                } else {
                    rank[b]
                };
                ra.total_cmp(&rb).then(a.cmp(&b))
            });
        let Some(next) = ready else {
            let stuck = live
                .iter()
                .copied()
                .find(|&at| !placed[at])
                .expect("passes remain");
            return Err(GraphError::Cycle(nodes[stuck].name.clone()));
        };
        placed[next] = true;
        if rank[next] != f64::MAX {
            last_rank = rank[next];
        }
        order.push(next);
        for &to in live {
            if edges[next][to] {
                waiting[to] -= 1;
            }
        }
    }
    Ok(order)
}

fn reachability(count: usize, edges: &[Vec<bool>]) -> Vec<Vec<bool>> {
    let mut reach = edges.to_vec();
    for via in 0..count {
        for from in 0..count {
            if reach[from][via] {
                for to in 0..count {
                    if reach[via][to] {
                        reach[from][to] = true;
                    }
                }
            }
        }
    }
    reach
}

pub struct RenderGraph {
    transients: Vec<Transient>,
    steps: Vec<Step>,
    contracts: Vec<(String, Contract)>,
    passes: Vec<Box<dyn RenderPass>>,
    extractors: Vec<Box<dyn RenderExtract>>,
    preparers: Vec<Box<dyn RenderPrepare>>,
    extracted: Extracted,
    omitted: Vec<String>,
}

impl Default for RenderGraph {
    fn default() -> Self {
        RenderGraphBuilder::new()
            .compile()
            .expect("the built-in frame is a valid graph")
    }
}

impl fmt::Debug for RenderGraph {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderGraph")
            .field("plan", &self.plan())
            .finish()
    }
}

impl RenderGraph {
    pub fn omitted(&self) -> &[String] {
        &self.omitted
    }

    pub fn transients(&self) -> &[Transient] {
        &self.transients
    }

    pub fn transient_slots(&self, kind: TransientKind) -> usize {
        self.transients
            .iter()
            .filter(|transient| transient.kind == kind)
            .map(|transient| transient.slot + 1)
            .max()
            .unwrap_or(0)
    }

    pub(crate) fn transient_at(&self, step: usize) -> Option<Transient> {
        self.transients
            .iter()
            .copied()
            .find(|transient| transient.first == step)
    }

    pub fn plan(&self) -> Vec<String> {
        self.contracts
            .iter()
            .map(|(name, _)| name.clone())
            .collect()
    }

    pub fn is_builtin(&self) -> bool {
        self.passes.is_empty()
            && self.extractors.is_empty()
            && self.preparers.is_empty()
            && self.steps.len() == builtin_passes().len()
    }

    pub(crate) fn steps(&self) -> &[Step] {
        &self.steps
    }

    pub(crate) fn contract(&self, step: usize) -> &Contract {
        &self.contracts[step].1
    }

    pub(crate) fn pass_mut(&mut self, index: usize) -> &mut dyn RenderPass {
        &mut *self.passes[index]
    }

    pub(crate) fn extracted_mut(&mut self) -> &mut Extracted {
        &mut self.extracted
    }

    pub(crate) fn runs_builtin(&self, id: &str) -> bool {
        self.steps
            .iter()
            .any(|step| matches!(step, Step::Builtin(at) if *at == id))
    }

    pub(crate) fn reads_depth(&self) -> bool {
        self.steps
            .iter()
            .zip(&self.contracts)
            .any(|(step, (_, contract))| {
                matches!(step, Step::Game(_)) && contract.reads_resource(Resource::SceneDepth)
            })
    }

    pub fn extract(&mut self, scene: WorldRead<'_>) {
        for extractor in &mut self.extractors {
            extractor.extract(scene, &mut self.extracted);
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        time: f32,
    ) {
        if self.preparers.is_empty() && self.passes.is_empty() {
            return;
        }
        let mut context = PrepareContext {
            device,
            queue,
            extracted: &self.extracted,
            size,
            time,
        };
        for preparer in &mut self.preparers {
            preparer.prepare(&mut context);
        }
        for pass in &mut self.passes {
            pass.prepare(&mut context);
        }
    }

    pub(crate) fn reset_history(&mut self) {
        for (step, (_, contract)) in self.steps.iter().zip(&self.contracts) {
            if let (Step::Game(index), true) = (step, contract.history) {
                self.passes[*index].reset_history();
            }
        }
    }
}

const ALL_BUILTIN_IDS: &[&str] = &[
    "entity_cull",
    "local_shadows",
    "sun_shadows",
    "atmosphere",
    "clouds",
    "environment_capture",
    "caustics",
    "ocean",
    "reflection_probes",
    "global_illumination",
    "volumetric_fog",
    "cull",
    "prepass",
    "depth_pyramid",
    "screen_lighting",
    "cloud_view",
    "light_clusters",
    "particles",
    "planar_reflection",
    "opaque",
    "reflections",
    "scene_surfaces",
    "translucent",
    "viewmodel",
    "glow",
    "temporal_resolve",
    "fog_diffusion",
    "motion_blur",
    "depth_of_field",
    "hdr_effects",
    "exposure",
    "tonemap",
    "edge_smoothing",
    "place_effects",
    "custom_effects",
    "scene_frames",
    "interface",
    "accessibility_filter",
];

pub fn builtin_passes() -> Vec<BuiltinPass> {
    crate::render::schedule::builtin_passes()
}

pub trait AppRender {
    fn render_graph(&mut self) -> &mut RenderGraphBuilder;
}

impl AppRender for asterune_runtime::native::App {
    fn render_graph(&mut self) -> &mut RenderGraphBuilder {
        if self.resource::<RenderGraphBuilder>().is_none() {
            self.insert_transient_resource(
                RenderGraphBuilder::new(),
                "the render graph is the renderer's; install makes it again",
            );
        }
        self.resource_mut::<RenderGraphBuilder>()
            .expect("just inserted")
    }
}

#[cfg(test)]
mod tests;
