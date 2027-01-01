use glam::Vec3;

use super::color::LuaColor;
use super::dimensions::{LuaUDim, LuaUDim2, LuaVec2};
use super::identity::LuaEnumItem;
use super::spatial::LuaVec3;
use super::transform::LuaTransform;
use crate::world_api::{AnimationPriority, Color, Transform};

pub(crate) trait AstraValue: Sized {
    type Astra: mlua::FromLua + 'static;
    type Out: mlua::IntoLua + 'static;

    fn to_astra(self) -> Self::Out;

    fn from_astra(value: Self::Astra) -> Self;
}

impl AstraValue for Vec3 {
    type Astra = LuaVec3;
    type Out = LuaVec3;

    fn to_astra(self) -> LuaVec3 {
        LuaVec3(self)
    }

    fn from_astra(value: LuaVec3) -> Self {
        value.0
    }
}

impl AstraValue for glam::Vec2 {
    type Astra = LuaVec2;
    type Out = LuaVec2;

    fn to_astra(self) -> LuaVec2 {
        LuaVec2(self)
    }

    fn from_astra(value: LuaVec2) -> Self {
        value.0
    }
}

impl AstraValue for crate::world::UDim2 {
    type Astra = LuaUDim2;
    type Out = LuaUDim2;

    fn to_astra(self) -> LuaUDim2 {
        LuaUDim2 {
            x: LuaUDim {
                scale: self.x_scale,
                offset: self.x_offset,
            },
            y: LuaUDim {
                scale: self.y_scale,
                offset: self.y_offset,
            },
        }
    }

    fn from_astra(value: LuaUDim2) -> Self {
        crate::world::UDim2::new(value.x.scale, value.x.offset, value.y.scale, value.y.offset)
    }
}

impl AstraValue for Transform {
    type Astra = LuaTransform;
    type Out = LuaTransform;

    fn to_astra(self) -> LuaTransform {
        LuaTransform {
            position: self.position,
            rotation: self.rotation,
            ..LuaTransform::IDENTITY
        }
    }

    fn from_astra(value: LuaTransform) -> Self {
        Transform::new(value.position, value.rotation)
    }
}

impl AstraValue for Color {
    type Astra = LuaColor;
    type Out = LuaColor;

    fn to_astra(self) -> LuaColor {
        LuaColor(self.to_array())
    }

    fn from_astra(value: LuaColor) -> Self {
        let [r, g, b] = value.0;
        Color::new(r, g, b)
    }
}

macro_rules! plain {
    ($($ty:ty),*) => {
        $(impl AstraValue for $ty {
            type Astra = $ty;
    type Out = $ty;

            fn to_astra(self) -> $ty {
                self
            }

            fn from_astra(value: $ty) -> Self {
                value
            }
        })*
    };
}

plain!(f32, f64, bool, i32, i64, String);

pub(crate) struct LuaWhole32(u32);

impl mlua::FromLua for LuaWhole32 {
    fn from_lua(value: mlua::Value, _: &mlua::Lua) -> mlua::Result<Self> {
        let number = match value {
            mlua::Value::Integer(n) => n as f64,
            mlua::Value::Number(n) => n,
            other => {
                return Err(mlua::Error::runtime(format!(
                    "expected a whole number, got {}",
                    other.type_name()
                )));
            }
        };
        if number.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&number) {
            Ok(Self(number as u32))
        } else {
            Err(mlua::Error::runtime(format!(
                "expected a whole number from 0 to {}, got {number}",
                u32::MAX
            )))
        }
    }
}

impl AstraValue for u32 {
    type Astra = LuaWhole32;
    type Out = u32;

    fn to_astra(self) -> u32 {
        self
    }

    fn from_astra(value: LuaWhole32) -> Self {
        value.0
    }
}

pub(crate) struct LuaAnimationPriority(AnimationPriority);

impl mlua::FromLua for LuaAnimationPriority {
    fn from_lua(value: mlua::Value, lua: &mlua::Lua) -> mlua::Result<Self> {
        let item = LuaEnumItem::from_lua(value, lua)?;
        match AnimationPriority::from_value(item.value) {
            Some(priority) if item.enum_type == "AnimationPriority" => Ok(Self(priority)),
            _ => Err(mlua::Error::runtime("expected Enum.AnimationPriority")),
        }
    }
}

impl AstraValue for AnimationPriority {
    type Astra = LuaAnimationPriority;
    type Out = LuaEnumItem;

    fn to_astra(self) -> LuaEnumItem {
        LuaEnumItem {
            enum_type: "AnimationPriority",
            name: self.name(),
            value: self.value(),
        }
    }

    fn from_astra(value: LuaAnimationPriority) -> Self {
        value.0
    }
}

pub(crate) struct LuaMaterial(pub(crate) crate::world_api::Material);

impl mlua::FromLua for LuaMaterial {
    fn from_lua(value: mlua::Value, _: &mlua::Lua) -> mlua::Result<Self> {
        crate::scripting::objects::object::material_from_value(value)
            .map(|index| Self(crate::world_api::Material::from_index(index)))
    }
}

impl AstraValue for crate::world_api::Material {
    type Astra = LuaMaterial;
    type Out = LuaEnumItem;

    fn to_astra(self) -> LuaEnumItem {
        LuaEnumItem {
            enum_type: "Material",
            name: self.name(),
            value: self.value(),
        }
    }

    fn from_astra(value: LuaMaterial) -> Self {
        value.0
    }
}

