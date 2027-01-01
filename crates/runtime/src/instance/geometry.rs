use std::sync::Arc;

pub use asterune_geometry::{
    BakedGeometry, BooleanOp, EdgeKey, EditableMesh, Face as MeshFace, RenderVertex,
    Shape as GeometryShape,
};
use glam::Vec3;

use crate::instance::object::{Geometry, GeometrySource, ObjectComponent, Pose, Shape};
use crate::physics::GeometryColliders;

pub const TRIANGLE_BUDGET: usize = 250_000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GeometryError {
    Empty,
    TooLarge { triangles: usize, budget: usize },
}

impl std::fmt::Display for GeometryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => formatter.write_str("operation refused: Geometry cannot be empty"),
            Self::TooLarge { triangles, budget } => write!(
                formatter,
                "that would come to about {triangles} triangles, past the {budget} limit for one \
                 Geometry"
            ),
        }
    }
}

impl std::error::Error for GeometryError {}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OperandRecord {
    pub name: String,
    pub frame: ([f32; 3], [f32; 4]),
    pub object: serde_json::Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mesh: Vec<u8>,
}

impl OperandRecord {
    pub fn scale_lengths(&mut self, factor: f32) {
        self.frame.0 = self.frame.0.map(|value| value * factor);
        if let Some(mut object) = self.restore_object() {
            if let Some(geometry) = &mut object.geometry {
                geometry.size *= factor;
            }
            if let Some(collider) = &mut object.collider
                && let crate::instance::object::ColliderSource::Primitive { size, .. } =
                    &mut collider.source
            {
                *size *= factor;
            }
            self.object = crate::serialize::object_json(&object);
        }
        if !self.mesh.is_empty()
            && let Some(mut mesh) = asterune_geometry::decode_mesh(&self.mesh)
        {
            mesh.scale(Vec3::splat(factor));
            self.mesh = asterune_geometry::encode_mesh(&mesh);
        }
    }

    pub fn restore_object(&self) -> Option<ObjectComponent> {
        let mut object = crate::serialize::object_from_json(&self.object)?;
        object.frame = Pose::from_arrays(self.frame.0, self.frame.1);
        if !self.mesh.is_empty()
            && let Some(mesh) = asterune_geometry::decode_mesh(&self.mesh)
            && let Some(geometry) = &mut object.geometry
        {
            geometry.source = GeometrySource::Mesh(Box::new(GeometryComponent::from_mesh(mesh)));
        }
        Some(object)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GeometryComponent {
    body: Body,
    extent: Vec3,
    volume: Volume,
    pub operands: Vec<OperandRecord>,
    undecodable: Option<Arc<[u8]>>,
    encoded: EncodedMesh,
    colliders: Arc<GeometryColliders>,
    frozen_collision: Option<Arc<FrozenCollision>>,
    deformation: Option<Arc<deform::MeshDeformation>>,
    poses: deform::PoseCache,
    bindings: deform::BindingCache,
}

#[derive(Debug)]
pub struct FrozenCollision {
    baked: Arc<BakedGeometry>,
    extent: Vec3,
    colliders: Arc<GeometryColliders>,
}

impl PartialEq for FrozenCollision {
    fn eq(&self, other: &Self) -> bool {
        self.baked.key == other.baked.key && self.extent == other.extent
    }
}

#[derive(Debug)]
struct MeshSource {
    project: Arc<std::path::Path>,
    hash: crate::blobs::BlobHash,
}

type Loaded = (Arc<EditableMesh>, Arc<BakedGeometry>);

#[derive(Debug)]
struct BodyCell {
    loaded: std::sync::OnceLock<Loaded>,
    source: Option<MeshSource>,
    bytes: std::sync::OnceLock<Arc<[u8]>>,
}

type LazyCells = std::collections::HashMap<
    (Arc<std::path::Path>, crate::blobs::BlobHash),
    std::sync::Weak<BodyCell>,
>;

const LAZY_SHARDS: usize = 64;

fn lazy_cells(hash: crate::blobs::BlobHash) -> &'static std::sync::Mutex<LazyCells> {
    static CELLS: std::sync::OnceLock<Vec<std::sync::Mutex<LazyCells>>> =
        std::sync::OnceLock::new();
    let shards = CELLS.get_or_init(|| (0..LAZY_SHARDS).map(|_| Default::default()).collect());
    &shards[usize::from(hash.0[0]) % LAZY_SHARDS]
}

#[derive(Clone, Debug)]
struct Body(Arc<BodyCell>);

static LAZY_LOADS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn lazy_loads() -> u64 {
    LAZY_LOADS.load(std::sync::atomic::Ordering::Relaxed)
}

impl Body {
    fn loaded(mesh: Arc<EditableMesh>, baked: Arc<BakedGeometry>) -> Self {
        let cell = BodyCell {
            loaded: std::sync::OnceLock::new(),
            source: None,
            bytes: std::sync::OnceLock::new(),
        };
        let _ = cell.loaded.set((mesh, baked));
        Self(Arc::new(cell))
    }

