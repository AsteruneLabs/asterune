use super::math::Transform;
use super::{Camera, Handle, WorldEdit, WorldError, WorldRead};
use crate::instance::{CameraComponent, CameraInterpolation, InstanceId, VIEW_DISTANCE_RANGE};
use crate::world::World;

#[derive(Clone, Copy)]
pub struct CameraRef<'w> {
    world: &'w World,
    camera: &'w CameraComponent,
    id: InstanceId,
}

fn not_a_camera(world: &World, id: InstanceId) -> WorldError {
    match world.node(id) {
        Some(node) => WorldError::WrongClass {
            expected: "Camera",
            found: node.class.name(),
            id,
        },
        None => WorldError::Gone {
            class: "Camera",
            id,
        },
    }
}

impl<'w> CameraRef<'w> {
    #[inline]
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.instances().component::<CameraComponent>(id) {
            Some(camera) => Ok(Self { world, camera, id }),
            None => Err(not_a_camera(world, id)),
        }
    }

    pub fn transform(&self) -> Transform {
        Transform {
            position: self.camera.position,
            rotation: self.camera.rotation,
        }
    }

    pub fn focus(&self) -> Transform {
        Transform {
            position: self.camera.focus_position,
            rotation: self.camera.focus_rotation,
        }
    }

    pub fn field_of_view(&self) -> f32 {
        self.camera.field_of_view
    }

    pub fn head_locked(&self) -> bool {
        self.camera.head_locked
    }

    pub fn view_distance(&self) -> f32 {
        self.camera.view_distance
    }
}

pub struct CameraMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> CameraMut<'w> {
    #[inline]
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    pub fn get(&self) -> Result<CameraRef<'_>, WorldError> {
        CameraRef::of(self.world, self.id)
    }

    #[inline]
    fn set<T: PartialEq>(
        &mut self,
        name: &'static str,
        value: T,
        field: impl FnOnce(&mut CameraComponent) -> &mut T,
    ) -> Result<(), WorldError> {
        let id = self.id;
        let Some(camera) = self
            .world
            .instances_mut()
            .component_mut::<CameraComponent>(id)
        else {
            return Err(not_a_camera(self.world, id));
        };
        let slot = field(camera);
        if *slot != value {
            *slot = value;
            self.world.instances_mut().notify_changed(id, name);
        }
        Ok(())
    }
}

#[asterune_macros::api(class = "Camera", family = "camera.view", read = CameraRef)]
impl CameraMut<'_> {
    /// Orbit center and look target.
    #[api(
        property = "Focus", get = focus, replicate, changed,
        reflect = property(
            "Focus",
            Variant::Transform(TransformValue {
                position: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
            }),
        )
    )]
    pub fn set_focus(&mut self, focus: Transform) -> Result<(), WorldError> {
        self.set("Focus", focus.position, |camera| &mut camera.focus_position)?;
        self.set("Focus", focus.rotation, |camera| &mut camera.focus_rotation)
    }

    /// Vertical field of view in degrees, from 1 to 120.
    #[api(
        property = "FieldOfView", get = field_of_view, replicate, changed,
        reflect = property("FieldOfView", Variant::Float(70.0))
    )]
    pub fn set_field_of_view(&mut self, degrees: f32) -> Result<(), WorldError> {
        self.set("FieldOfView", degrees.clamp(1.0, 120.0), |camera| {
            &mut camera.field_of_view
        })
    }

    /// Applies headset motion to the camera.
    #[api(
        property = "HeadLocked", get = head_locked, replicate, changed,
        reflect = property("HeadLocked", Variant::Bool(true))
    )]
    pub fn set_head_locked(&mut self, locked: bool) -> Result<(), WorldError> {
        self.set("HeadLocked", locked, |camera| &mut camera.head_locked)
    }

    /// Rendering distance in metres, clamped to the engine limits.
    #[api(
        property = "ViewDistance", get = view_distance, replicate, changed,
        reflect = property("ViewDistance", Variant::Float(f64::from(crate::instance::DEFAULT_VIEW_DISTANCE)))
    )]
    pub fn set_view_distance(&mut self, metres: f32) -> Result<(), WorldError> {
        if !metres.is_finite() {
            return Err(WorldError::Invalid {
                property: "ViewDistance",
                reason: "must be a finite number of metres".into(),
            });
        }
        let metres = metres.clamp(*VIEW_DISTANCE_RANGE.start(), *VIEW_DISTANCE_RANGE.end());
        self.set("ViewDistance", metres, |camera| &mut camera.view_distance)
    }
}

