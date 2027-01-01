use asterune_platform::time::Duration;

use anyhow::{Context, Result, anyhow};
use glam::{Quat, Vec3};

pub use super::XrPose;
use super::vulkan::{self, XrGpu};

impl XrPose {
    pub(crate) fn from_xr(pose: openxr::Posef) -> Self {
        let o = pose.orientation;
        let p = pose.position;
        Self {
            position: Vec3::new(p.x, p.y, p.z),
            orientation: Quat::from_xyzw(o.x, o.y, o.z, o.w).normalize(),
        }
    }

    pub(crate) fn to_xr(self) -> openxr::Posef {
        openxr::Posef {
            orientation: openxr::Quaternionf {
                x: self.orientation.x,
                y: self.orientation.y,
                z: self.orientation.z,
                w: self.orientation.w,
            },
            position: openxr::Vector3f {
                x: self.position.x,
                y: self.position.y,
                z: self.position.z,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct XrEye {
    pub pose: XrPose,
    pub fov: openxr::Fovf,
}

#[derive(Clone, Copy, Debug)]
pub struct XrFrame {
    pub display_time: openxr::Time,
    pub period: Duration,
    pub should_render: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XrLifecycle {
    Running,
    Idle,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum XrSessionState {
    #[default]
    Idle,
    Ready,
    Visible,
    Focused,
    Stopping,
    Lost,
}

impl XrSessionState {
    pub fn wire(self) -> u8 {
        self as u8
    }
}

struct EyeChain {
    images: Vec<wgpu::Texture>,
    swapchain: openxr::Swapchain<openxr::Vulkan>,
    width: u32,
    height: u32,
    acquired: Option<usize>,
}

pub struct XrSession {
    eyes: Vec<EyeChain>,
    view_space: openxr::Space,
    space: openxr::Space,
    frame_stream: openxr::FrameStream<openxr::Vulkan>,
    frame_waiter: openxr::FrameWaiter,
    session: openxr::Session<openxr::Vulkan>,
    pub(crate) instance: openxr::Instance,
    pub(crate) system_name: String,
    space_type: openxr::ReferenceSpaceType,
    color_format: wgpu::TextureFormat,
    state: openxr::SessionState,
    running: bool,
    exit_requested: bool,
    frame: Option<XrFrame>,
    frame_begun: bool,
    user_present: Option<bool>,
    profiles_changed: bool,
    visibility_mask_dirty: bool,
    refresh_rate: Option<f32>,
    refresh_rates: Vec<f32>,
    play_area: Option<glam::Vec2>,
    play_area_change: Option<openxr::Time>,
    pub(crate) extensions: openxr::ExtensionSet,
}

pub(crate) struct XrStart {
    pub session: XrSession,
    pub gpu: XrGpu,
    pub eye_size: (u32, u32),
}

fn entry() -> Result<openxr::Entry> {
    let beside = std::env::current_exe().ok().and_then(|exe| {
        let dir = exe.parent()?;
        [
            "libopenxr_loader.so.1",
            "libopenxr_loader.so",
            "openxr_loader.dll",
        ]
        .iter()
        .map(|name| dir.join(name))
        .find(|path| asterune_platform::fs::exists(path))
    });
    unsafe {
        match beside {
            Some(path) => openxr::Entry::load_from(&path, &()),
            None => openxr::Entry::load(&()),
        }
    }
    .map_err(|error| {
        anyhow!(
            "no OpenXR loader found ({error}); install your distribution's OpenXR loader \
             (openxr-libs / libopenxr-loader1) or SteamVR"
        )
    })
}

impl XrSession {
    pub(crate) fn start(application_name: &str) -> Result<XrStart> {
        let entry = entry()?;
        let available = entry
            .enumerate_extensions()
            .context("the OpenXR runtime did not list its extensions")?;
        if !available.khr_vulkan_enable2 {
            return Err(anyhow!(
                "the active OpenXR runtime has no Vulkan support (XR_KHR_vulkan_enable2)"
            ));
        }
        let mut wanted = openxr::ExtensionSet::default();
        wanted.khr_vulkan_enable2 = true;
        wanted.ext_hand_tracking = available.ext_hand_tracking;
        wanted.ext_user_presence = available.ext_user_presence;
        wanted.ext_local_floor = available.ext_local_floor;
        wanted.fb_display_refresh_rate = available.fb_display_refresh_rate;
        wanted.khr_visibility_mask = available.khr_visibility_mask;
        wanted.ext_palm_pose = available.ext_palm_pose;
        wanted.ext_hand_interaction = available.ext_hand_interaction;
        wanted.ext_hp_mixed_reality_controller = available.ext_hp_mixed_reality_controller;
        wanted.htc_vive_cosmos_controller_interaction =
            available.htc_vive_cosmos_controller_interaction;
        wanted.htc_vive_focus3_controller_interaction =
            available.htc_vive_focus3_controller_interaction;
        wanted.ext_dpad_binding = available.ext_dpad_binding;
        wanted.valve_analog_threshold = available.valve_analog_threshold;
        let mut name = application_name.to_owned();
        let mut end = name.len().min(openxr::sys::MAX_APPLICATION_NAME_SIZE - 1);
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name.truncate(end);
        let instance = entry
            .create_instance(
                &openxr::ApplicationInfo {
                    application_name: &name,
                    application_version: 1,
                    engine_name: "Asterune",
                    engine_version: 1,
                    api_version: openxr::Version::new(1, 0, 0),
                },
                &wanted,
                &[],
                &(),
            )
            .context("the OpenXR runtime refused to start")?;
        let properties = instance.properties()?;
        let runtime_name = format!("{} {}", properties.runtime_name, properties.runtime_version);
        let system = instance
            .system(openxr::FormFactor::HEAD_MOUNTED_DISPLAY)
            .map_err(|error| match error {
                openxr::sys::Result::ERROR_FORM_FACTOR_UNAVAILABLE => {
                    anyhow!("no headset is connected (is it plugged in and awake? {runtime_name})")
                }
                other => anyhow!("{runtime_name} found no headset: {other}"),
            })?;
        let system_properties = instance.system_properties(system)?;
        let views = instance.enumerate_view_configuration_views(
            system,
            openxr::ViewConfigurationType::PRIMARY_STEREO,
        )?;
        let eye_size = views
            .first()
            .map(|view| {
                (
                    view.recommended_image_rect_width,
                    view.recommended_image_rect_height,
                )
            })
            .ok_or_else(|| anyhow!("the headset has no stereo views"))?;
        tracing::info!(
            "VR runtime {runtime_name}, headset \"{}\", recommended {}x{} per eye",
            system_properties.system_name,
            eye_size.0,
            eye_size.1
        );

        let gpu = vulkan::create(&instance, system)?;
        let (session, frame_waiter, frame_stream) =
            unsafe { instance.create_session::<openxr::Vulkan>(system, &gpu.session_info) }
                .context("the VR runtime would not open a session on this GPU")?;

        let spaces = session.enumerate_reference_spaces()?;
        let space_type = [
            openxr::ReferenceSpaceType::STAGE,
            openxr::ReferenceSpaceType::LOCAL_FLOOR_EXT,
            openxr::ReferenceSpaceType::LOCAL,
        ]
        .into_iter()
        .find(|kind| spaces.contains(kind))
        .unwrap_or(openxr::ReferenceSpaceType::LOCAL);
        let space = session.create_reference_space(space_type, openxr::Posef::IDENTITY)?;
        let view_space = session
            .create_reference_space(openxr::ReferenceSpaceType::VIEW, openxr::Posef::IDENTITY)?;

        let formats = session.enumerate_swapchain_formats()?;
        let color_format = [
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Bgra8UnormSrgb,
        ]
        .into_iter()
        .find(|format| {
            vulkan::vk_format(*format).is_some_and(|vk| formats.contains(&(vk.as_raw() as u32)))
        })
        .ok_or_else(|| anyhow!("the VR runtime offers no sRGB 8-bit swapchain format"))?;

        let refresh_rate = wanted
            .fb_display_refresh_rate
            .then(|| session.get_display_refresh_rate().ok())
            .flatten();
        let refresh_rates = if wanted.fb_display_refresh_rate {
            session
                .enumerate_display_refresh_rates()
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let play_area = session
            .reference_space_bounds_rect(openxr::ReferenceSpaceType::STAGE)
            .ok()
            .flatten()
            .map(|size| glam::Vec2::new(size.width, size.height));
        Ok(XrStart {
            gpu,
            eye_size,
            session: Self {
                eyes: Vec::new(),
                view_space,
                space,
                frame_stream,
                frame_waiter,
                session,
                instance,
                system_name: system_properties.system_name,
                space_type,
                color_format,
                state: openxr::SessionState::UNKNOWN,
                running: false,
                exit_requested: false,
                frame: None,
                frame_begun: false,
                user_present: None,
                profiles_changed: true,
                visibility_mask_dirty: true,
                refresh_rate,
                refresh_rates,
                play_area,
                play_area_change: None,
                extensions: wanted,
            },
        })
    }

    pub(crate) fn take_visibility_masks(&mut self) -> Option<[openxr::VisibilityMask; 2]> {
        if !self.running
            || !self.extensions.khr_visibility_mask
            || !std::mem::replace(&mut self.visibility_mask_dirty, false)
        {
            return None;
        }
        let get = |eye| {
            self.session.get_visibility_mask_khr(
                openxr::ViewConfigurationType::PRIMARY_STEREO,
                eye,
                openxr::VisibilityMaskTypeKHR::HIDDEN_TRIANGLE_MESH,
            )
        };
        match (get(0), get(1)) {
            (Ok(left), Ok(right)) => Some([left, right]),
            (left, right) => {
                tracing::warn!(
                    "VR visibility masks unavailable: {:?}, {:?}",
                    left.err(),
                    right.err()
                );
                None
            }
        }
    }

    pub fn color_format(&self) -> wgpu::TextureFormat {
        self.color_format
    }

    pub fn floor_level(&self) -> bool {
        self.space_type != openxr::ReferenceSpaceType::LOCAL
    }

    pub fn session(&self) -> &openxr::Session<openxr::Vulkan> {
        &self.session
    }

    pub fn space(&self) -> &openxr::Space {
        &self.space
    }

    pub fn user_present(&self) -> Option<bool> {
        self.user_present
    }

    pub fn take_profiles_changed(&mut self) -> bool {
        std::mem::replace(&mut self.profiles_changed, false)
    }

    pub(crate) fn create_eye_chains(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> Result<()> {
        self.eyes.clear();
        for eye in 0..2 {
            let (swapchain, images) = self.create_chain(
                device,
                width,
                height,
                if eye == 0 {
                    "xr_eye_left"
                } else {
                    "xr_eye_right"
                },
            )?;
            self.eyes.push(EyeChain {
                swapchain,
                images,
                width,
                height,
                acquired: None,
            });
        }
        Ok(())
    }

    fn create_chain(
        &self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        label: &'static str,
    ) -> Result<(openxr::Swapchain<openxr::Vulkan>, Vec<wgpu::Texture>)> {
        let vk_format = vulkan::vk_format(self.color_format).expect("chosen from known formats");
        let swapchain = self
            .session
            .create_swapchain(&openxr::SwapchainCreateInfo {
                create_flags: openxr::SwapchainCreateFlags::EMPTY,
                usage_flags: openxr::SwapchainUsageFlags::COLOR_ATTACHMENT
                    | openxr::SwapchainUsageFlags::SAMPLED
                    | openxr::SwapchainUsageFlags::TRANSFER_SRC
                    | openxr::SwapchainUsageFlags::TRANSFER_DST
                    | openxr::SwapchainUsageFlags::MUTABLE_FORMAT,
                format: vk_format.as_raw() as u32,
                sample_count: 1,
                width,
                height,
                face_count: 1,
                array_size: 1,
                mip_count: 1,
            })
            .with_context(|| {
                format!("the VR runtime could not make a {width}x{height} swapchain")
            })?;
        let view_formats = [self.color_format.remove_srgb_suffix()];
        let images = swapchain
            .enumerate_images()?
            .into_iter()
            .map(|image| {
                vulkan::wrap_image(
                    device,
                    image,
                    width,
                    height,
                    self.color_format,
                    &view_formats,
                    wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::COPY_DST,
                    label,
                )
            })
            .collect();
        Ok((swapchain, images))
    }

    pub fn eye_size(&self) -> Option<(u32, u32)> {
        self.eyes.first().map(|eye| (eye.width, eye.height))
    }

    pub fn state(&self) -> XrSessionState {
        match self.state {
            openxr::SessionState::READY => XrSessionState::Ready,
            openxr::SessionState::SYNCHRONIZED | openxr::SessionState::VISIBLE => {
                XrSessionState::Visible
            }
            openxr::SessionState::FOCUSED => XrSessionState::Focused,
            openxr::SessionState::STOPPING | openxr::SessionState::EXITING => {
                XrSessionState::Stopping
            }
            openxr::SessionState::LOSS_PENDING => XrSessionState::Lost,
            _ => XrSessionState::Idle,
        }
    }

    pub fn poll(&mut self) -> Result<XrLifecycle> {
        let mut buffer = openxr::EventDataBuffer::new();
        while let Some(event) = self.instance.poll_event(&mut buffer)? {
            use openxr::Event;
            match event {
                Event::SessionStateChanged(change) => {
                    self.state = change.state();
                    tracing::info!("VR session state: {:?}", change.state());
                    match change.state() {
                        openxr::SessionState::READY => {
                            self.session
                                .begin(openxr::ViewConfigurationType::PRIMARY_STEREO)
                                .context("the VR session would not begin")?;
                            self.running = true;
                            self.refresh_play_area();
                            self.visibility_mask_dirty = true;
                        }
                        openxr::SessionState::STOPPING => {
                            self.session.end()?;
                            self.running = false;
                        }
                        openxr::SessionState::EXITING | openxr::SessionState::LOSS_PENDING => {
                            self.running = false;
                            self.exit_requested = true;
                        }
                        _ => {}
                    }
                }
                Event::InstanceLossPending(_) => {
                    self.running = false;
                    self.exit_requested = true;
                }
                Event::UserPresenceChangedEXT(change) => {
                    self.user_present = Some(change.is_user_present());
                    tracing::info!(
                        "VR user {}",
                        if change.is_user_present() {
                            "present"
                        } else {
                            "absent"
                        }
                    );
                }
                Event::DisplayRefreshRateChangedFB(change) => {
                    self.refresh_rate = Some(change.to_display_refresh_rate());
                }
                Event::ReferenceSpaceChangePending(change) => {
                    self.play_area_change = Some(change.change_time());
                }
                Event::VisibilityMaskChangedKHR(_) => {
                    self.visibility_mask_dirty = true;
                }
                Event::InteractionProfileChanged(_) => {
                    self.profiles_changed = true;
                }
                _ => {}
            }
        }
        Ok(if self.exit_requested {
            XrLifecycle::Exit
        } else if self.running {
            XrLifecycle::Running
        } else {
            XrLifecycle::Idle
        })
    }

    pub fn request_exit(&mut self) {
        if self.running {
            let _ = self.session.request_exit();
        } else {
            self.exit_requested = true;
        }
    }

    pub fn wait_frame(&mut self) -> Result<XrFrame> {
        let state = self.frame_waiter.wait().context("xrWaitFrame failed")?;

        let frame = XrFrame {
            display_time: state.predicted_display_time,
            period: Duration::from_nanos(state.predicted_display_period.as_nanos().max(0) as u64),
            should_render: state.should_render,
        };
        if self
            .play_area_change
            .is_some_and(|time| frame.display_time.as_nanos() >= time.as_nanos())
        {
            self.refresh_play_area();
            self.play_area_change = None;
        }
        self.frame = Some(frame);
        Ok(frame)
    }

    pub fn locate_eyes(&self, time: openxr::Time) -> Result<Option<[XrEye; 2]>> {
        let (flags, views) = self.session.locate_views(
            openxr::ViewConfigurationType::PRIMARY_STEREO,
            time,
            &self.space,
        )?;
        if !flags.contains(
            openxr::ViewStateFlags::ORIENTATION_VALID | openxr::ViewStateFlags::POSITION_VALID,
        ) || views.len() < 2
        {
            return Ok(None);
        }
        Ok(Some([
            XrEye {
                pose: XrPose::from_xr(views[0].pose),
                fov: views[0].fov,
            },
            XrEye {
                pose: XrPose::from_xr(views[1].pose),
                fov: views[1].fov,
            },
        ]))
    }

    pub fn locate_head(&self, time: openxr::Time) -> Result<Option<(XrPose, Vec3, Vec3)>> {
        let (location, velocity) = self.view_space.relate(&self.space, time)?;
        if !location.location_flags.contains(
            openxr::SpaceLocationFlags::ORIENTATION_VALID
                | openxr::SpaceLocationFlags::POSITION_VALID,
        ) {
            return Ok(None);
        }
        let linear = if velocity
            .velocity_flags
            .contains(openxr::SpaceVelocityFlags::LINEAR_VALID)
        {
            let v = velocity.linear_velocity;
            Vec3::new(v.x, v.y, v.z)
        } else {
            Vec3::ZERO
        };
        let angular = if velocity
            .velocity_flags
            .contains(openxr::SpaceVelocityFlags::ANGULAR_VALID)
        {
            let v = velocity.angular_velocity;
            Vec3::new(v.x, v.y, v.z)
        } else {
            Vec3::ZERO
        };
        Ok(Some((XrPose::from_xr(location.pose), linear, angular)))
    }

    pub fn play_area(&self) -> Option<glam::Vec2> {
        self.play_area
    }

    pub(crate) fn forget_eye_images(&mut self) {
        for eye in &mut self.eyes {
            eye.images.clear();
        }
    }

    pub fn eye_target(&mut self, index: usize) -> Result<wgpu::Texture> {
        let eye = self
            .eyes
            .get_mut(index)
            .ok_or_else(|| anyhow!("no eye {index}"))?;
        let image = eye.swapchain.acquire_image()? as usize;
        eye.swapchain.wait_image(openxr::Duration::INFINITE)?;
        eye.acquired = Some(image);
        Ok(eye.images[image].clone())
    }

    pub fn release_eye(&mut self, index: usize) -> Result<()> {
        if let Some(eye) = self.eyes.get_mut(index)
            && eye.acquired.take().is_some()
        {
            eye.swapchain.release_image()?;
        }
        Ok(())
    }

    pub(crate) fn begin_render_frame(&mut self) -> Result<()> {
        if self.frame.is_some() && !self.frame_begun {
            self.frame_stream.begin().context("xrBeginFrame failed")?;
            self.frame_begun = true;
        }
        Ok(())
    }

    pub fn end_frame(&mut self, eyes: Option<&[XrEye; 2]>) -> Result<()> {
        self.begin_render_frame()?;
        self.frame_begun = false;
        let Some(frame) = self.frame.take() else {
            return Ok(());
        };
        let blend = openxr::EnvironmentBlendMode::OPAQUE;
        let Some(eyes) = eyes.filter(|_| frame.should_render && self.eyes.len() == 2) else {
            return self
                .frame_stream
                .end(frame.display_time, blend, &[])
                .context("xrEndFrame failed");
        };
        let views = std::array::from_fn::<_, 2, _>(|index| {
            let eye = &eyes[index];
            let chain = &self.eyes[index];
            openxr::CompositionLayerProjectionView::new()
                .pose(eye.pose.to_xr())
                .fov(eye.fov)
                .sub_image(
                    openxr::SwapchainSubImage::new()
                        .swapchain(&chain.swapchain)
                        .image_array_index(0)
                        .image_rect(openxr::Rect2Di {
                            offset: openxr::Offset2Di { x: 0, y: 0 },
                            extent: openxr::Extent2Di {
                                width: chain.width as i32,
                                height: chain.height as i32,
                            },
                        }),
                )
        });
        let projection = openxr::CompositionLayerProjection::new()
            .space(&self.space)
            .views(&views);
        self.frame_stream
            .end(frame.display_time, blend, &[&projection])
            .context("xrEndFrame failed")
    }

    fn refresh_play_area(&mut self) {
        self.play_area = self
            .session
            .reference_space_bounds_rect(openxr::ReferenceSpaceType::STAGE)
            .ok()
            .flatten()
            .map(|size| glam::Vec2::new(size.width, size.height));
    }

    pub fn refresh_rate(&self) -> Option<f32> {
        self.refresh_rate
    }

    pub fn refresh_rates(&self) -> Vec<f32> {
        self.refresh_rates.clone()
    }

    pub fn set_refresh_rate(&self, rate: f32) -> Result<()> {
        if !self.extensions.fb_display_refresh_rate {
            return Err(anyhow!("this headset's refresh rate cannot be changed"));
        }
        self.session.request_display_refresh_rate(rate)?;
        Ok(())
    }
}