pub(crate) struct LuaShape(crate::world_api::Shape);

impl mlua::FromLua for LuaShape {
    fn from_lua(value: mlua::Value, _: &mlua::Lua) -> mlua::Result<Self> {
        crate::scripting::objects::object::shape_from_value(value).map(Self)
    }
}

impl AstraValue for crate::world_api::Shape {
    type Astra = LuaShape;
    type Out = LuaEnumItem;

    fn to_astra(self) -> LuaEnumItem {
        let (name, value) = crate::enums::SHAPES
            .iter()
            .copied()
            .find(|(_, value)| *value == self as u32)
            .unwrap_or(("Block", 1));
        LuaEnumItem {
            enum_type: "Shape",
            name,
            value,
        }
    }

    fn from_astra(value: LuaShape) -> Self {
        value.0
    }
}

impl AstraValue for crate::reflection::UDimValue {
    type Astra = LuaUDim;
    type Out = LuaUDim;

    fn to_astra(self) -> LuaUDim {
        LuaUDim {
            scale: self.scale,
            offset: self.offset,
        }
    }

    fn from_astra(value: LuaUDim) -> Self {
        Self {
            scale: value.scale,
            offset: value.offset,
        }
    }
}

impl AstraValue for crate::world_api::NumberRange {
    type Astra = super::sequences::LuaNumberRange;
    type Out = super::sequences::LuaNumberRange;

    fn to_astra(self) -> Self::Out {
        crate::scripting::instances::tree::number_range_item(self)
    }

    fn from_astra(value: Self::Astra) -> Self {
        crate::scripting::instances::tree::number_range_component(value)
    }
}

impl AstraValue for crate::world_api::NumberSequence {
    type Astra = super::sequences::LuaNumberSequence;
    type Out = super::sequences::LuaNumberSequence;

    fn to_astra(self) -> Self::Out {
        crate::scripting::instances::tree::number_sequence_item(&self)
    }

    fn from_astra(value: Self::Astra) -> Self {
        crate::scripting::instances::tree::number_sequence_component(value)
    }
}

impl AstraValue for crate::world_api::ColorSequence {
    type Astra = super::sequences::LuaColorSequence;
    type Out = super::sequences::LuaColorSequence;

    fn to_astra(self) -> Self::Out {
        crate::scripting::instances::tree::color_sequence_item(&self)
    }

    fn from_astra(value: Self::Astra) -> Self {
        crate::scripting::instances::tree::color_sequence_component(value)
    }
}

pub(crate) struct LuaCornerRadii(crate::world_api::CornerRadii);

impl mlua::FromLua for LuaCornerRadii {
    fn from_lua(value: mlua::Value, _: &mlua::Lua) -> mlua::Result<Self> {
        crate::scripting::gui_instances::corners_from_lua(&value)?
            .map(|radii| Self(crate::world_api::CornerRadii(radii)))
            .ok_or_else(|| mlua::Error::runtime("Corners expects radii"))
    }
}

impl mlua::IntoLua for LuaCornerRadii {
    fn into_lua(self, lua: &mlua::Lua) -> mlua::Result<mlua::Value> {
        let table = lua.create_table()?;
        for (index, name) in ["TopLeft", "TopRight", "BottomRight", "BottomLeft"]
            .into_iter()
            .enumerate()
        {
            table.set(name, self.0.0[index])?;
        }
        Ok(mlua::Value::Table(table))
    }
}

impl AstraValue for crate::world_api::CornerRadii {
    type Astra = LuaCornerRadii;
    type Out = LuaCornerRadii;

    fn to_astra(self) -> LuaCornerRadii {
        LuaCornerRadii(self)
    }

    fn from_astra(value: LuaCornerRadii) -> Self {
        value.0
    }
}

pub(crate) struct LuaFontFace(crate::world_api::FontFace);

impl mlua::FromLua for LuaFontFace {
    fn from_lua(value: mlua::Value, _: &mlua::Lua) -> mlua::Result<Self> {
        use crate::world_api::FontFace;
        Ok(Self(match &value {
            mlua::Value::Nil => FontFace::Default,
            mlua::Value::String(text) => FontFace::Asset(text.to_str()?.to_string()),
            mlua::Value::UserData(data) => {
                let font = data
                    .borrow::<super::misc::LuaFont>()
                    .map_err(|_| mlua::Error::runtime("FontFace takes a Font or a content id"))?;
                FontFace::Font {
                    family: font.family().to_owned(),
                    weight: font.weight(),
                    italic: font.italic(),
                }
            }
            _ => {
                return Err(mlua::Error::runtime(
                    "FontFace takes a Font or a content id",
                ));
            }
        }))
    }
}

impl AstraValue for crate::world_api::FontFace {
    type Astra = LuaFontFace;
    type Out = super::misc::LuaFont;

    fn to_astra(self) -> super::misc::LuaFont {
        use crate::world_api::FontFace;
        match self {
            FontFace::Font {
                family,
                weight,
                italic,
            } => super::misc::LuaFont::from_parts(family, weight, italic),
            FontFace::Asset(family) => super::misc::LuaFont::from_parts(family, 400, false),
            FontFace::Default => super::misc::LuaFont::from_parts("Legacy".into(), 400, false),
        }
    }

    fn from_astra(value: LuaFontFace) -> Self {
        value.0
    }
}

impl AstraValue for crate::world_api::Ray {
    type Astra = super::spatial::LuaRay;
    type Out = super::spatial::LuaRay;