    fn lazy(project: Arc<std::path::Path>, hash: crate::blobs::BlobHash) -> Self {
        let mut cells = lazy_cells(hash)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = (project, hash);
        if let Some(cell) = cells.get(&key).and_then(std::sync::Weak::upgrade) {
            return Self(cell);
        }
        if cells.len() > 4096 {
            cells.retain(|_, cell| cell.strong_count() > 0);
        }
        let cell = Arc::new(BodyCell {
            loaded: std::sync::OnceLock::new(),
            source: Some(MeshSource {
                project: key.0.clone(),
                hash,
            }),
            bytes: std::sync::OnceLock::new(),
        });
        cells.insert(key, Arc::downgrade(&cell));
        Self(cell)
    }

    fn blob_bytes(&self) -> Option<Arc<[u8]>> {
        let source = self.0.source.as_ref()?;
        if let Some(bytes) = self.0.bytes.get() {
            return Some(Arc::clone(bytes));
        }
        let bytes: Arc<[u8]> = Arc::from(
            crate::blobs::BlobStore::of_project(&source.project)
                .read(crate::blobs::BlobKind::Mesh, source.hash)
                .ok()?,
        );
        crate::blobs::remember_hash(&bytes, source.hash);
        Some(Arc::clone(self.0.bytes.get_or_init(|| bytes)))
    }

    fn get(&self) -> &Loaded {
        self.0.loaded.get_or_init(|| {
            let Some(source) = &self.0.source else {
                let mesh = EditableMesh::new();
                let baked = BakedGeometry::from_mesh(&mesh);
                return (Arc::new(mesh), Arc::new(baked));
            };
            LAZY_LOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let cache = source.project.join(".asterune/cache");
            if let Some((mesh, baked)) = cooked::load(&cache, source.hash) {
                return (Arc::new(mesh), Arc::new(baked));
            }
            let bytes = crate::blobs::BlobStore::of_project(&source.project)
                .read(crate::blobs::BlobKind::Mesh, source.hash)
                .unwrap_or_default();
            let mesh = asterune_geometry::decode_mesh(&bytes).unwrap_or_default();
            cooked::note_bake();
            let mut baked = BakedGeometry::from_mesh(&mesh);
            baked.hull = convex_hull(&baked);
            let (mesh, baked) = (Arc::new(mesh), Arc::new(baked));
            if crate::blobs::cache_owner_exists(&cache) {
                cooked::store(&cache, source.hash, &mesh, &baked);
            }
            (mesh, baked)
        })
    }

    fn mesh(&self) -> &Arc<EditableMesh> {
        &self.get().0
    }

    fn baked(&self) -> &Arc<BakedGeometry> {
        &self.get().1
    }

    fn is_resident(&self) -> bool {
        self.0.loaded.get().is_some()
    }