#[asterune_macros::api(class = "Camera", family = "camera.control", read = CameraRef)]
impl CameraMut<'_> {
    /// Moves the camera to `end` over `duration` seconds while aiming at `focus`.
    #[api(
        method = "Interpolate", args = "endPos, endFocus, duration", returns = "",
        parallel = "SerialOnly", reflect = method("Interpolate")
    )]
    pub fn interpolate(
        &mut self,
        end: Transform,
        focus: Transform,
        duration: f32,
    ) -> Result<(), WorldError> {
        self.edit(|camera| {
            camera.interpolation = Some(CameraInterpolation {
                start_position: camera.position,
                start_rotation: camera.rotation,
                start_focus_position: camera.focus_position,
                start_focus_rotation: camera.focus_rotation,
                end_position: end.position,
                end_rotation: end.rotation,
                end_focus_position: focus.position,
                end_focus_rotation: focus.rotation,
                elapsed: 0.0,
                duration: duration.max(0.0),
            });
        })
    }

    /// Emits a camera shake from the source's ImpulseSource. The optional force multiplier
    /// defaults to 1. ImpulseListeners must share a channel with the source. Server impulses reach
    /// only clients in its audience.
    #[api(
        method = "GenerateImpulse", args = "source, force", arg_types = "Object, number?", returns = "",
        parallel = "SerialOnly", reflect = method("GenerateImpulse")
    )]
    pub fn generate_impulse(
        &mut self,
        source: crate::world_api::Handle<crate::world_api::Object>,
        force: Option<f32>,
    ) -> Result<(), WorldError> {
        let source = super::handle::resolve(self.world, source)?;
        let force = force.unwrap_or(1.0);
        if !force.is_finite() {
            return Err(WorldError::Invalid {
                property: "force",
                reason: "must be finite".into(),
            });
        }
        if self.world.generate_impulse(source, force) {
            Ok(())
        } else {
            Err(WorldError::Refused {
                operation: "GenerateImpulse",
                reason: "the source has no ImpulseSource in the World".into(),
            })
        }
    }

    /// Stops interpolation at the current camera pose.
    #[api(
        method = "StopInterpolation", returns = "", parallel = "SerialOnly",
        reflect = method("StopInterpolation")
    )]
    pub fn stop_interpolation(&mut self) -> Result<(), WorldError> {
        self.edit(|camera| camera.interpolation = None)
    }

    /// A rig is eligible if its `CameraRig.Channels` overlaps this 32-bit mask. Each split-screen
    /// player has a separate mask.
    #[api(
        property = "ChannelMask", get = channel_mask, replicate, changed,
        reflect = property("ChannelMask", Variant::Int(i64::from(u32::MAX)))
    )]
    pub fn set_channel_mask(&mut self, mask: f64) -> Result<(), WorldError> {
        if !(0.0..=f64::from(u32::MAX)).contains(&mask) || mask.fract() != 0.0 {
            return Err(WorldError::Invalid {
                property: "ChannelMask",
                reason: "must be a whole number from 0 to 4294967295".into(),
            });
        }
        self.set("ChannelMask", mask as u32, |camera| {
            &mut camera.channel_mask
        })
    }

    /// Default transition duration in seconds for rigs without an explicit duration. Must be
    /// nonnegative.
    #[api(
        property = "DefaultBlendTime", get = default_blend_time, replicate, changed,
        reflect = property("DefaultBlendTime", Variant::Float(0.5))
    )]
    pub fn set_default_blend_time(&mut self, seconds: f32) -> Result<(), WorldError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(WorldError::Invalid {
                property: "DefaultBlendTime",
                reason: "must be a finite number of seconds, 0 or more".into(),
            });
        }
        self.set("DefaultBlendTime", seconds, |camera| {
            &mut camera.default_blend_time
        })
    }

    /// Transition style used by rigs that inherit the camera setting. The camera itself cannot
    /// select `Default`.
    #[api(
        property = "DefaultBlendStyle", get = default_blend_style, ty = "Enum.CameraBlendStyle", replicate, changed,
        reflect = property("DefaultBlendStyle", Variant::Enum(EnumValue { enum_name: "CameraBlendStyle", value: 2 }))
    )]
    pub fn set_default_blend_style(&mut self, style: CameraBlendStyle) -> Result<(), WorldError> {
        use super::EngineEnum;
        if style == CameraBlendStyle::Default {
            return Err(WorldError::Invalid {
                property: "DefaultBlendStyle",
                reason: "a camera's own style is Cut, EaseInOut or Linear".into(),
            });
        }
        self.set("DefaultBlendStyle", style.value() as u8, |camera| {
            &mut camera.default_blend_style
        })
    }

    /// Retained for compatibility. The camera ignores roll changes.
    #[api(method = "SetRoll", args = "rollAngle", returns = "", parallel = "SerialOnly", reflect = method("SetRoll"))]
    pub fn set_roll(&mut self, _rotation: f32) -> Result<(), WorldError> {
        CameraRef::of(self.world, self.id).map(|_| ())
    }
}