    fn to_astra(self) -> super::spatial::LuaRay {
        super::spatial::LuaRay {
            origin: self.origin,
            direction: self.direction,
        }
    }

    fn from_astra(value: super::spatial::LuaRay) -> Self {
        Self {
            origin: value.origin,
            direction: value.direction,
        }
    }
}

pub(crate) struct LuaRectArg(crate::world_api::Rect);

impl mlua::FromLua for LuaRectArg {
    fn from_lua(value: mlua::Value, lua: &mlua::Lua) -> mlua::Result<Self> {
        let edges = match &value {
            mlua::Value::Table(table) => [
                table.get::<f32>(1).unwrap_or(0.0),
                table.get::<f32>(2).unwrap_or(0.0),
                table.get::<f32>(3).unwrap_or(0.0),
                table.get::<f32>(4).unwrap_or(0.0),
            ],
            _ => <super::random_time::LuaRect as mlua::FromLua>::from_lua(value, lua)?.to_array(),
        };
        Ok(Self(crate::world_api::Rect::from_array(edges)))
    }
}

impl AstraValue for crate::world_api::Rect {
    type Astra = LuaRectArg;
    type Out = super::random_time::LuaRect;

    fn to_astra(self) -> super::random_time::LuaRect {
        super::random_time::LuaRect::from_array(self.to_array())
    }

    fn from_astra(value: LuaRectArg) -> Self {
        value.0
    }
}

impl AstraValue for crate::world_api::Region3 {
    type Astra = super::spatial::LuaRegion3;
    type Out = super::spatial::LuaRegion3;

    fn to_astra(self) -> super::spatial::LuaRegion3 {
        super::spatial::LuaRegion3 {
            min: self.min,
            max: self.max,
        }
    }

    fn from_astra(value: super::spatial::LuaRegion3) -> Self {
        Self {
            min: value.min,
            max: value.max,
        }
    }
}

impl AstraValue for crate::world_api::ProjectionMatrix {
    type Astra = Vec<f32>;
    type Out = Vec<f32>;

    fn to_astra(self) -> Vec<f32> {
        self.0
    }

    fn from_astra(value: Vec<f32>) -> Self {
        Self(value)
    }
}

pub(crate) struct LuaShaderParameter(crate::world_api::ShaderParameter);

impl mlua::FromLua for LuaShaderParameter {
    fn from_lua(value: mlua::Value, _: &mlua::Lua) -> mlua::Result<Self> {
        crate::scripting::bindings::shader_effect::parameter_of(&value)
            .map(|value| Self(crate::world_api::ShaderParameter(value)))
    }
}

impl AstraIn for crate::world_api::ShaderParameter {
    type AstraIn = LuaShaderParameter;

    fn from_astra_in(
        value: LuaShaderParameter,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        Ok(value.0)
    }
}

pub(crate) trait AstraArgs: Sized {
    type Astra: mlua::FromLuaMulti + 'static;

    fn from_astra(values: Self::Astra, ctx: &crate::scripting::context::Ctx) -> mlua::Result<Self>;
}

macro_rules! astra_args {
    ($($name:ident),*) => {
        impl<$($name: AstraIn),*> AstraArgs for ($($name,)*) {
            type Astra = ($($name::AstraIn,)*);

            #[allow(non_snake_case, clippy::unused_unit, unused_variables)]
            #[inline]
            fn from_astra(
                ($($name,)*): Self::Astra,
                ctx: &crate::scripting::context::Ctx,
            ) -> mlua::Result<Self> {
                Ok(($($name::from_astra_in($name, ctx)?,)*))
            }
        }
    };
}

astra_args!();
astra_args!(A);
astra_args!(A, B);
astra_args!(A, B, C);
astra_args!(A, B, C, D);
astra_args!(A, B, C, D, E);
astra_args!(A, B, C, D, E, F);

pub(crate) trait AstraReturn {
    type Out: mlua::IntoLuaMulti + 'static;

    fn to_astra_return(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self::Out>;
}

impl AstraReturn for () {
    type Out = ();

    #[inline]
    fn to_astra_return(
        self,
        _: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<()> {
        Ok(())
    }
}

impl<A: AstraOut, B: AstraOut> AstraReturn for (A, B) {
    type Out = (A::Out, B::Out);

    fn to_astra_return(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<(A::Out, B::Out)> {
        Ok((
            self.0.to_astra_out(lua, ctx)?,
            self.1.to_astra_out(lua, ctx)?,
        ))
    }
}

impl<A: AstraOut, B: AstraOut, C: AstraOut> AstraReturn for (A, B, C) {
    type Out = (A::Out, B::Out, C::Out);

    fn to_astra_return(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self::Out> {
        Ok((
            self.0.to_astra_out(lua, ctx)?,
            self.1.to_astra_out(lua, ctx)?,
            self.2.to_astra_out(lua, ctx)?,
        ))
    }
}

impl<A: AstraOut, B: AstraOut, C: AstraOut, D: AstraOut> AstraReturn for (A, B, C, D) {
    type Out = (A::Out, B::Out, C::Out, D::Out);

    fn to_astra_return(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self::Out> {
        Ok((
            self.0.to_astra_out(lua, ctx)?,
            self.1.to_astra_out(lua, ctx)?,
            self.2.to_astra_out(lua, ctx)?,
            self.3.to_astra_out(lua, ctx)?,
        ))
    }
}

impl<T: AstraOut> AstraReturn for T {
    type Out = T::Out;

