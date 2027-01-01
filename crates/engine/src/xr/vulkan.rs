use std::ffi::{CStr, c_void};

use anyhow::{Context, Result, anyhow, bail};
use ash::vk::{self, Handle};

use crate::render;

pub(crate) struct XrGpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub session_info: openxr::vulkan::SessionCreateInfo,
}

fn api_version(entry: &ash::Entry, requirements: &openxr::vulkan::Requirements) -> Result<u32> {
    let loader = unsafe { entry.try_enumerate_instance_version() }
        .ok()
        .flatten()
        .unwrap_or(vk::API_VERSION_1_0);
    let runtime_max = requirements.max_api_version_supported;
    let runtime_max = vk::make_api_version(
        0,
        u32::from(runtime_max.major()),
        u32::from(runtime_max.minor()),
        0,
    );
    let chosen = loader.min(runtime_max).min(vk::API_VERSION_1_3);
    let runtime_min = requirements.min_api_version_supported;
    let runtime_min = vk::make_api_version(
        0,
        u32::from(runtime_min.major()),
        u32::from(runtime_min.minor()),
        0,
    );
    if chosen < vk::API_VERSION_1_1 || chosen < runtime_min {
        bail!(
            "the VR runtime and the Vulkan loader share no usable Vulkan version \
             (loader {}.{}, runtime {}..{})",
            vk::api_version_major(loader),
            vk::api_version_minor(loader),
            requirements.min_api_version_supported,
            requirements.max_api_version_supported
        );
    }
    Ok(chosen)
}

pub(crate) fn create(xr: &openxr::Instance, system: openxr::SystemId) -> Result<XrGpu> {
    let requirements = xr
        .graphics_requirements::<openxr::Vulkan>(system)
        .context("the VR runtime did not say which Vulkan it needs")?;
    let entry = unsafe { ash::Entry::load() }.context("no Vulkan loader on this machine")?;
    let version = api_version(&entry, &requirements)?;
    let flags = wgpu::InstanceFlags::from_build_config().with_env();
    let extensions = wgpu_hal::vulkan::Instance::desired_extensions(&entry, version, flags)
        .map_err(|error| anyhow!("Vulkan instance extensions: {error}"))?;
    let extension_names: Vec<*const i8> = extensions.iter().map(|name| name.as_ptr()).collect();

    let app_name = c"Asterune";
    let app_info = vk::ApplicationInfo::default()
        .application_name(app_name)
        .application_version(1)
        .engine_name(app_name)
        .engine_version(1)
        .api_version(version);
    let instance_info = vk::InstanceCreateInfo::default()
        .application_info(&app_info)
        .enabled_extension_names(&extension_names);
    let get_instance_proc_addr = entry.static_fn().get_instance_proc_addr;
    let raw_instance = unsafe {
        xr.create_vulkan_instance(
            system,
            std::mem::transmute::<
                vk::PFN_vkGetInstanceProcAddr,
                openxr::sys::platform::VkGetInstanceProcAddr,
            >(get_instance_proc_addr),
            std::ptr::from_ref(&instance_info).cast(),
        )
    }
    .context("the VR runtime could not create a Vulkan instance")?
    .map_err(|code| anyhow!("vkCreateInstance through the VR runtime failed ({code})"))?;
    let raw_instance = vk::Instance::from_raw(raw_instance as u64);
    let ash_instance = unsafe { ash::Instance::load(entry.static_fn(), raw_instance) };

    let hal_instance = unsafe {
        wgpu_hal::vulkan::Instance::from_raw(
            entry.clone(),
            ash_instance.clone(),
            version,
            0,
            None,
            extensions,
            flags,
            Default::default(),
            false,
            Default::default(),
            None,
            None,
        )
    }
    .map_err(|error| anyhow!("wgpu could not adopt the VR runtime's Vulkan instance: {error}"))?;

    let physical =
        unsafe { xr.vulkan_graphics_device(system, raw_instance.as_raw() as *const c_void) }
            .context("the VR runtime did not name a GPU")?;
    let physical = vk::PhysicalDevice::from_raw(physical as u64);
    let exposed = hal_instance
        .expose_adapter(physical)
        .ok_or_else(|| anyhow!("the headset's GPU cannot run wgpu"))?;
    let queue_family = unsafe { ash_instance.get_physical_device_queue_family_properties(physical) }
        .iter()
        .position(|family| {
            family
                .queue_flags
                .contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
        })
        .ok_or_else(|| anyhow!("the headset's GPU has no graphics queue"))?
        as u32;

    let instance = unsafe { wgpu::Instance::from_hal::<wgpu_hal::api::Vulkan>(hal_instance) };
    let adapter = unsafe { instance.create_adapter_from_hal(exposed) };
    let (features, limits) = render::device_request(&adapter);

    let opened = unsafe {
        let hal = adapter
            .as_hal::<wgpu_hal::api::Vulkan>()
            .ok_or_else(|| anyhow!("the adapter is not a Vulkan adapter"))?;
        let device_extensions = hal.required_device_extensions(features);
        let mut physical_features = hal.physical_device_features(&device_extensions, features);
        let extension_names: Vec<*const i8> = device_extensions
            .iter()
            .map(|name: &&CStr| name.as_ptr())
            .collect();
        let priorities = [1.0];
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(queue_family)
            .queue_priorities(&priorities)];
        let info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queues)
            .enabled_extension_names(&extension_names);
        let info = physical_features.add_to_device_create(info);
        let raw_device = xr
            .create_vulkan_device(
                system,
                std::mem::transmute::<
                    vk::PFN_vkGetInstanceProcAddr,
                    openxr::sys::platform::VkGetInstanceProcAddr,
                >(get_instance_proc_addr),
                physical.as_raw() as *const c_void,
                std::ptr::from_ref(&info).cast(),
            )
            .context("the VR runtime could not create a Vulkan device")?
            .map_err(|code| anyhow!("vkCreateDevice through the VR runtime failed ({code})"))?;
        let raw_device = vk::Device::from_raw(raw_device as u64);
        let ash_device = ash::Device::load(ash_instance.fp_v1_0(), raw_device);
        let open = hal
            .device_from_raw(
                ash_device,
                None,
                &device_extensions,
                features,
                &limits,
                &wgpu::MemoryHints::default(),
                queue_family,
                0,
            )
            .map_err(|error| anyhow!("wgpu could not adopt the VR device: {error}"))?;
        Ok::<_, anyhow::Error>((open, raw_device))
    }?;
    let (open, raw_device) = opened;
    let (device, queue) = unsafe {
        adapter.create_device_from_hal(
            open,
            &wgpu::DeviceDescriptor {
                experimental_features: Default::default(),
                trace: wgpu::Trace::Off,
                label: Some("engine_device"),
                required_features: features,
                required_limits: limits,
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                default_queue: Default::default(),
            },
        )
    }
    .context("wgpu could not open the VR device")?;

    Ok(XrGpu {
        instance,
        adapter,
        device,
        queue,
        session_info: openxr::vulkan::SessionCreateInfo {
            instance: raw_instance.as_raw() as *const c_void,
            physical_device: physical.as_raw() as *const c_void,
            device: raw_device.as_raw() as *const c_void,
            queue_family_index: queue_family,
            queue_index: 0,
        },
    })
}