#[asterune_macros::api(class = "Camera", family = "camera.queries", read = CameraRef)]
impl CameraRef<'_> {
    /// Returns this frame's camera transform, including headset motion when `HeadLocked` is
    /// enabled.
    #[api(
        method = "GetRenderTransform", returns = "Transform", parallel = "ReadParallel",
        reflect = method("GetRenderTransform")
    )]
    pub fn render_transform(&self) -> Result<Transform, WorldError> {
        let vr = self.world.vr();
        let head = if vr.enabled && self.camera.head_locked {
            vr.frame.head
        } else {
            None
        };
        let (offset, rotation) = head.unwrap_or((glam::Vec3::ZERO, glam::Quat::IDENTITY));
        Ok(Transform {
            position: self.camera.position + self.camera.rotation * offset,
            rotation: (self.camera.rotation * rotation).normalize(),
        })
    }

    /// Always returns zero because the camera does not support roll.
    #[api(method = "GetRoll", returns = "number", parallel = "ReadParallel", reflect = method("GetRoll"))]
    pub fn roll(&self) -> Result<f32, WorldError> {
        Ok(0.0)
    }
}

impl CameraMut<'_> {
    fn edit(&mut self, change: impl FnOnce(&mut CameraComponent)) -> Result<(), WorldError> {
        let id = self.id;
        match self
            .world
            .instances_mut()
            .component_mut::<CameraComponent>(id)
        {
            Some(camera) => {
                change(camera);
                Ok(())
            }
            None => Err(not_a_camera(self.world, id)),
        }
    }
}

impl WorldRead<'_> {
    pub fn camera(&self, camera: Handle<Camera>) -> Result<CameraRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, camera)?;
        CameraRef::of(self.world, id)
    }
}

impl WorldEdit<'_> {
    pub fn camera(&self, camera: Handle<Camera>) -> Result<CameraRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, camera)?;
        CameraRef::of(self.world, id)
    }

    pub fn camera_mut(&mut self, camera: Handle<Camera>) -> Result<CameraMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, camera)?;
        CameraRef::of(self.world, id)?;
        Ok(CameraMut::unchecked(self.world, id))
    }
}