    fn hash(&self) -> Option<crate::blobs::BlobHash> {
        self.0.source.as_ref().map(|source| source.hash)
    }
}

impl PartialEq for Body {
    fn eq(&self, other: &Self) -> bool {
        if Arc::ptr_eq(&self.0, &other.0) {
            return true;
        }
        if let (Some(mine), Some(theirs)) = (self.hash(), other.hash()) {
            return mine == theirs;
        }
        let (mine, theirs) = (self.get(), other.get());
        (Arc::ptr_eq(&mine.0, &theirs.0) || mine.0 == theirs.0)
            && (Arc::ptr_eq(&mine.1, &theirs.1) || mine.1 == theirs.1)
    }
}

#[derive(Clone, Debug, Default)]
struct Volume(std::sync::OnceLock<f32>);

impl Volume {
    fn of(volume: f32) -> Self {
        let kept = Self::default();
        let _ = kept.0.set(volume);
        kept
    }
}

impl PartialEq for Volume {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Clone, Default)]
struct EncodedMesh(Arc<std::sync::OnceLock<Arc<[u8]>>>);

impl EncodedMesh {
    fn of(bytes: Option<Arc<[u8]>>) -> Self {
        let kept = Self::default();
        if let Some(bytes) = bytes {
            let _ = kept.0.set(bytes);
        }
        kept
    }
}

impl PartialEq for EncodedMesh {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for EncodedMesh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.get().is_some() {
            "EncodedMesh(kept)"
        } else {
            "EncodedMesh(none)"
        })
    }
}

impl GeometryComponent {
    pub fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        match self.body.hash() {
            Some(hash) => hash.0.hash(&mut hasher),
            None => {
                (Arc::as_ptr(self.body.mesh()) as usize).hash(&mut hasher);
                (Arc::as_ptr(self.body.baked()) as usize).hash(&mut hasher);
            }
        }
        self.operands.len().hash(&mut hasher);
        self.extent.to_array().map(f32::to_bits).hash(&mut hasher);
        self.deformation
            .as_ref()
            .map(|deformation| Arc::as_ptr(deformation) as usize)
            .hash(&mut hasher);
        hasher.finish()
    }
}

impl Default for GeometryComponent {
    fn default() -> Self {
        Self::from_mesh(EditableMesh::new())
    }
}

impl GeometryComponent {
    pub fn from_mesh(mesh: EditableMesh) -> Self {
        let mut baked = BakedGeometry::from_mesh(&mesh);
        baked.hull = convex_hull(&baked);
        let extent = baked.extent().max(Vec3::splat(asterune_geometry::EPSILON));
        let volume = baked.volume();
        Self {
            body: Body::loaded(Arc::new(mesh), Arc::new(baked)),
            extent,
            volume: Volume::of(volume),
            operands: Vec::new(),
            undecodable: None,
            encoded: EncodedMesh::default(),
            colliders: Arc::default(),
            frozen_collision: None,
            deformation: None,
            poses: deform::PoseCache::default(),
            bindings: deform::BindingCache::default(),
        }
    }

    fn from_baked(mesh: Arc<EditableMesh>, baked: Arc<BakedGeometry>) -> Self {
        let extent = baked.extent().max(Vec3::splat(asterune_geometry::EPSILON));
        let volume = baked.volume();
        Self {
            body: Body::loaded(mesh, baked),
            extent,
            volume: Volume::of(volume),
            operands: Vec::new(),
            undecodable: None,
            encoded: EncodedMesh::default(),
            colliders: Arc::default(),
            frozen_collision: None,
            deformation: None,
            poses: deform::PoseCache::default(),
            bindings: deform::BindingCache::default(),
        }
    }

    pub fn is_undecodable(&self) -> bool {
        self.undecodable.is_some()
    }

    pub fn from_shape(shape: Shape, size: Vec3) -> Self {
        Self::from_mesh(asterune_geometry::part_mesh(shape_of(shape), size))
    }

    pub fn mesh(&self) -> &EditableMesh {
        self.body.mesh()
    }

    pub fn shared_mesh(&self) -> &Arc<EditableMesh> {
        self.body.mesh()
    }

    pub fn baked(&self) -> &Arc<BakedGeometry> {
        self.body.baked()
    }

    pub fn address(&self) -> usize {
        Arc::as_ptr(&self.body.0).addr()
    }

    pub fn is_resident(&self) -> bool {
        self.body.is_resident()
    }

    pub fn extent(&self) -> Vec3 {
        self.extent
    }