    #[inline]
    fn to_astra_return(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<T::Out> {
        self.to_astra_out(lua, ctx)
    }
}

pub(crate) trait AstraSignalArgs {
    fn to_values(self, lua: &mlua::Lua, ctx: &crate::scripting::context::Ctx) -> Vec<mlua::Value>;
}

macro_rules! astra_signal_args {
    ($($name:ident),*) => {
        impl<$($name: AstraOut),*> AstraSignalArgs for ($($name,)*) {
            #[allow(non_snake_case, unused_variables)]
            fn to_values(
                self,
                lua: &mlua::Lua,
                ctx: &crate::scripting::context::Ctx,
            ) -> Vec<mlua::Value> {
                let ($($name,)*) = self;
                vec![$($name
                    .to_astra_out(lua, ctx)
                    .and_then(|value| mlua::IntoLua::into_lua(value, lua))
                    .unwrap_or(mlua::Value::Nil)),*]
            }
        }
    };
}

astra_signal_args!();
astra_signal_args!(A);
astra_signal_args!(A, B);
astra_signal_args!(A, B, C);
astra_signal_args!(A, B, C, D);

pub(crate) struct LuaCharacterState(crate::world::CharacterStateType);

impl mlua::FromLua for LuaCharacterState {
    fn from_lua(value: mlua::Value, _: &mlua::Lua) -> mlua::Result<Self> {
        crate::scripting::objects::object::character_state_from_value(value).map(Self)
    }
}

impl AstraValue for crate::world::CharacterStateType {
    type Astra = LuaCharacterState;
    type Out = LuaEnumItem;

    fn to_astra(self) -> LuaEnumItem {
        crate::scripting::objects::object::character_state_enum_item(self)
    }

    fn from_astra(value: LuaCharacterState) -> Self {
        value.0
    }
}

pub(crate) struct LuaEngineEnum<E>(E);

impl<E: crate::world_api::EngineEnum> mlua::FromLua for LuaEngineEnum<E> {
    fn from_lua(value: mlua::Value, _: &mlua::Lua) -> mlua::Result<Self> {
        super::identity::enum_property_value(value, E::ENUM, E::items(), "the value")
            .ok()
            .and_then(E::from_value)
            .map(Self)
            .ok_or_else(|| mlua::Error::runtime(format!("expected Enum.{}", E::ENUM)))
    }
}

macro_rules! engine_enums {
    ($($ty:ty),* $(,)?) => {
        $(impl AstraValue for $ty {
            type Astra = LuaEngineEnum<$ty>;
            type Out = LuaEnumItem;

            fn to_astra(self) -> LuaEnumItem {
                use crate::world_api::EngineEnum;
                LuaEnumItem {
                    enum_type: <$ty as EngineEnum>::ENUM,
                    name: <$ty as EngineEnum>::name(self),
                    value: <$ty as EngineEnum>::value(self),
                }
            }

            fn from_astra(value: LuaEngineEnum<$ty>) -> Self {
                value.0
            }
        })*
    };
}

engine_enums!(
    crate::world_api::WindowMode,
    crate::world_api::Platform,
    crate::world_api::GraphicsQuality,
    crate::world_api::AntiAliasingMethod,
    crate::world_api::EasingStyle,
    crate::world_api::EasingDirection,
    crate::world_api::PreferredInput,
    crate::world_api::UserTransform,
    crate::world_api::VrSessionState,
    crate::world_api::ControllerButton,
    crate::world_api::VrTouchpad,
    crate::world_api::VrTouchpadMode,
    crate::world_api::VrScaling,
    crate::world_api::VrLocomotion,
    crate::world_api::VrTurnMode,
    crate::world_api::VrLaserPointerMode,
    crate::world_api::VrMovementDirection,
    crate::world_api::BuiltInUI,
    crate::world_api::KeyCode,
    crate::world_api::InputType,
    crate::world_api::ProximityPromptExclusivity,
    crate::world_api::ProximityPromptStyle,
    crate::world_api::AspectType,
    crate::world_api::DominantAxis,
    crate::world_api::RenderLayer,
    crate::world_api::CameraProjection,
    crate::world_api::CameraBlendStyle,
    crate::world_api::ParticleAttractorShape,
    crate::world_api::SurfaceGuiSizingMode,
    crate::world_api::GradientSweep,
    crate::world_api::IkSolver,
    crate::world_api::PoseEasingStyle,
    crate::world_api::ApplyStrokeMode,
    crate::world_api::SceneFraming,
    crate::world_api::ReverbType,
    crate::world_api::BubbleColor,
    crate::world_api::TeleportState,
    crate::world_api::RollOffMode,
    crate::world_api::ScaleType,
    crate::world_api::ResamplerMode,
    crate::world_api::AssetStatus,
    crate::world_api::SceneRenderMode,
    crate::world_api::ExposureMode,
    crate::world_api::Tonemapper,
    crate::world_api::LightingStyle,
    crate::world_api::CharacterCollisionType,
    crate::world_api::StrokeAlign,
    crate::world_api::Flow,
    crate::world_api::Align,
    crate::world_api::Justify,
    crate::world_api::PoseEasingDirection,
    crate::world_api::PaintTarget,
    crate::world_api::GravityFieldShape,
    crate::world_api::GravityFalloff,
    crate::world_api::FontWeight,
    crate::world_api::FontStyle,
    crate::world_api::TextTruncate,
    crate::world_api::TextXAlignment,
    crate::world_api::TextYAlignment,
    crate::world_api::AutomaticSize,
    crate::world_api::BorderMode,
    crate::world_api::InputSink,
    crate::world_api::SizeConstraint,
    crate::world_api::GuiLayout,
    crate::world_api::GuiState,
    crate::world_api::FocusScope,
    crate::world_api::ArrowKeys,
    crate::world_api::AccessibleRole,
    crate::world_api::AccessibleChecked,
    crate::world_api::AccessibleExpanded,
    crate::world_api::ActuatorType,
    crate::world_api::ActuatorRelativeTo,
    crate::world_api::PositionAlignmentMode,
    crate::world_api::OrientationAlignmentMode,
    crate::world_api::AlignType,
    crate::world_api::VelocityConstraintMode,
    crate::world_api::ReflectionProbeUpdateMode,
    crate::world_api::BakeState,
    crate::world_api::LightRenderLayer,
    crate::world_api::TextureMode,
    crate::world_api::NormalId,
    crate::world_api::ParticleEmitterPreset,
    crate::world_api::ParticleOrientation,
    crate::world_api::ParticleFlipbookLayout,
    crate::world_api::ParticleFlipbookMode,
    crate::world_api::ParticleCollisionMode,
    crate::world_api::ParticleSubEmitterTrigger,
    crate::world_api::MouseBehavior,
    crate::world_api::FogVolumeShape,
    crate::world_api::VolumeShape,
);

pub(crate) trait AstraIn: Sized {
    type AstraIn: mlua::FromLua + 'static;