super::engine_enum::engine_enum! {
    CameraBlendStyle = "CameraBlendStyle", crate::enums::CAMERA_BLEND_STYLES {
        Default = 0,
        Cut = 1,
        EaseInOut = 2,
        Linear = 3,
    }
}

super::engine_enum::engine_enum! {
    CameraProjection = "CameraProjection", crate::instance::CAMERA_PROJECTIONS {
        Perspective = 0,
        Orthographic = 1,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectionMatrix(pub Vec<f32>);

impl CameraRef<'_> {
    pub fn projection_type(&self) -> CameraProjection {
        use super::EngineEnum;
        CameraProjection::from_value(u32::from(self.camera.projection_type))
            .unwrap_or(CameraProjection::Perspective)
    }
    pub fn channel_mask(&self) -> f64 {
        f64::from(self.camera.channel_mask)
    }
    pub fn default_blend_time(&self) -> f32 {
        self.camera.default_blend_time
    }
    pub fn default_blend_style(&self) -> CameraBlendStyle {
        use super::EngineEnum;
        CameraBlendStyle::from_value(u32::from(self.camera.default_blend_style))
            .unwrap_or(CameraBlendStyle::EaseInOut)
    }
    pub fn orthographic_size(&self) -> f32 {
        self.camera.orthographic_size
    }
    pub fn near_clip(&self) -> f32 {
        self.camera.near_clip
    }
    pub fn culling_mask(&self) -> f64 {
        f64::from(self.camera.culling_mask)
    }

    fn view(&self) -> Result<crate::world::CameraView, WorldError> {
        self.world
            .camera_view(self.id)
            .ok_or_else(|| not_a_camera(self.world, self.id))
    }

    fn inset(&self) -> (f32, f32) {
        self.world
            .data_model
            .get_service(crate::instance::ClassId::UI)
            .and_then(|id| self.world.node(id))
            .and_then(|node| match &node.component {
                crate::instance::InstanceComponent::UI(gui) => {
                    Some((gui.gui_inset[0], gui.gui_inset[1]))
                }
                _ => None,
            })
            .unwrap_or((0.0, 0.0))
    }
}

#[asterune_macros::api(class = "Camera", family = "camera.placement", read = CameraRef)]
impl CameraMut<'_> {
    /// Camera position and orientation in world space.
    #[api(
        property = "Transform", get = transform, replicate, changed,
        reflect = property("Transform", Variant::Transform(TransformValue { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] }))
    )]
    pub fn set_transform(&mut self, transform: Transform) -> Result<(), WorldError> {
        if !transform.position.is_finite() || !transform.rotation.is_finite() {
            return Err(WorldError::Invalid {
                property: "Transform",
                reason: "must be finite".into(),
            });
        }
        let id = self.id;
        let Some(camera) = self
            .world
            .instances_mut()
            .component_mut::<CameraComponent>(id)
        else {
            return Err(not_a_camera(self.world, id));
        };
        if (camera.position, camera.rotation) != (transform.position, transform.rotation) {
            camera.position = transform.position;
            camera.rotation = transform.rotation;
            self.world.instances_mut().notify_changed(id, "Transform");
        }
        Ok(())
    }
}

