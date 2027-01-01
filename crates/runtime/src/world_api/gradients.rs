super::engine_enum::engine_enum! {
    GradientSweep = "GradientSweep", crate::enums::GRADIENT_SWEEPS {
        Linear = 0,
        Radial = 1,
        Angular = 2,
    }
}

super::engine_enum::engine_enum! {
    PaintTarget = "PaintTarget", crate::enums::PAINT_TARGETS {
        Fill = 0,
        Stroke = 1,
        Both = 2,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GradientStops(pub Vec<crate::gui::ColorStop>);
