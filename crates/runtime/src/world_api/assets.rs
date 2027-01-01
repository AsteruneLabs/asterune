use super::{WorldEdit, WorldError, WorldRead};
use crate::instance::object::FarLook;
use crate::instance::{InstanceArena, InstanceId};
use crate::world::World;
use crate::world::content::{AssetStatus, valid_content_id};

#[derive(Clone, Debug, PartialEq)]
pub struct Waits<T> {
    pub value: T,
    pub until: Option<Wait>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Wait {
    pub kind: WaitKind,
    pub id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WaitKind {
    ContentBatch,
    Http,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContentItem {
    Id(String),
    Instance(InstanceId),
}

pub struct AssetsRef<'w> {
    world: &'w World,
}

pub struct AssetsMut<'w> {
    world: &'w mut World,
    id: Option<InstanceId>,
}

impl<'w> AssetsRef<'w> {
    pub(crate) fn new(world: &'w World) -> Self {
        Self { world }
    }

    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id) {
            Some(node) if node.class == crate::instance::ClassId::Assets => Ok(Self { world }),
            _ => Err(super::component_view::wrong(world, id, "Assets")),
        }
    }

    pub fn is_cached(&self, id: &str) -> bool {
        self.world.content_is_cached(id)
    }
}

impl<'w> AssetsMut<'w> {
    #[doc(hidden)]
    pub fn new(world: &'w mut World) -> Self {
        Self { world, id: None }
    }

    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self {
            world,
            id: Some(id),
        }
    }

    fn checked(&self) -> Result<(), WorldError> {
        match self.id {
            Some(id) => AssetsRef::of(self.world, id).map(|_| ()),
            None => Ok(()),
        }
    }

    pub fn status(&mut self, content_id: &str) -> AssetStatus {
        self.world.asset_status(content_id)
    }
}

#[asterune_macros::api(class = "Assets", family = "asset_service.preload", read = AssetsRef)]
impl AssetsMut<'_> {
    /// Loads content into the cache, off the frame: each content ID, and what
    /// each instance given and everything under it use. The meshes of Objects
    /// and the pictures they wear, such as those imported with a model, are
    /// made ready to draw, and stay so while the Object exists: a model shown
    /// once this is done has its textures, and does not hold up its first
    /// frame. Gives the content IDs it loads, and the batch to
    /// wait for while any is still loading. Astra's call yields until the
    /// batch ends, then calls `callback(contentId, status)` for each.
    #[api(
        method = "Preload", args = "contentIds, callback",
        arg_types = "{ string | Instance }, ((contentId: string, status: EnumItem) -> ())?",
        parallel = "SerialOnly", yields, reflect = method("Preload")
    )]
    pub fn preload(&mut self, items: Vec<ContentItem>) -> Result<Waits<Vec<String>>, WorldError> {
        let mut ids = Vec::new();
        let mut objects = Vec::new();
        let mut pictures = Vec::new();
        for item in items {
            match item {
                ContentItem::Id(id) => {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                ContentItem::Instance(instance) => {
                    let arena = self.world.instances();
                    if arena.get(instance).is_none() {
                        return Err(WorldError::Gone {
                            class: "Instance",
                            id: instance,
                        });
                    }
                    for id in std::iter::once(instance).chain(arena.walk_descendants(instance)) {
                        let worn = worn_pictures(arena, id);
                        for (_, value) in crate::reflection::content_values(arena, id) {
                            if !value.is_empty()
                                && valid_content_id(&value)
                                && !worn.contains(&value)
                                && !ids.contains(&value)
                            {
                                ids.push(value);
                            }
                        }
                        if (!worn.is_empty() || draws_mesh(arena, id)) && !objects.contains(&id) {
                            objects.push(id);
                        }
                        for picture in worn {
                            if valid_content_id(&picture) && !pictures.contains(&picture) {
                                pictures.push(picture);
                            }
                        }
                    }
                }
            }
        }
        let batch = self
            .world
            .preload(&ids, objects, pictures.clone())
            .map_err(|reason| WorldError::Invalid {
                property: "Preload:",
                reason,
            })?;
        pictures.retain(|picture| !ids.contains(picture));
        ids.extend(pictures);
        Ok(Waits {
            value: ids,
            until: batch.map(|id| Wait {
                kind: WaitKind::ContentBatch,
                id,
            }),
        })
    }
}