#[asterune_macros::api(class = "Camera", family = "camera.projection", read = CameraRef)]
impl CameraMut<'_> {
    /// Projection mode used to render the world.
    #[api(
        property = "ProjectionType", get = projection_type, ty = "Enum.CameraProjection", replicate, changed,
        reflect = property("ProjectionType", Variant::Enum(EnumValue { enum_name: "CameraProjection", value: 0 }))
    )]
    pub fn set_projection_type(&mut self, projection: CameraProjection) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.set("ProjectionType", projection.value() as u8, |camera| {
            &mut camera.projection_type
        })
    }

    /// Vertical span of the orthographic view in metres. Must be positive and at most 1,000,000.
    #[api(
        property = "OrthographicSize", get = orthographic_size, replicate, changed,
        reflect = property("OrthographicSize", Variant::Float(14.0))
    )]
    pub fn set_orthographic_size(&mut self, size: f32) -> Result<(), WorldError> {
        if !size.is_finite() || size <= 0.0 {
            return Err(WorldError::Invalid {
                property: "OrthographicSize",
                reason: "must be a finite number above 0".into(),
            });
        }
        self.set("OrthographicSize", size.min(1.0e6), |camera| {
            &mut camera.orthographic_size
        })
    }

    /// Distance to the near clipping plane in metres. Positive inputs are clamped to 0.001–1000.
    #[api(
        property = "NearClip", get = near_clip, replicate, changed,
        reflect = property("NearClip", Variant::Float(f64::from(crate::instance::DEFAULT_NEAR_CLIP)))
    )]
    pub fn set_near_clip(&mut self, near: f32) -> Result<(), WorldError> {
        if !near.is_finite() || near <= 0.0 {
            return Err(WorldError::Invalid {
                property: "NearClip",
                reason: "must be a finite number above 0".into(),
            });
        }
        self.set("NearClip", near.clamp(0.001, 1000.0), |camera| {
            &mut camera.near_clip
        })
    }

    /// A part is visible if its `BasePart.VisibilityMask` overlaps this 32-bit mask.
    #[api(
        property = "CullingMask", get = culling_mask, replicate, changed,
        reflect = property("CullingMask", Variant::Int(i64::from(u32::MAX)))
    )]
    pub fn set_culling_mask(&mut self, mask: f64) -> Result<(), WorldError> {
        if !(0.0..=f64::from(u32::MAX)).contains(&mask) || mask.fract() != 0.0 {
            return Err(WorldError::Invalid {
                property: "CullingMask",
                reason: "is a whole number of 32 bits".into(),
            });
        }
        self.set("CullingMask", mask as u32, |camera| {
            &mut camera.culling_mask
        })
    }

    /// Overrides the projection with 16 finite values in column-major order. Pass nil to restore
    /// the camera projection.
    #[api(
        method = "SetProjectionMatrix", arg_types = "{ number }?", returns = "",
        parallel = "SerialOnly", reflect = method("SetProjectionMatrix")
    )]
    pub fn set_projection_matrix(
        &mut self,
        matrix: Option<ProjectionMatrix>,
    ) -> Result<(), WorldError> {
        let matrix = match matrix {
            None => None,
            Some(ProjectionMatrix(values)) => {
                let matrix: [f32; 16] =
                    values
                        .as_slice()
                        .try_into()
                        .map_err(|_| WorldError::Invalid {
                            property: "matrix",
                            reason: "is 16 numbers, column by column".into(),
                        })?;
                if matrix.iter().any(|value| !value.is_finite()) {
                    return Err(WorldError::Invalid {
                        property: "matrix",
                        reason: "must be finite".into(),
                    });
                }
                Some(matrix)
            }
        };
        let id = self.id;
        let Some(camera) = self
            .world
            .instances_mut()
            .component_mut::<CameraComponent>(id)
        else {
            return Err(not_a_camera(self.world, id));
        };
        camera.custom_projection = matrix;
        self.world
            .instances_mut()
            .notify_changed(id, "SetProjectionMatrix");
        Ok(())
    }
}