    fn from_astra_in(
        value: Self::AstraIn,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self>;
}

impl<T: AstraValue> AstraIn for T {
    type AstraIn = T::Astra;

    #[inline]
    fn from_astra_in(value: T::Astra, _: &crate::scripting::context::Ctx) -> mlua::Result<Self> {
        Ok(T::from_astra(value))
    }
}

fn handle_from<C: crate::world_api::Class>(
    value: &mlua::Value,
    ctx: &crate::scripting::context::Ctx,
) -> mlua::Result<crate::world_api::Handle<C>> {
    use crate::scripting::instances::tree::{InstanceRef, instance_ref};
    let id = match instance_ref(value) {
        InstanceRef::Id(id) => id,
        InstanceRef::Missing(why) => return Err(mlua::Error::runtime(why)),
        InstanceRef::Other => {
            return Err(mlua::Error::runtime(format!("expected {}", C::NAME)));
        }
    };
    let world = ctx.world.borrow();
    if C::NAME == "Instance" && world.node(id).is_none() {
        return Ok(crate::world_api::Handle::new(world.scene_id(), id));
    }
    crate::world_api::WorldRead::new(&world)
        .handle::<C>(id)
        .map_err(|error| mlua::Error::runtime(format!("expected {}: {error}", C::NAME)))
}

impl<C: crate::world_api::Class> AstraIn for crate::world_api::Handle<C> {
    type AstraIn = mlua::Value;

    fn from_astra_in(
        value: mlua::Value,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        handle_from(&value, ctx)
    }
}

impl<T: AstraValue + 'static> AstraIn for Option<T>
where
    T::Astra: 'static,
{
    type AstraIn = Option<T::Astra>;

    fn from_astra_in(
        value: Self::AstraIn,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        Ok(value.map(T::from_astra))
    }
}

impl<C: crate::world_api::Class> AstraIn for Option<crate::world_api::Handle<C>> {
    type AstraIn = mlua::Value;

    fn from_astra_in(
        value: mlua::Value,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        match value {
            mlua::Value::Nil => Ok(None),
            value => handle_from(&value, ctx)
                .map(Some)
                .map_err(|_| mlua::Error::runtime(format!("expected {} or nil", C::NAME))),
        }
    }
}

impl<C: crate::world_api::Class> AstraIn for Vec<crate::world_api::Handle<C>> {
    type AstraIn = mlua::Table;

    fn from_astra_in(
        table: mlua::Table,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        table
            .sequence_values::<mlua::Value>()
            .map(|value| handle_from(&value?, ctx))
            .collect()
    }
}

fn player_from(value: &mlua::Value) -> mlua::Result<crate::world_api::PlayerId> {
    match value {
        mlua::Value::Integer(id) => Ok(crate::world_api::PlayerId(i64::from(*id))),
        mlua::Value::Number(id) if id.fract() == 0.0 => Ok(crate::world_api::PlayerId(*id as i64)),
        mlua::Value::UserData(data) => data
            .borrow::<crate::scripting::characters::player::LuaPlayer>()
            .map(|player| crate::world_api::PlayerId(player.id()))
            .map_err(|_| mlua::Error::runtime("expected a Player or a UserId")),
        _ => Err(mlua::Error::runtime("expected a Player or a UserId")),
    }
}

impl AstraIn for crate::world_api::PlayerId {
    type AstraIn = mlua::Value;

    fn from_astra_in(value: mlua::Value, _: &crate::scripting::context::Ctx) -> mlua::Result<Self> {
        player_from(&value)
    }
}

impl AstraIn for Vec<crate::world_api::PlayerId> {
    type AstraIn = mlua::Value;

