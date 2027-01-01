use crate::gui::GuiObjectComponent;
use crate::gui::layout::resolve::GuiClipRect;
use crate::reflection::UDimValue;
use crate::text_metrics;

pub(super) fn apply_size_constraints(
    rect: &mut GuiClipRect,
    min_size: [f32; 2],
    max_size: [f32; 2],
) {
    let w = rect.w.clamp(min_size[0], max_size[0]);
    let h = rect.h.clamp(min_size[1], max_size[1]);
    rect.w = w;
    rect.h = h;
}

pub(super) fn resolve_udim(parent: f32, value: UDimValue) -> f32 {
    parent * value.scale + value.offset as f32
}

pub(super) fn resolve_udim2(parent: GuiClipRect, value: &[UDimValue; 2]) -> [f32; 2] {
    [
        resolve_udim(parent.w, value[0]),
        resolve_udim(parent.h, value[1]),
    ]
}

pub(super) fn resolve_rect(
    parent: GuiClipRect,
    component: &GuiObjectComponent,
    parent_rotation: Option<(f32, [f32; 2])>,
    automatic_override: Option<[f32; 2]>,
) -> GuiClipRect {
    resolve_rect_with_box(
        parent,
        component,
        component.position,
        component.size,
        1.0,
        parent_rotation,
        automatic_override,
    )
}

pub(super) fn resolve_rect_with_box(
    parent: GuiClipRect,
    component: &GuiObjectComponent,
    position: [UDimValue; 2],
    size: [UDimValue; 2],
    text_scale: f32,
    parent_rotation: Option<(f32, [f32; 2])>,
    automatic_override: Option<[f32; 2]>,
) -> GuiClipRect {
    let x_basis = if component.size_constraint == 2 {
        parent.h
    } else {
        parent.w
    };
    let y_basis = if component.size_constraint == 1 {
        parent.w
    } else {
        parent.h
    };
    let mut width = x_basis * size[0].scale + size[0].offset as f32;
    let mut height = y_basis * size[1].scale + size[1].offset as f32;
    if automatic_override.is_none()
        && component.automatic_size != 0
        && let Some(text) = &component.text
    {
        let wrap = if text.text_wrapped {
            width.max(1.0)
        } else {
            f32::INFINITY
        };
        let measured = if text_scale == 1.0 {
            text_metrics::measure_properties(text, wrap)
        } else {
            let mut scaled = text.clone();
            scaled.text_size *= text_scale;
            scaled.stroke_thickness *= text_scale;
            text_metrics::measure_properties(&scaled, wrap)
        };
        if component.automatic_size & 1 != 0 {
            width = width.max(measured[0]);
        }
        if component.automatic_size & 2 != 0 {
            height = height.max(measured[1]);
        }
    }
    if let Some(automatic) = automatic_override {
        if component.automatic_size & 1 != 0 {
            width = automatic[0];
        }
        if component.automatic_size & 2 != 0 {
            height = automatic[1];
        }
    }
    let mut center = [
        parent.x + parent.w * position[0].scale + position[0].offset as f32 + width * 0.5,
        parent.y + parent.h * position[1].scale + position[1].offset as f32 + height * 0.5,
    ];
    if let Some((degrees, origin)) = parent_rotation {
        let radians = degrees.to_radians();
        let offset = [center[0] - origin[0], center[1] - origin[1]];
        center = [
            origin[0] + offset[0] * radians.cos() - offset[1] * radians.sin(),
            origin[1] + offset[0] * radians.sin() + offset[1] * radians.cos(),
        ];
    }
    let x = center[0] - width * 0.5 - width * component.anchor_point[0];
    let y = center[1] - height * 0.5 - height * component.anchor_point[1];
    GuiClipRect {
        x,
        y,
        w: width,
        h: height,
    }
}

#[cfg(test)]
mod tests;