    pub fn set_mesh(&mut self, mesh: EditableMesh) {
        let frozen = self.frozen_collision.take();
        let deformation = self.deformation.take();
        *self = Self::from_mesh(mesh);
        self.frozen_collision = frozen;
        self.deformation = deformation;
    }

    pub fn deformation(&self) -> Option<&deform::MeshDeformation> {
        self.deformation.as_deref()
    }

    pub fn deformation_mut(&mut self) -> &mut deform::MeshDeformation {
        self.poses = deform::PoseCache::default();
        self.bindings = deform::BindingCache::default();
        Arc::make_mut(self.deformation.get_or_insert_with(Default::default))
    }

    pub(crate) fn posed(
        &self,
        key: u64,
        make: impl FnOnce() -> Vec<asterune_geometry::RenderVertex>,
    ) -> Arc<Vec<asterune_geometry::RenderVertex>> {
        self.poses.get_or(key, make)
    }

    pub fn skin_binding(&self) -> Option<Arc<deform::SkinBinding>> {
        let deformation = self
            .deformation
            .as_deref()
            .filter(|d| !d.bones.is_empty())?;
        Some(self.bindings.get_or(self.body.baked().key, || {
            deform::SkinBinding::new(deformation, self.body.baked())
        }))
    }

    pub fn edit<T>(&mut self, edit: impl FnOnce(&mut EditableMesh) -> T) -> T {
        let mut mesh = (**self.body.mesh()).clone();
        let answer = edit(&mut mesh);
        self.set_mesh(mesh);
        answer
    }

    pub fn collision_follows_mesh(&self) -> bool {
        self.frozen_collision.is_none()
    }

    pub fn set_collision_follows_mesh(&mut self, follows: bool) {
        if follows {
            self.frozen_collision = None;
        } else if self.frozen_collision.is_none() {
            self.refresh_collision();
        }
    }

    pub fn refresh_collision(&mut self) {
        self.frozen_collision = Some(Arc::new(FrozenCollision {
            baked: self.body.baked().clone(),
            extent: self.extent,
            colliders: self.colliders.clone(),
        }));
    }

    pub(crate) fn collision_source(
        &self,
        size: Vec3,
    ) -> (&Arc<BakedGeometry>, &GeometryColliders, Vec3) {
        match &self.frozen_collision {
            Some(frozen) => (&frozen.baked, &frozen.colliders, size / frozen.extent),
            None => (self.body.baked(), &self.colliders, self.scale_for(size)),
        }
    }

    pub fn collision_key(&self) -> u64 {
        self.frozen_collision
            .as_ref()
            .map_or_else(|| self.body.baked().key, |frozen| frozen.baked.key)
    }

    pub fn can_separate(&self) -> bool {
        !self.operands.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.body.baked().triangle_count()
    }

    pub fn volume_for(&self, size: Vec3) -> Option<f32> {
        let scale = self.scale_for(size);
        let own = *self.volume.0.get_or_init(|| self.body.baked().volume());
        let volume = own * scale.x * scale.y * scale.z;
        (volume.is_finite() && volume > 1.0e-6).then_some(volume)
    }

    pub fn scale_for(&self, size: Vec3) -> Vec3 {
        size / self.extent
    }
}

pub fn shape_of(shape: Shape) -> GeometryShape {
    match shape {
        Shape::Ball => GeometryShape::Ball,
        Shape::Cylinder => GeometryShape::Cylinder,
        Shape::Wedge | Shape::Ramp => GeometryShape::Wedge,
        Shape::InvertedRamp => GeometryShape::InvertedWedge,
        Shape::CornerWedge => GeometryShape::CornerWedge,
        Shape::Prism => GeometryShape::Prism,
        Shape::Pyramid => GeometryShape::Pyramid,
        Shape::Block | Shape::Truss => GeometryShape::Block,
    }
}

