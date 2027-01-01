use crate::render::depth::DEPTH_FORMAT;
use crate::render::multisample::{
    sample_count, scene_multisampled, world_resolved, world_sample_count,
};
#[cfg(feature = "render-reflections")]
use crate::render::post::screen_space::SCREEN_REFLECTION_FORMAT;
use crate::render::post::screen_space::SCREEN_SURFACE_FORMAT;
use crate::render::post::temporal::MOTION_FORMAT;
use crate::render::post::tonemap::HDR_FORMAT;

pub(crate) struct FrameTargets {
    pub(crate) msaa_view: wgpu::TextureView,
    pub(crate) scene_view: wgpu::TextureView,
    pub(crate) depth_view: wgpu::TextureView,
    pub(crate) world_depth_view: wgpu::TextureView,
    pub(crate) world: Option<WorldTargets>,
    pub(crate) viewmodel_depth_view: wgpu::TextureView,
    pub(crate) surface_view: wgpu::TextureView,
    #[cfg(feature = "render-reflections")]
    pub(crate) reflection_view: wgpu::TextureView,
    pub(crate) hdr_texture: wgpu::Texture,
    pub(crate) hdr_view: wgpu::TextureView,
}

pub(crate) struct WorldTargets {
    pub(crate) surface: wgpu::TextureView,
    pub(crate) motion: wgpu::TextureView,
    #[cfg(feature = "render-reflections")]
    pub(crate) reflection: wgpu::TextureView,
}

pub(crate) fn create_frame_targets(
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) -> FrameTargets {
    let size = wgpu::Extent3d {
        width: config.width,
        height: config.height,
        depth_or_array_layers: 1,
    };
    let hdr = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hdr_scene"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: HDR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let depth_texture = |label, samples| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    };
    let world_depth = depth_texture("world_depth", world_sample_count());
    let depth = if world_resolved() {
        depth_texture("depth", 1)
    } else {
        world_depth.clone()
    };
    let viewmodel_depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("viewmodel_depth"),
        size,
        mip_level_count: 1,
        sample_count: sample_count(),
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let traced_size = if scene_multisampled() {
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        }
    } else {
        size
    };
    let traced_target = |label, format| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: traced_size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default())
    };
    let hdr_view = hdr.create_view(&Default::default());
    let world_target = |label, format| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: world_sample_count(),
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default())
    };
    let msaa_view = if world_sample_count() > 1 {
        world_target("msaa_color", HDR_FORMAT)
    } else {
        hdr_view.clone()
    };
    let world = world_resolved().then(|| WorldTargets {
        surface: world_target("world_surface", SCREEN_SURFACE_FORMAT),
        motion: world_target("world_motion", MOTION_FORMAT),
        #[cfg(feature = "render-reflections")]
        reflection: world_target("world_reflection", SCREEN_REFLECTION_FORMAT),
    });
    FrameTargets {
        scene_view: if scene_multisampled() {
            msaa_view.clone()
        } else {
            hdr_view.clone()
        },
        msaa_view,
        world,
        world_depth_view: world_depth.create_view(&Default::default()),
        depth_view: depth.create_view(&Default::default()),
        viewmodel_depth_view: viewmodel_depth.create_view(&Default::default()),
        surface_view: traced_target("screen_surface", SCREEN_SURFACE_FORMAT),
        #[cfg(feature = "render-reflections")]
        reflection_view: traced_target("screen_reflection", SCREEN_REFLECTION_FORMAT),
        hdr_view,
        hdr_texture: hdr,
    }
}