fn draws_mesh(arena: &InstanceArena, id: InstanceId) -> bool {
    arena.object(id).is_some_and(|object| {
        let geometry = object.geometry.as_ref();
        object.renderable.is_some() && geometry.is_some_and(|its| its.source.mesh().is_some())
    })
}

fn worn_pictures(arena: &InstanceArena, id: InstanceId) -> Vec<String> {
    let Some(object) = arena.object(id) else {
        return Vec::new();
    };
    let Some(look) = &object.renderable else {
        return Vec::new();
    };
    let maps = look.surface.iter().flat_map(|surface| surface.maps());
    let far = object.far_look().map(FarLook::maps).unwrap_or_default();
    std::iter::once(look.texture())
        .chain(maps.map(|(_, picture)| picture))
        .chain(far.iter().map(|(_, picture)| picture.as_str()))
        .map(str::trim)
        .filter(|picture| !picture.is_empty())
        .map(str::to_owned)
        .collect()
}

#[derive(Debug)]
pub struct EditableImageHandle(Option<std::sync::Arc<crate::images::EditableImage>>);

impl EditableImageHandle {
    pub fn image(&self) -> &crate::images::EditableImage {
        self.0
            .as_ref()
            .expect("an editable image is held until dropped")
    }

    pub fn content_id(&self) -> String {
        self.image().content_id()
    }

    #[doc(hidden)]
    pub fn into_inner(mut self) -> std::sync::Arc<crate::images::EditableImage> {
        self.0
            .take()
            .expect("an editable image is held until dropped")
    }
}

impl Drop for EditableImageHandle {
    fn drop(&mut self) {
        if let Some(image) = self.0.take() {
            crate::images::release(image.id);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditableImageOptions {
    pub size: Option<glam::Vec2>,
}

#[asterune_macros::api(class = "Assets", family = "asset_service.content", read = AssetsRef)]
impl AssetsMut<'_> {
    /// Whether `content` is loaded, loading, failed or never asked for
    /// (`Enum.AssetStatus`). Asking a cached one's status notes it loaded.
    #[api(
        method = "GetStatus", args = "content", returns = "EnumItem", parallel = "SerialOnly",
        reflect = method("GetStatus")
    )]
    pub fn get_status(
        &mut self,
        content: String,
    ) -> Result<crate::world_api::AssetStatus, crate::world_api::WorldError> {
        self.checked()?;
        Ok(self.world.asset_status(&content))
    }

    /// A transparent picture to draw on, `Size` pixels (1 to 2048 a side;
    /// 256 × 256 when none).
    #[api(
        method = "CreateEditableImage", args = "options", arg_types = "{ Size: Vector2? }?",
        returns = "EditableImage", parallel = "SerialOnly", reflect = method("CreateEditableImage")
    )]
    pub fn create_editable_image(
        &mut self,
        options: Option<crate::world_api::EditableImageOptions>,
    ) -> Result<crate::world_api::EditableImageHandle, crate::world_api::WorldError> {
        self.checked()?;
        let size = options
            .and_then(|options| options.size)
            .unwrap_or(glam::Vec2::new(256.0, 256.0));
        let side = crate::images::MAX_EDITABLE_SIDE as f32;
        if !(1.0..=side).contains(&size.x) || !(1.0..=side).contains(&size.y) {
            return Err(crate::world_api::WorldError::Invalid {
                property: "CreateEditableImage's Size",
                reason: format!("is 1 to {side} pixels a side"),
            });
        }
        Ok(EditableImageHandle(Some(crate::images::create(
            size.x.round() as u32,
            size.y.round() as u32,
        ))))
    }
}

#[asterune_macros::api(class = "Assets", family = "asset_service.queries", read = AssetsRef)]
impl AssetsRef<'_> {
    /// How many shaders scripts handed the renderer are still compiling.
    #[api(
        method = "GetPendingShaderCount", returns = "number", parallel = "ReadParallel",
        reflect = method("GetPendingShaderCount")
    )]
    pub fn pending_shader_count(&self) -> Result<i64, crate::world_api::WorldError> {
        Ok(i64::from(self.world.shader_reports().pending()))
    }

    /// The picture output `output` of texture graph `graph`
    /// (`asset://TextureGraphs/Rock.texgraph`) makes with `parameters` set
    /// (`seed` and `size` included): a content id any image slot takes. The
    /// texture is made when something first draws it, off the main thread;
    /// `Preload` or `GetStatus` say when it is ready.
    #[api(
        method = "GetTextureGraphOutput", args = "graph, output, parameters",
        arg_types = "string, string, { [string]: AttributeValue }?", returns = "string",
        parallel = "ReadParallel", reflect = method("GetTextureGraphOutput")
    )]
    pub fn texture_graph_output(
        &self,
        graph: String,
        output: String,
        parameters: Option<crate::world_api::Attributes>,
    ) -> Result<String, crate::world_api::WorldError> {
        texture_graph_output(
            &graph,
            &output,
            parameters.map(|list| list.0).unwrap_or_default(),
        )
    }
}