    fn from_astra_in(value: mlua::Value, _: &crate::scripting::context::Ctx) -> mlua::Result<Self> {
        let mut players = Vec::new();
        let mut take = |value: &mlua::Value| -> mlua::Result<()> {
            let player = player_from(value)
                .map_err(|_| mlua::Error::runtime("takes a Player or a list of Players"))?;
            if !players.contains(&player) {
                players.push(player);
            }
            Ok(())
        };
        match &value {
            mlua::Value::Table(list) => {
                for item in list.clone().sequence_values::<mlua::Value>() {
                    take(&item?)?;
                }
            }
            other => take(other)?,
        }
        Ok(players)
    }
}

impl AstraIn for Option<crate::world_api::PlayerId> {
    type AstraIn = mlua::Value;

    fn from_astra_in(value: mlua::Value, _: &crate::scripting::context::Ctx) -> mlua::Result<Self> {
        match value {
            mlua::Value::Nil => Ok(None),
            value => player_from(&value).map(Some),
        }
    }
}

pub(crate) trait AstraOut {
    type Out: mlua::IntoLua + 'static;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self::Out>;
}

impl<T: AstraValue> AstraOut for T {
    type Out = T::Out;

    #[inline]
    fn to_astra_out(
        self,
        _: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<T::Out> {
        Ok(self.to_astra())
    }
}

impl<C: crate::world_api::Class> AstraOut for crate::world_api::Handle<C> {
    type Out = mlua::Value;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Value> {
        crate::scripting::instances::tree::instance_value(lua, ctx, self.id())
    }
}

impl<C: crate::world_api::Class> AstraOut for Vec<crate::world_api::Handle<C>> {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let table = lua.create_table_with_capacity(self.len(), 0)?;
        for handle in self {
            table.push(crate::scripting::instances::tree::instance_value(
                lua,
                ctx,
                handle.id(),
            )?)?;
        }
        Ok(table)
    }
}

impl AstraIn for Option<Vec<String>> {
    type AstraIn = Option<Vec<String>>;

    fn from_astra_in(
        value: Self::AstraIn,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        Ok(value)
    }
}

impl AstraOut for Option<Vec<String>> {
    type Out = Option<Vec<String>>;

    fn to_astra_out(
        self,
        _: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Option<Vec<String>>> {
        Ok(self)
    }
}

impl AstraOut for Vec<String> {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        lua.create_sequence_from(self)
    }
}

impl<T: AstraValue> AstraOut for Option<T> {
    type Out = Option<T::Out>;

    #[inline]
    fn to_astra_out(
        self,
        _: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Option<T::Out>> {
        Ok(self.map(T::to_astra))
    }
}

impl<C: crate::world_api::Class> AstraOut for Option<crate::world_api::Handle<C>> {
    type Out = mlua::Value;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Value> {
        match self {
            Some(handle) => handle.to_astra_out(lua, ctx),
            None => Ok(mlua::Value::Nil),
        }
    }
}

impl AstraIn for Option<crate::world_api::Attributes> {
    type AstraIn = Option<mlua::Table>;

    fn from_astra_in(
        value: Option<mlua::Table>,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        let Some(table) = value else {
            return Ok(None);
        };
        let mut list = Vec::new();
        for pair in table.pairs::<String, mlua::Value>() {
            let (name, value) = pair?;
            let value = crate::scripting::instances::universal::variant_from_lua("value", value)?;
            list.push((name, value));
        }
        Ok(Some(crate::world_api::Attributes(list)))
    }
}

impl AstraIn for crate::reflection::Variant {
    type AstraIn = mlua::Value;

    fn from_astra_in(value: mlua::Value, _: &crate::scripting::context::Ctx) -> mlua::Result<Self> {
        crate::scripting::instances::universal::variant_from_lua("value", value)
    }
}

impl AstraOut for crate::reflection::Variant {
    type Out = mlua::Value;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Value> {
        crate::scripting::instances::universal::attribute_value(lua, ctx, &self)
    }
}

impl AstraOut for Option<crate::reflection::Variant> {
    type Out = mlua::Value;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Value> {
        match self {
            Some(value) => value.to_astra_out(lua, ctx),
            None => Ok(mlua::Value::Nil),
        }
    }
}

impl AstraOut for crate::world_api::Attributes {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let table = lua.create_table_with_capacity(0, self.0.len())?;
        for (name, value) in self.0 {
            table.set(name, value.to_astra_out(lua, ctx)?)?;
        }
        Ok(table)
    }
}

pub(crate) struct LuaOptionalPhysicalProperties(Option<crate::PhysicalProperties>);

impl mlua::FromLua for LuaOptionalPhysicalProperties {
    fn from_lua(value: mlua::Value, lua: &mlua::Lua) -> mlua::Result<Self> {
        match value {
            mlua::Value::Nil => Ok(Self(None)),
            value => Ok(Self(Some(
                super::identity::LuaPhysicalProperties::from_lua(value, lua)?.0,
            ))),
        }
    }
}

impl AstraValue for Option<crate::PhysicalProperties> {
    type Astra = LuaOptionalPhysicalProperties;
    type Out = Option<super::identity::LuaPhysicalProperties>;

    fn to_astra(self) -> Self::Out {
        self.map(super::identity::LuaPhysicalProperties)
    }

    fn from_astra(value: LuaOptionalPhysicalProperties) -> Self {
        value.0
    }
}

pub(crate) trait Readout {
    type Value: AstraValue;

    fn readout(self) -> Result<Self::Value, crate::world_api::WorldError>;
}

impl<T: AstraValue> Readout for T {
    type Value = T;

    #[inline]
    fn readout(self) -> Result<T, crate::world_api::WorldError> {
        Ok(self)
    }
}

impl<T: AstraValue> Readout for Result<T, crate::world_api::WorldError> {
    type Value = T;

