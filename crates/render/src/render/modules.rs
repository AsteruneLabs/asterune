use super::world_variants::off;

pub(crate) const ABSENT_OFF: u32 = {
    let mut bits = 0;
    if !cfg!(feature = "render-gi") {
        bits |= off::DYNAMIC_GI;
    }
    bits
};

#[cfg(feature = "render-water")]
pub(crate) struct WaterParts {
    pub(crate) water: super::terrain::water::Water,
    pub(crate) caustics: super::terrain::caustics::Caustics,
}

#[cfg(not(feature = "render-water"))]
pub(crate) struct WaterParts;

impl WaterParts {
    #[cfg_attr(not(feature = "render-water"), allow(unused_variables))]
    pub(crate) fn new(
        device: &wgpu::Device,
        camera_layout: &wgpu::BindGroupLayout,
        model_layout: &wgpu::BindGroupLayout,
        depth: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        #[cfg(feature = "render-water")]
        {
            Self {
                water: super::terrain::water::Water::new(
                    device,
                    camera_layout,
                    model_layout,
                    super::post::tonemap::HDR_FORMAT,
                    depth,
                    width,
                    height,
                ),
                caustics: super::terrain::caustics::Caustics::new(device),
            }
        }
        #[cfg(not(feature = "render-water"))]
        Self
    }
}

#[cfg(feature = "render-post")]
pub(crate) struct PostParts {
    pub(crate) dof: super::post::dof::DepthOfField,
    pub(crate) bloom: super::post::bloom::Bloom,
    pub(crate) motion_blur: super::post::motion_blur::MotionBlur,
    pub(crate) sun_rays: super::post::sun_rays::SunRays,
    pub(crate) lens_flare: super::post::lens_flare::LensFlare,
    pub(crate) fog_diffusion: super::post::fog_diffusion::FogDiffusion,
}

#[cfg(not(feature = "render-post"))]
pub(crate) struct PostParts;

impl PostParts {
    #[cfg_attr(not(feature = "render-post"), allow(unused_variables))]
    pub(crate) fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        #[cfg(feature = "render-post")]
        {
            Self {
                dof: super::post::dof::DepthOfField::new(device),
                bloom: super::post::bloom::Bloom::new(device, width, height),
                motion_blur: super::post::motion_blur::MotionBlur::new(device, width, height),
                sun_rays: super::post::sun_rays::SunRays::new(device, width, height),
                lens_flare: super::post::lens_flare::LensFlare::new(device, width, height),
                fog_diffusion: super::post::fog_diffusion::FogDiffusion::new(device, width, height),
            }
        }
        #[cfg(not(feature = "render-post"))]
        Self
    }
}

#[cfg(feature = "render-shadows")]
pub(crate) struct ShadowParts {
    pub(crate) sun: super::lighting::shadow::SunShadows,
    pub(crate) point: super::lighting::shadow::LocalShadows,
    pub(crate) projected: super::lighting::shadow::LocalShadows,
    pub(crate) array_view: wgpu::TextureView,
    pub(crate) compare_sampler: wgpu::Sampler,
    pub(crate) point_sampler: wgpu::Sampler,
}

#[cfg(feature = "render-shadows")]
pub(crate) type ShadowCameraLayout = wgpu::BindGroupLayout;
#[cfg(not(feature = "render-shadows"))]
pub(crate) type ShadowCameraLayout = ();

#[cfg(feature = "render-shadows")]
impl ShadowParts {
    pub(crate) fn new(device: &wgpu::Device, shadow_camera_bgl: &wgpu::BindGroupLayout) -> Self {
        use std::cell::{Cell, RefCell};

        use glam::Mat4;

        use super::constants::SHADOW_CASCADES;
        use super::geometry::dynamic_instances::DynamicInstances;
        use super::lighting::shadow::{
            LocalShadowKind, LocalShadows, ShadowQuality, SunShadows, create_shadow_targets,
        };
        use super::{bind, buffers};

        let cascade_bufs: Vec<wgpu::Buffer> = (0..SHADOW_CASCADES)
            .map(|cascade| {
                buffers::uniform(
                    device,
                    &format!("shadow_cascade_uniform_{cascade}"),
                    std::mem::size_of::<[[f32; 4]; 4]>() as u64,
                )
            })
            .collect();
        let cascade_bgs: Vec<wgpu::BindGroup> = cascade_bufs
            .iter()
            .map(|buffer| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("shadow_cascade_bg"),
                    layout: shadow_camera_bgl,
                    entries: &[bind::buffer(0, buffer)],
                })
            })
            .collect();
        let shadow_quality = ShadowQuality::from_environment();
        let shadow_compare_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sun_shadow_compare_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::Less),
            ..Default::default()
        });
        let shadow_point_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sun_shadow_point_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let shadow_targets = create_shadow_targets(device, shadow_quality.resolution());
        let point_shadows = LocalShadows::new(device, LocalShadowKind::Point, shadow_camera_bgl);
        let projected_shadows =
            LocalShadows::new(device, LocalShadowKind::Projected, shadow_camera_bgl);
        let sun = SunShadows {
            quality: shadow_quality,
            texture: shadow_targets.texture,
            target_views: shadow_targets.cascade_target_views,
            cameras: cascade_bufs,
            camera_bgs: cascade_bgs,
            matrices: Cell::new([Mat4::IDENTITY; SHADOW_CASCADES]),
            cache: RefCell::new(Default::default()),
            cells: RefCell::new(Default::default()),
            bundles: RefCell::new((0..SHADOW_CASCADES).map(|_| Vec::new()).collect()),
            instances: RefCell::new(
                (0..=SHADOW_CASCADES)
                    .map(|_| DynamicInstances::new(true))
                    .collect(),
            ),
            multi: RefCell::new(
                (0..SHADOW_CASCADES)
                    .map(|_| crate::render::geometry::multi_draw::MultiDrawMeshes::new(true))
                    .collect(),
            ),
            clusters: RefCell::new(Default::default()),
            casters: RefCell::new(Default::default()),
        };
        Self {
            sun,
            point: point_shadows,
            projected: projected_shadows,
            array_view: shadow_targets.array_view,
            compare_sampler: shadow_compare_sampler,
            point_sampler: shadow_point_sampler,
        }
    }
}