pub fn mesh_of(geometry: &Geometry) -> EditableMesh {
    match &geometry.source {
        GeometrySource::Mesh(mesh) => {
            let mut held = mesh.mesh().clone();
            let scale = mesh.scale_for(geometry.size);
            if (scale - Vec3::ONE).abs().max_element() > 1.0e-4 {
                held.scale(scale);
            }
            held
        }
        GeometrySource::Primitive(shape) => {
            asterune_geometry::part_mesh(shape_of(*shape), geometry.size)
        }
        GeometrySource::Asset(_) => {
            asterune_geometry::part_mesh(GeometryShape::Block, geometry.size)
        }
    }
}

pub fn operand_mesh(subject_world: Pose, operand: &Geometry, operand_world: Pose) -> EditableMesh {
    let mut mesh = mesh_of(operand);
    let relative = subject_world.relative(operand_world);
    mesh.transform(glam::Affine3A::from_rotation_translation(
        relative.rotation,
        relative.position,
    ));
    mesh
}

#[derive(Clone, Debug, PartialEq)]
pub struct Combined {
    pub mesh: EditableMesh,
    pub offset: Vec3,
    pub size: Vec3,
}

pub fn combine(
    subject: (&Geometry, Pose),
    operands: &[(&Geometry, Pose)],
    op: BooleanOp,
    cut_material: Option<u16>,
) -> Result<Combined, GeometryError> {
    let mut mesh = mesh_of(subject.0);
    for (operand, world) in operands {
        let other = operand_mesh(subject.1, operand, *world);
        mesh = asterune_geometry::boolean(&mesh, &other, op, cut_material);
        if mesh.triangle_count() > TRIANGLE_BUDGET {
            return Err(GeometryError::TooLarge {
                triangles: mesh.triangle_count(),
                budget: TRIANGLE_BUDGET,
            });
        }
    }
    finish(mesh)
}

pub fn finish(mut mesh: EditableMesh) -> Result<Combined, GeometryError> {
    let Some((minimum, maximum)) = mesh.bounds().filter(|_| !mesh.is_empty()) else {
        return Err(GeometryError::Empty);
    };
    let offset = (minimum + maximum) * 0.5;
    mesh.translate(-offset);
    Ok(Combined {
        mesh,
        offset,
        size: (maximum - minimum).max(Vec3::splat(asterune_geometry::EPSILON)),
    })
}

pub fn fit_geometry_to_mesh(
    geometry: &mut Geometry,
    mesh: EditableMesh,
) -> Result<Vec3, GeometryError> {
    let combined = finish(mesh)?;
    geometry.size = combined.size;
    match &mut geometry.source {
        GeometrySource::Mesh(held) => held.set_mesh(combined.mesh),
        other => {
            *other = GeometrySource::Mesh(Box::new(GeometryComponent::from_mesh(combined.mesh)))
        }
    }
    Ok(combined.offset)
}

pub fn sized_mesh(geometry: &Geometry) -> Option<EditableMesh> {
    let held = geometry.source.mesh()?;
    let scale = held.scale_for(geometry.size);
    let mut mesh = held.mesh().clone();
    if (scale - Vec3::ONE).abs().max_element() > 1.0e-4 {
        mesh.scale(scale);
    }
    Some(mesh)
}

pub fn record_operand(
    object: &ObjectComponent,
    world: Pose,
    solid_world: Pose,
    name: &str,
) -> OperandRecord {
    let mut kept = object.clone();
    kept.frame = Pose::IDENTITY;
    let mesh = match kept.geometry.as_mut().map(|geometry| &mut geometry.source) {
        Some(source @ GeometrySource::Mesh(_)) => {
            let GeometrySource::Mesh(held) =
                std::mem::replace(source, GeometrySource::Primitive(Shape::Block))
            else {
                unreachable!("matched above")
            };
            asterune_geometry::encode_mesh(held.mesh())
        }
        _ => Vec::new(),
    };
    OperandRecord {
        name: name.to_owned(),
        frame: solid_world.relative(world).to_arrays(),
        object: crate::serialize::object_json(&kept),
        mesh,
    }
}