    #[inline]
    fn readout(self) -> Result<T, crate::world_api::WorldError> {
        self
    }
}

impl AstraOut for crate::world_api::PlayerId {
    type Out = mlua::Value;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Value> {
        crate::scripting::host::runtime::loading::lua_player_value(lua, ctx, self.0)
    }
}

impl AstraOut for Option<crate::world_api::PlayerId> {
    type Out = mlua::Value;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Value> {
        match self {
            Some(player) => player.to_astra_out(lua, ctx),
            None => Ok(mlua::Value::Nil),
        }
    }
}

impl AstraOut for crate::world_api::Contact {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let table = lua.create_table_with_capacity(0, 5)?;
        table.raw_set("Collider", self.collider.to_astra_out(lua, ctx)?)?;
        table.raw_set("Other", self.other.to_astra_out(lua, ctx)?)?;
        table.raw_set("Position", super::spatial::LuaVec3(self.position))?;
        table.raw_set("Normal", super::spatial::LuaVec3(self.normal))?;
        table.raw_set("Impulse", self.impulse)?;
        Ok(table)
    }
}

impl AstraOut for Option<crate::world_api::WaterSample> {
    type Out = mlua::Value;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Value> {
        let Some(water) = self else {
            return Ok(mlua::Value::Nil);
        };
        let table = lua.create_table_with_capacity(0, 4)?;
        table.raw_set("Object", water.object.to_astra_out(lua, ctx)?)?;
        table.raw_set("Height", water.height)?;
        table.raw_set("Depth", water.depth)?;
        table.raw_set("Velocity", super::spatial::LuaVec3(water.velocity))?;
        Ok(mlua::Value::Table(table))
    }
}

impl AstraOut for Vec<crate::world_api::Contact> {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let list = lua.create_table_with_capacity(self.len(), 0)?;
        for contact in self {
            list.push(contact.to_astra_out(lua, ctx)?)?;
        }
        Ok(list)
    }
}

impl AstraOut for Option<crate::world_api::Contact> {
    type Out = mlua::Value;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Value> {
        match self {
            Some(contact) => contact.to_astra_out(lua, ctx).map(mlua::Value::Table),
            None => Ok(mlua::Value::Nil),
        }
    }
}

impl AstraOut for crate::world_api::PlayerMouse {
    type Out = mlua::Value;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Value> {
        lua.create_userdata(crate::scripting::mouse::LuaMouse::of(ctx, self.0.get()))
            .map(mlua::Value::UserData)
    }
}

impl AstraOut for Vec<crate::world_api::CollisionGroup> {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let list = lua.create_table_with_capacity(self.len(), 0)?;
        for group in self {
            let entry = lua.create_table_with_capacity(0, 2)?;
            entry.set("name", group.name)?;
            entry.set("id", i64::from(group.id))?;
            list.push(entry)?;
        }
        Ok(list)
    }
}

fn view_anchor_from(
    value: &mlua::Value,
    ctx: &crate::scripting::context::Ctx,
) -> mlua::Result<crate::world_api::ViewAnchor> {
    if let mlua::Value::Vector(vector) = value {
        return Ok(crate::world_api::ViewAnchor::Position(Vec3::new(
            vector.x(),
            vector.y(),
            vector.z(),
        )));
    }
    if let mlua::Value::UserData(data) = value
        && let Ok(vector) = data.borrow::<LuaVec3>()
    {
        return Ok(crate::world_api::ViewAnchor::Position(vector.0));
    }
    handle_from::<crate::world_api::Instance>(value, ctx)
        .map(crate::world_api::ViewAnchor::Instance)
        .map_err(|_| mlua::Error::runtime("expected a Vector3 or an Instance"))
}

impl AstraIn for crate::world_api::ViewAnchor {
    type AstraIn = mlua::Value;

    fn from_astra_in(
        value: mlua::Value,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        view_anchor_from(&value, ctx)
    }
}

impl AstraIn for Option<crate::world_api::ViewAnchor> {
    type AstraIn = mlua::Value;

    fn from_astra_in(
        value: mlua::Value,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        match value {
            mlua::Value::Nil => Ok(None),
            value => view_anchor_from(&value, ctx).map(Some),
        }
    }
}

impl AstraIn for Option<Vec<crate::world_api::PlayerId>> {
    type AstraIn = mlua::Value;

    fn from_astra_in(value: mlua::Value, _: &crate::scripting::context::Ctx) -> mlua::Result<Self> {
        match value {
            mlua::Value::Nil => Ok(None),
            mlua::Value::Table(table) => table
                .sequence_values::<mlua::Value>()
                .map(|value| player_from(&value?))
                .collect::<mlua::Result<Vec<_>>>()
                .map(Some),
            _ => Err(mlua::Error::runtime("expected a list of Players")),
        }
    }
}

impl AstraOut for Option<Vec<crate::world_api::PlayerId>> {
    type Out = mlua::Value;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Value> {
        let Some(players) = self else {
            return Ok(mlua::Value::Nil);
        };
        let list = lua.create_table_with_capacity(players.len(), 0)?;
        for player in players {
            list.push(player.to_astra_out(lua, ctx)?)?;
        }
        Ok(mlua::Value::Table(list))
    }
}

impl AstraOut for Vec<crate::world_api::PlayerId> {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let list = lua.create_table_with_capacity(self.len(), 0)?;
        for player in self {
            list.push(player.to_astra_out(lua, ctx)?)?;
        }
        Ok(list)
    }
}

impl AstraIn for crate::session::CoreActionRequest {
    type AstraIn = String;

