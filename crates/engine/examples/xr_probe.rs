#[cfg(not(target_os = "android"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let entry = unsafe { openxr::Entry::load(&())? };
    let available = entry.enumerate_extensions()?;
    let mut wanted = openxr::ExtensionSet::default();
    wanted.khr_vulkan_enable2 = available.khr_vulkan_enable2;
    wanted.ext_hand_tracking = available.ext_hand_tracking;
    let instance = entry.create_instance(
        &openxr::ApplicationInfo {
            application_name: "asterune-xr-probe",
            application_version: 0,
            engine_name: "Asterune",
            engine_version: 0,
            api_version: openxr::Version::new(1, 0, 0),
        },
        &wanted,
        &[],
        &(),
    )?;
    let props = instance.properties()?;
    println!("runtime: {} {}", props.runtime_name, props.runtime_version);
    println!(
        "extensions: {:#?}",
        available
            .names()
            .iter()
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .collect::<Vec<_>>()
    );
    let system = instance.system(openxr::FormFactor::HEAD_MOUNTED_DISPLAY)?;
    let sys = instance.system_properties(system)?;
    println!(
        "system: {} vendor {} tracking {:?} graphics {:?}",
        sys.system_name, sys.vendor_id, sys.tracking_properties, sys.graphics_properties
    );
    for config in instance.enumerate_view_configurations(system)? {
        println!("view configuration {config:?}");
        for view in instance.enumerate_view_configuration_views(system, config)? {
            println!("  {view:?}");
        }
        println!(
            "  blend modes {:?}",
            instance.enumerate_environment_blend_modes(system, config)?
        );
    }
    let req = instance.graphics_requirements::<openxr::Vulkan>(system)?;
    println!(
        "vulkan api {:?}..{:?}",
        req.min_api_version_supported, req.max_api_version_supported
    );
    Ok(())
}

#[cfg(target_os = "android")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    Err("OpenXR probing is available on desktop platforms".into())
}