pub fn convex_hull(baked: &BakedGeometry) -> Vec<Vec3> {
    use parry3d::na::Point3;
    if baked.vertices.len() < 4 {
        return Vec::new();
    }
    let points: Vec<Point3<f32>> = baked
        .vertices
        .iter()
        .map(|vertex| Point3::new(vertex.position[0], vertex.position[1], vertex.position[2]))
        .collect();
    let (hull, _) = parry3d::transformation::convex_hull(&points);
    hull.into_iter()
        .map(|point| Vec3::new(point.x, point.y, point.z))
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GeometryRecord {
    #[serde(
        default,
        skip_serializing_if = "shared_bytes::is_empty",
        with = "shared_bytes"
    )]
    pub mesh: Arc<[u8]>,
    #[serde(skip)]
    pub mesh_ref: Option<crate::blobs::BlobHash>,
    #[serde(skip)]
    pub mesh_project: Option<Arc<std::path::Path>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub operands: Vec<OperandRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extent: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub texture: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deformation: Vec<u8>,
}

mod shared_bytes {
    use std::sync::Arc;

    pub(super) fn is_empty(bytes: &Arc<[u8]>) -> bool {
        bytes.is_empty()
    }

    pub(super) fn serialize<S: serde::Serializer>(
        bytes: &Arc<[u8]>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&bytes[..], serializer)
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Arc<[u8]>, D::Error> {
        let bytes: Vec<u8> = serde::Deserialize::deserialize(deserializer)?;
        Ok(bytes.into())
    }
}

impl GeometryComponent {
    pub fn encoded_mesh(&self) -> Arc<[u8]> {
        match &self.undecodable {
            Some(bytes) => Arc::clone(bytes),
            None => Arc::clone(self.encoded.0.get_or_init(|| {
                if !self.body.is_resident()
                    && let Some(bytes) = self.body.blob_bytes()
                {
                    return bytes;
                }
                Arc::from(asterune_geometry::encode_mesh(self.body.mesh()))
            })),
        }
    }

    pub fn to_record(&self) -> GeometryRecord {
        GeometryRecord {
            mesh: self.encoded_mesh(),
            mesh_ref: None,
            mesh_project: None,
            operands: self.operands.clone(),
            extent: Some(self.extent.to_array()),
            texture: String::new(),
            deformation: self
                .deformation
                .as_ref()
                .filter(|deformation| !deformation.is_empty())
                .map(|deformation| deformation.encode())
                .unwrap_or_default(),
        }
    }