pub(crate) fn wrap_image(
    device: &wgpu::Device,
    image: u64,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    view_formats: &[wgpu::TextureFormat],
    usage: wgpu::TextureUsages,
    label: &'static str,
) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let hal_desc = wgpu_hal::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUses::COLOR_TARGET
            | wgpu::TextureUses::COPY_DST
            | wgpu::TextureUses::COPY_SRC
            | wgpu::TextureUses::RESOURCE,
        memory_flags: wgpu_hal::MemoryFlags::empty(),
        view_formats: view_formats.to_vec(),
        texture_binding_view_dimension: None,
    };
    let hal_texture = unsafe {
        device
            .as_hal::<wgpu_hal::api::Vulkan>()
            .expect("VR texture requires a Vulkan device")
            .texture_from_raw(
                vk::Image::from_raw(image),
                &hal_desc,
                Some(Box::new(|| {})),
                wgpu_hal::vulkan::TextureMemory::External,
            )
    };
    unsafe {
        device.create_texture_from_hal::<wgpu_hal::api::Vulkan>(
            hal_texture,
            &wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats,
                texture_binding_view_dimension: None,
            },
            wgpu::TextureUses::UNINITIALIZED,
            true,
        )
    }
}

pub(crate) fn vk_format(format: wgpu::TextureFormat) -> Option<vk::Format> {
    Some(match format {
        wgpu::TextureFormat::Rgba8UnormSrgb => vk::Format::R8G8B8A8_SRGB,
        wgpu::TextureFormat::Rgba8Unorm => vk::Format::R8G8B8A8_UNORM,
        wgpu::TextureFormat::Bgra8UnormSrgb => vk::Format::B8G8R8A8_SRGB,
        wgpu::TextureFormat::Bgra8Unorm => vk::Format::B8G8R8A8_UNORM,
        _ => return None,
    })
}
