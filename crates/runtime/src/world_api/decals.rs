use super::component_view::component_view;
use super::{Class, Handle, WorldEdit, WorldError, WorldRead};
use crate::instance::FaceAppearanceComponent;

component_view!(DecalRef, DecalMut, FaceAppearanceComponent, "FaceInstance");

impl DecalRef<'_> {
    pub fn texture(&self) -> String {
        self.component.texture.clone()
    }

    pub fn transparency(&self) -> f32 {
        self.component.transparency
    }

    pub fn face(&self) -> super::NormalId {
        use super::EngineEnum;
        super::NormalId::from_value(u32::from(self.component.face))
            .unwrap_or(super::NormalId::Front)
    }

    pub fn tiled(&self) -> bool {
        self.component.tiled
    }

    pub fn meters_per_tile_u(&self) -> f32 {
        self.component.metres_per_tile_u
    }

    pub fn meters_per_tile_v(&self) -> f32 {
        self.component.metres_per_tile_v
    }
}

#[asterune_macros::api(class = "FaceInstance", family = "face_instance.look", read = DecalRef)]
impl DecalMut<'_> {
    /// The image it shows on its part's face (an asset ID).
    #[api(
        property = "Texture", get = texture, ty = "Content", replicate, changed,
        reflect = property("Texture", Variant::ContentId(String::new()))
    )]
    pub fn set_texture(&mut self, texture: String) -> Result<(), WorldError> {
        self.set("Texture", texture, |decal| &mut decal.texture)
    }

    /// How see-through it is: 0 opaque, 1 invisible.
    #[api(
        property = "Transparency", get = transparency, replicate, changed,
        reflect = property("Transparency", Variant::Float(0.0))
    )]
    pub fn set_transparency(&mut self, transparency: f32) -> Result<(), WorldError> {
        self.set("Transparency", transparency.clamp(0.0, 1.0), |decal| {
            &mut decal.transparency
        })
    }
}

#[asterune_macros::api(class = "Decal", family = "decal.face", read = DecalRef)]
impl DecalMut<'_> {
    /// Which face of its part it is on.
    #[api(
        property = "Face", get = face, ty = "Enum.NormalId", replicate, changed,
        reflect = property("Face", Variant::Enum(EnumValue { enum_name: "NormalId", value: 5 }))
    )]
    pub fn set_face(&mut self, face: crate::world_api::NormalId) -> Result<(), WorldError> {
        use crate::world_api::EngineEnum;
        self.set("Face", face.value() as u8, |decal| &mut decal.face)
    }
}

#[asterune_macros::api(class = "Decal", family = "decal.tiling", read = DecalRef)]
impl DecalMut<'_> {
    /// Whether the image repeats across the face in tiles rather than
    /// stretching over it.
    #[api(
        property = "Tiled", get = tiled, replicate, changed,
        reflect = property("Tiled", Variant::Bool(false))
    )]
    pub fn set_tiled(&mut self, tiled: bool) -> Result<(), WorldError> {
        self.set("Tiled", tiled, |decal| &mut decal.tiled)
    }

    /// How wide one tile is, in metres (0 or less is ignored).
    #[api(
        property = "MetersPerTileU", get = meters_per_tile_u, replicate, changed,
        reflect = property("MetersPerTileU", Variant::Float(0.5))
    )]
    pub fn set_meters_per_tile_u(&mut self, metres: f32) -> Result<(), WorldError> {
        let metres = tile_size("MetersPerTileU", metres)?;
        match metres {
            Some(metres) => self.set("MetersPerTileU", metres, |decal| {
                &mut decal.metres_per_tile_u
            }),
            None => Ok(()),
        }
    }

    /// How tall one tile is, in metres (0 or less is ignored).
    #[api(
        property = "MetersPerTileV", get = meters_per_tile_v, replicate, changed,
        reflect = property("MetersPerTileV", Variant::Float(0.5))
    )]
    pub fn set_meters_per_tile_v(&mut self, metres: f32) -> Result<(), WorldError> {
        let metres = tile_size("MetersPerTileV", metres)?;
        match metres {
            Some(metres) => self.set("MetersPerTileV", metres, |decal| {
                &mut decal.metres_per_tile_v
            }),
            None => Ok(()),
        }
    }
}

fn tile_size(property: &'static str, metres: f32) -> Result<Option<f32>, WorldError> {
    if !metres.is_finite() {
        return Err(WorldError::Invalid {
            property,
            reason: "must be finite".into(),
        });
    }
    Ok((metres > 0.0).then_some(metres))
}

impl WorldRead<'_> {
    pub fn decal<T: Class>(&self, decal: Handle<T>) -> Result<DecalRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, decal)?;
        DecalRef::of(self.world, id)
    }
}

impl WorldEdit<'_> {
    pub fn decal_mut<T: Class>(&mut self, decal: Handle<T>) -> Result<DecalMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, decal)?;
        DecalRef::of(self.world, id)?;
        Ok(DecalMut::unchecked(self.world, id))
    }
}
