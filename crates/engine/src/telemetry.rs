use winit::window::Window;

use crate::settings::ClientSettings;

pub(crate) fn note_gpu() {
    let Some(info) = crate::render::current_adapter() else {
        return;
    };
    let driver = [info.driver.trim(), info.driver_info.trim()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    asterune_telemetry::gpu(asterune_telemetry::schema::Gpu {
        name: info.name.clone(),
        vendor: info.vendor,
        device: info.device,
        backend: format!("{:?}", info.backend),
        device_type: format!("{:?}", info.device_type),
        driver,
    });
}

pub(crate) fn note_display(window: &Window) {
    let size = window
        .current_monitor()
        .map_or_else(|| window.inner_size(), |monitor| monitor.size());
    asterune_telemetry::display(asterune_telemetry::schema::Display {
        width: size.width,
        height: size.height,
        scale: window.scale_factor() as f32,
    });
}

pub(crate) fn note_graphics(settings: &ClientSettings) {
    asterune_telemetry::graphics("quality", settings.quality.name());
    asterune_telemetry::graphics("antiAliasing", settings.anti_aliasing().name());
    asterune_telemetry::graphics("vsync", settings.vsync);
    if let Some(scale) = settings.render_scale {
        asterune_telemetry::graphics("renderScale", format!("{scale:.2}"));
    }
}

pub(crate) struct Idle;

impl Drop for Idle {
    fn drop(&mut self) {
        asterune_telemetry::idle();
    }
}