    pub fn from_record(record: &GeometryRecord) -> Self {
        let project: Option<Arc<std::path::Path>> = record
            .mesh_project
            .clone()
            .or_else(|| crate::blobs::project_dir().map(Arc::from));
        if record.mesh.is_empty()
            && let Some(hash) = record.mesh_ref
            && let Some(project) = project.clone()
            && let Some(extent) = record
                .extent
                .map(Vec3::from_array)
                .filter(|extent| extent.min_element() > asterune_geometry::EPSILON)
        {
            let mut component = Self {
                body: Body::lazy(project, hash),
                extent,
                volume: Volume::default(),
                operands: record.operands.clone(),
                undecodable: None,
                encoded: EncodedMesh::default(),
                colliders: Arc::default(),
                frozen_collision: None,
                deformation: None,
                poses: deform::PoseCache::default(),
                bindings: deform::BindingCache::default(),
            };
            component.deformation = deform::MeshDeformation::decode(&record.deformation)
                .filter(|deformation| !deformation.is_empty())
                .map(Arc::new);
            return component;
        }
        if record.mesh.is_empty()
            && let Some(hash) = record.mesh_ref
            && let Some(project) = project
            && let Ok(bytes) = crate::blobs::BlobStore::of_project(&project)
                .read(crate::blobs::BlobKind::Mesh, hash)
        {
            let bytes: Arc<[u8]> = Arc::from(bytes);
            crate::blobs::remember_hash(&bytes, hash);
            return Self::from_record(&GeometryRecord {
                mesh: bytes,
                mesh_ref: None,
                ..record.clone()
            });
        }
        let gate = (!record.mesh.is_empty()).then(|| baked_cache::gate(&record.mesh));
        let _baking = gate.as_ref().and_then(|gate| baked_cache::pass(gate));
        let mut component = match baked_cache::find(&record.mesh) {
            Some((bytes, mesh, baked)) => {
                let mut component = Self::from_baked(mesh, baked);
                component.encoded = EncodedMesh::of(Some(bytes));
                component
            }
            None => {
                let cache = (!record.mesh.is_empty())
                    .then(crate::blobs::cache_dir)
                    .flatten()
                    .map(|dir| (dir, crate::blobs::hash_shared(&record.mesh)));
                if let Some((dir, hash)) = &cache
                    && let Some((mesh, baked)) = cooked::load(dir, *hash)
                {
                    let mesh = Arc::new(mesh);
                    let baked = Arc::new(baked);
                    let mut component = Self::from_baked(Arc::clone(&mesh), Arc::clone(&baked));
                    component.encoded =
                        EncodedMesh::of(baked_cache::keep(&record.mesh, &mesh, &baked));
                    component.operands = record.operands.clone();
                    component.deformation = deform::MeshDeformation::decode(&record.deformation)
                        .filter(|deformation| !deformation.is_empty())
                        .map(Arc::new);
                    if let Some(extent) = record.extent {
                        let extent = Vec3::from_array(extent);
                        if extent.min_element() > asterune_geometry::EPSILON {
                            component.extent = extent;
                        }
                    }
                    return component;
                }
                let decoded = asterune_geometry::decode_mesh(&record.mesh);
                let undecodable = (decoded.is_none() && !record.mesh.is_empty())
                    .then(|| Arc::clone(&record.mesh));
                cooked::note_bake();
                let mut component = Self::from_mesh(decoded.unwrap_or_default());
                component.undecodable = undecodable;
                if component.undecodable.is_none()
                    && let Some((dir, hash)) = &cache
                {
                    cooked::store(dir, *hash, component.body.mesh(), component.body.baked());
                }
                if component.undecodable.is_none() {
                    component.encoded = EncodedMesh::of(baked_cache::keep(
                        &record.mesh,
                        component.body.mesh(),
                        component.body.baked(),
                    ));
                }
                component
            }
        };
        component.operands = record.operands.clone();
        component.deformation = deform::MeshDeformation::decode(&record.deformation)
            .filter(|deformation| !deformation.is_empty())
            .map(Arc::new);
        if let Some(extent) = record.extent {
            let extent = Vec3::from_array(extent);
            if extent.min_element() > asterune_geometry::EPSILON {
                component.extent = extent;
            }
        }
        component
    }
}

pub(crate) fn blob_key(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    const WHOLE: usize = 4096;
    const ENDS: usize = 1024;
    const SAMPLES: usize = 64;
    const SAMPLE: usize = 16;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.len().hash(&mut hasher);
    if bytes.len() <= WHOLE {
        bytes.hash(&mut hasher);
    } else {
        bytes[..ENDS].hash(&mut hasher);
        bytes[bytes.len() - ENDS..].hash(&mut hasher);
        let stride = (bytes.len() - SAMPLE) / SAMPLES;
        for index in 0..SAMPLES {
            let at = index * stride;
            bytes[at..at + SAMPLE].hash(&mut hasher);
        }
    }
    hasher.finish()
}