    fn from_astra_in(action: String, _: &crate::scripting::context::Ctx) -> mlua::Result<Self> {
        use crate::session::CoreActionRequest;
        match action.as_str() {
            "LeaveGame" => Ok(CoreActionRequest::LeaveGame),
            "Rejoin" => Ok(CoreActionRequest::Rejoin),
            _ => Err(mlua::Error::runtime(
                "RequestCoreAction expects LeaveGame or Rejoin",
            )),
        }
    }
}

impl AstraIn for crate::session::CoreSettingValue {
    type AstraIn = mlua::Value;

    fn from_astra_in(value: mlua::Value, _: &crate::scripting::context::Ctx) -> mlua::Result<Self> {
        use crate::session::CoreSettingValue;
        match value {
            mlua::Value::Boolean(value) => Ok(CoreSettingValue::Bool(value)),
            mlua::Value::Integer(value) => Ok(CoreSettingValue::Number(value as f64)),
            mlua::Value::Number(value) if value.is_finite() => Ok(CoreSettingValue::Number(value)),
            mlua::Value::String(value) => Ok(CoreSettingValue::Text(value.to_str()?.to_owned())),
            _ => Err(mlua::Error::runtime(
                "SetCoreSetting expects a boolean, number or string",
            )),
        }
    }
}

pub(crate) struct LuaGradientStops(Vec<crate::gui::ColorStop>);

impl mlua::FromLua for LuaGradientStops {
    fn from_lua(value: mlua::Value, _: &mlua::Lua) -> mlua::Result<Self> {
        crate::scripting::gui_instances::fields_ui::stops_from_lua(&value).map(Self)
    }
}

impl AstraIn for crate::world_api::GradientStops {
    type AstraIn = LuaGradientStops;

    fn from_astra_in(
        value: LuaGradientStops,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        Ok(Self(value.0))
    }
}

impl AstraOut for crate::world_api::GradientStops {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        crate::scripting::gui_instances::fields_ui::stops_to_lua(lua, &self.0)
    }
}

impl AstraOut for Vec<asterune_geometry::CurvePoint> {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let list = lua.create_table_with_capacity(self.len(), 0)?;
        for point in self {
            let entry = lua.create_table()?;
            entry.raw_set("Position", LuaVec3(point.position))?;
            entry.raw_set("HandleIn", LuaVec3(point.handle_in))?;
            entry.raw_set("HandleOut", LuaVec3(point.handle_out))?;
            entry.raw_set("Roll", point.roll)?;
            entry.raw_set("Scale", point.scale)?;
            entry.raw_set("Data", point.data)?;
            list.push(entry)?;
        }
        Ok(list)
    }
}

impl AstraIn for Vec<asterune_geometry::CurvePoint> {
    type AstraIn = mlua::Table;

    fn from_astra_in(list: mlua::Table, _: &crate::scripting::context::Ctx) -> mlua::Result<Self> {
        let mut points = Vec::new();
        for entry in list.sequence_values::<mlua::Table>() {
            let entry = entry.map_err(|_| mlua::Error::runtime("each curve point is a table"))?;
            let position: LuaVec3 = entry
                .get("Position")
                .map_err(|_| mlua::Error::runtime("each curve point needs a Vector3 Position"))?;
            let vector = |key: &str| -> mlua::Result<glam::Vec3> {
                Ok(entry
                    .get::<Option<LuaVec3>>(key)?
                    .map_or(glam::Vec3::ZERO, |value| value.0))
            };
            points.push(asterune_geometry::CurvePoint {
                position: position.0,
                handle_in: vector("HandleIn")?,
                handle_out: vector("HandleOut")?,
                roll: entry.get::<Option<f32>>("Roll")?.unwrap_or(0.0),
                scale: entry.get::<Option<f32>>("Scale")?.unwrap_or(1.0),
                data: entry.get::<Option<f32>>("Data")?.unwrap_or(0.0),
            });
        }
        Ok(points)
    }
}

impl AstraOut for Vec<crate::world_api::RigJointInfo> {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let list = lua.create_table_with_capacity(self.len(), 0)?;
        for joint in self {
            let entry = lua.create_table()?;
            entry.raw_set("Key", joint.key)?;
            entry.raw_set(
                "Motor",
                crate::scripting::instances::tree::instance_value(lua, ctx, joint.motor.id())?,
            )?;
            list.push(entry)?;
        }
        Ok(list)
    }
}

impl AstraOut for crate::world_api::VrController {
    type Out = crate::scripting::services::vr_controller::LuaVrController;

    fn to_astra_out(
        self,
        _: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self::Out> {
        Ok(crate::scripting::services::vr_controller::LuaVrController::new(ctx, self.0))
    }
}

impl AstraOut for Vec<f32> {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        lua.create_sequence_from(self)
    }
}

impl AstraOut for Vec<crate::world_api::InputType> {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let table = lua.create_table_with_capacity(self.len(), 0)?;
        for item in self {
            table.push(item.to_astra_out(lua, ctx)?)?;
        }
        Ok(table)
    }
}

impl AstraOut for Vec<glam::Vec2> {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let table = lua.create_table_with_capacity(self.len(), 0)?;
        for point in self {
            table.push(super::dimensions::LuaVec2(point))?;
        }
        Ok(table)
    }
}