#[asterune_macros::api(class = "Camera", family = "camera.projection_queries", read = CameraRef)]
impl CameraRef<'_> {
    /// Highest priority enabled rig on a matching channel. Without a matching rig, scripts control
    /// the camera.
    #[api(
        property = "LiveRig", read_only, ty = "Object?",
        reflect = property("LiveRig", Variant::Instance(None)).read_only()
    )]
    pub fn live_rig(&self) -> Option<Handle<super::Object>> {
        self.world
            .camera_live_rig(self.id)
            .map(|id| Handle::new(self.world.scene_id(), id))
    }

    /// Viewport dimensions in pixels.
    #[api(
        property = "ViewportSize", read_only,
        reflect = property("ViewportSize", Variant::Vector2([0.0; 2])).read_only()
    )]
    pub fn viewport_size(&self) -> glam::Vec2 {
        let ((width, height), _) = self.world.gui_viewport();
        glam::Vec2::new(width as f32, height as f32)
    }

    /// Returns the active projection matrix as 16 values in column-major order.
    #[api(
        method = "GetProjectionMatrix", returns = "{ number }", parallel = "ReadParallel",
        reflect = method("GetProjectionMatrix")
    )]
    pub fn get_projection_matrix(&self) -> Result<ProjectionMatrix, WorldError> {
        Ok(ProjectionMatrix(
            self.view()?.projection.to_cols_array().to_vec(),
        ))
    }

    /// Returns viewport coordinates in pixels, depth in metres and whether `worldPoint` is
    /// visible.
    #[api(
        method = "WorldToViewportPoint", args = "worldPoint", returns = "(Vector3, boolean)",
        parallel = "ReadParallel", reflect = method("WorldToViewportPoint")
    )]
    pub fn world_to_viewport_point(
        &self,
        point: glam::Vec3,
    ) -> Result<(glam::Vec3, bool), WorldError> {
        Ok(self.view()?.world_to_viewport(point))
    }

    /// Returns screen coordinates relative to the GUI inset and whether `worldPoint` is visible.
    #[api(
        method = "WorldToScreenPoint", args = "worldPoint", returns = "(Vector3, boolean)",
        parallel = "ReadParallel", reflect = method("WorldToScreenPoint")
    )]
    pub fn world_to_screen_point(
        &self,
        point: glam::Vec3,
    ) -> Result<(glam::Vec3, bool), WorldError> {
        let (mut at, visible) = self.view()?.world_to_viewport(point);
        let (left, top) = self.inset();
        at.x -= left;
        at.y -= top;
        Ok((at, visible))
    }

    /// Returns a ray through viewport pixel (`x`, `y`) starting `depth` metres from the camera.
    #[api(
        method = "ViewportPointToRay", returns = "Ray", parallel = "ReadParallel",
        reflect = method("ViewportPointToRay")
    )]
    pub fn viewport_point_to_ray(
        &self,
        x: f32,
        y: f32,
        depth: Option<f32>,
    ) -> Result<crate::world_api::Ray, WorldError> {
        let (origin, direction) = self.view()?.viewport_ray(x, y, depth.unwrap_or(0.0));
        Ok(super::Ray { origin, direction })
    }

    /// Returns a ray through screen pixel (`x`, `y`) relative to the GUI inset, starting `depth`
    /// metres from the camera.
    #[api(
        method = "ScreenPointToRay", returns = "Ray", parallel = "ReadParallel",
        reflect = method("ScreenPointToRay")
    )]
    pub fn screen_point_to_ray(
        &self,
        x: f32,
        y: f32,
        depth: Option<f32>,
    ) -> Result<crate::world_api::Ray, WorldError> {
        let (left, top) = self.inset();
        let (origin, direction) =
            self.view()?
                .viewport_ray(x + left, y + top, depth.unwrap_or(0.0));
        Ok(super::Ray { origin, direction })
    }
}

#[asterune_macros::api(class = "Camera", family = "camera.signals", read = CameraRef)]
impl CameraRef<'_> {
    /// Fires when the camera completes an `Interpolate` transition.
    #[api(event = "InterpolationFinished", reflect = event("InterpolationFinished"))]
    pub fn interpolation_finished(
        event: &(InstanceId, crate::world::instance_signals::InstanceSignal),
    ) -> Option<()> {
        (event.1 == crate::world::instance_signals::InstanceSignal::InterpolationFinished)
            .then_some(())
    }
}