fn texture_graph_output(
    graph: &str,
    output: &str,
    mut parameters: Vec<(String, crate::reflection::Variant)>,
) -> Result<String, crate::world_api::WorldError> {
    use crate::reflection::Variant;
    let refuse = |property: &'static str, reason: String| crate::world_api::WorldError::Invalid {
        property,
        reason,
    };
    let (base, _) = asterune_core_types::assets::split_output(graph.trim());
    let path = asterune_core_types::assets::AssetPath::parse(base)
        .map_err(|error| refuse("GetTextureGraphOutput's graph", error.to_string()))?;
    if path.kind() != asterune_core_types::assets::AssetKind::TextureGraph {
        return Err(refuse(
            "GetTextureGraphOutput's graph",
            format!("{base} is not a texture graph"),
        ));
    }
    let plain = |text: &str| !text.is_empty() && !text.contains(['#', '?', '&', '=']);
    if !plain(output) {
        return Err(refuse(
            "GetTextureGraphOutput's output",
            format!("{output:?} is not an output name"),
        ));
    }
    parameters.sort_by(|a, b| a.0.cmp(&b.0));
    let mut query = Vec::with_capacity(parameters.len());
    for (name, value) in parameters {
        let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
        let text = match value {
            Variant::Nil => continue,
            Variant::Bool(flag) => if flag { "1" } else { "0" }.to_owned(),
            Variant::Int(number) => number.to_string(),
            Variant::Float(number) if number.is_finite() => number.to_string(),
            Variant::Color([r, g, b]) => format!("{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b)),
            Variant::String(text) | Variant::ContentId(text) if plain(&text) => text,
            _ => {
                return Err(refuse(
                    "GetTextureGraphOutput's parameters",
                    format!("{name} is not a number, bool, Color or plain string"),
                ));
            }
        };
        if !plain(&name) {
            return Err(refuse(
                "GetTextureGraphOutput's parameters",
                format!("{name:?} is not a parameter name"),
            ));
        }
        query.push(format!("{name}={text}"));
    }
    let mut reference = format!("{}#{output}", path.content_id());
    if !query.is_empty() {
        reference.push('?');
        reference.push_str(&query.join("&"));
    }
    Ok(reference)
}

impl WorldRead<'_> {
    pub fn assets(&self) -> AssetsRef<'_> {
        AssetsRef::new(self.world)
    }
}

impl WorldEdit<'_> {
    pub fn assets_mut(&mut self) -> AssetsMut<'_> {
        AssetsMut::new(self.world)
    }
}

#[cfg(test)]
mod texture_graph_tests {
    use super::texture_graph_output;
    use crate::reflection::Variant;

    #[test]
    fn graph_parameter_names_match_evaluator() {
        let reference = texture_graph_output(
            "asset://TextureGraphs/Rock.texgraph",
            "BaseColor",
            vec![
                ("seed".into(), Variant::Int(7)),
                ("Tint".into(), Variant::Color([1.0, 0.5, 0.0])),
                ("Scale".into(), Variant::Float(2.5)),
                ("Wet".into(), Variant::Bool(true)),
            ],
        )
        .unwrap();
        assert_eq!(
            reference,
            "asset://TextureGraphs/Rock.texgraph#BaseColor?Scale=2.5&Tint=ff8000&Wet=1&seed=7"
        );
    }

    #[test]
    fn graph_output_rejects_other_assets_and_unsafe_text() {
        assert!(texture_graph_output("asset://Images/rock.png", "BaseColor", vec![]).is_err());
        assert!(
            texture_graph_output("asset://TextureGraphs/Rock.texgraph", "Base#Color", vec![])
                .is_err()
        );
        let sneaky = vec![("Label".into(), Variant::String("a&size=4096".into()))];
        assert!(
            texture_graph_output("asset://TextureGraphs/Rock.texgraph", "BaseColor", sneaky)
                .is_err()
        );
    }
}