mod baked_cache {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError, Weak};

    use super::{BakedGeometry, EditableMesh};

    struct Entry {
        bytes: Arc<[u8]>,
        encoded: Arc<[u8]>,
        mesh: Weak<EditableMesh>,
        baked: Weak<BakedGeometry>,
    }

    #[derive(Default)]
    struct Cache {
        entries: HashMap<u64, Vec<Entry>>,
        addresses: HashMap<usize, (Weak<[u8]>, u64)>,
        sweep_at: usize,
        len: usize,
    }

    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

    fn key(bytes: &[u8]) -> u64 {
        super::blob_key(bytes)
    }

    fn address(bytes: &Arc<[u8]>) -> usize {
        Arc::as_ptr(bytes) as *const u8 as usize
    }

    fn known_key(cache: &Cache, bytes: &Arc<[u8]>) -> Option<u64> {
        let (seen, key) = cache.addresses.get(&address(bytes))?;
        let seen = seen.upgrade()?;
        Arc::ptr_eq(&seen, bytes).then_some(*key)
    }

    pub(super) fn find(
        bytes: &Arc<[u8]>,
    ) -> Option<(Arc<[u8]>, Arc<EditableMesh>, Arc<BakedGeometry>)> {
        if bytes.is_empty() {
            return None;
        }
        let lock = || {
            CACHE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        };
        let known = known_key(lock().as_ref()?, bytes);
        let (key, by_address) = match known {
            Some(key) => (key, true),
            None => (key(bytes), false),
        };
        let mut guard = lock();
        let cache = guard.as_mut()?;
        let found = cache
            .entries
            .get(&key)?
            .iter()
            .filter(|entry| Arc::ptr_eq(&entry.bytes, bytes) || *entry.bytes == **bytes)
            .find_map(|entry| {
                Some((
                    Arc::clone(&entry.encoded),
                    entry.mesh.upgrade()?,
                    entry.baked.upgrade()?,
                ))
            })?;
        if !by_address {
            cache
                .addresses
                .insert(address(bytes), (Arc::downgrade(bytes), key));
        }
        Some(found)
    }

    pub(super) fn gate(bytes: &Arc<[u8]>) -> Arc<Mutex<()>> {
        let mut gates = GATES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let gates = gates.get_or_insert_with(HashMap::new);
        if gates.len() > 4096 {
            gates.retain(|_, (seen, _)| seen.strong_count() > 0);
        }
        let entry = gates
            .entry(address(bytes))
            .or_insert_with(|| (Arc::downgrade(bytes), Arc::default()));
        if !entry
            .0
            .upgrade()
            .is_some_and(|seen| Arc::ptr_eq(&seen, bytes))
        {
            *entry = (Arc::downgrade(bytes), Arc::default());
        }
        Arc::clone(&entry.1)
    }

    pub(super) fn pass(gate: &Mutex<()>) -> Option<MutexGuard<'_, ()>> {
        if rayon::current_thread_index().is_none() {
            return Some(gate.lock().unwrap_or_else(PoisonError::into_inner));
        }
        match gate.try_lock() {
            Ok(held) => Some(held),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    type Gates = HashMap<usize, (Weak<[u8]>, Arc<Mutex<()>>)>;
    static GATES: Mutex<Option<Gates>> = Mutex::new(None);

    pub(super) fn keep(
        bytes: &Arc<[u8]>,
        mesh: &Arc<EditableMesh>,
        baked: &Arc<BakedGeometry>,
    ) -> Option<Arc<[u8]>> {
        if bytes.is_empty() {
            return None;
        }
        let kept: Arc<[u8]> = if asterune_geometry::is_current_encoding(bytes) {
            Arc::clone(bytes)
        } else {
            Arc::from(asterune_geometry::encode_mesh(mesh))
        };
        let key = key(bytes);
        let mut cache = CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cache = cache.get_or_insert_with(Cache::default);
        cache
            .addresses
            .insert(address(bytes), (Arc::downgrade(bytes), key));
        let mut keys = vec![(key, Arc::clone(bytes))];
        if !Arc::ptr_eq(&kept, bytes) {
            keys.push((self::key(&kept), Arc::clone(&kept)));
        }
        for (key, bytes) in keys {
            let slot = cache.entries.entry(key).or_default();
            slot.retain(|entry| entry.baked.strong_count() > 0 && *entry.bytes != *bytes);
            slot.push(Entry {
                bytes,
                encoded: Arc::clone(&kept),
                mesh: Arc::downgrade(mesh),
                baked: Arc::downgrade(baked),
            });
            cache.len += 1;
        }
        if cache.len > cache.sweep_at {
            cache.entries.retain(|_, slot| {
                slot.retain(|entry| entry.baked.strong_count() > 0);
                !slot.is_empty()
            });
            cache.len = cache.entries.values().map(Vec::len).sum();
            cache
                .addresses
                .retain(|_, (seen, _)| seen.strong_count() > 0);
            cache.sweep_at = (cache.len * 2).max(256);
        }
        Some(kept)
    }
}

pub mod cooked;
pub mod deform;

#[cfg(test)]
mod tests;
