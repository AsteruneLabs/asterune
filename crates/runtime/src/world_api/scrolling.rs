use glam::Vec2;

use super::math::Color;
use super::{UDim2, WorldError};
use crate::gui::ScrollingProperties;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::World;

#[derive(Clone, Copy)]
pub struct ScrollingFrameRef<'w> {
    scrolling: &'w ScrollingProperties,
}

impl<'w> ScrollingFrameRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        let node = world.node(id).ok_or(WorldError::Gone {
            class: "ScrollingFrame",
            id,
        })?;
        match (&node.component, node.class) {
            (InstanceComponent::GuiObject(gui), ClassId::ScrollingFrame) => gui
                .scrolling
                .as_ref()
                .map(|scrolling| Self { scrolling })
                .ok_or(WorldError::Gone {
                    class: "ScrollingFrame",
                    id,
                }),
            (_, class) => Err(WorldError::WrongClass {
                expected: "ScrollingFrame",
                found: class.name(),
                id,
            }),
        }
    }

    pub fn scrolling_enabled(&self) -> bool {
        self.scrolling.scrolling_enabled
    }
    pub fn canvas_position(&self) -> Vec2 {
        Vec2::from_array(self.scrolling.canvas_position)
    }
    pub fn canvas_size(&self) -> UDim2 {
        UDim2::from_values(self.scrolling.canvas_size)
    }
    pub fn scroll_bar_thickness(&self) -> i64 {
        i64::from(self.scrolling.scroll_bar_thickness)
    }
    pub fn scroll_bar_color(&self) -> Color {
        Color::from_array(self.scrolling.scroll_bar_color)
    }
    pub fn scroll_bar_opacity(&self) -> f32 {
        self.scrolling.scroll_bar_opacity
    }
}

pub struct ScrollingFrameMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> ScrollingFrameMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    fn edit(
        &mut self,
        member: &'static str,
        change: impl FnOnce(&mut ScrollingProperties),
    ) -> Result<(), WorldError> {
        ScrollingFrameRef::of(self.world, self.id)?;
        let id = self.id;
        let changed = self.world.instances_mut().edit_gui(id, |gui| {
            let scrolling = gui.scrolling.as_mut()?;
            let before = scrolling.clone();
            change(scrolling);
            Some(*scrolling != before)
        });
        if changed.flatten() == Some(true) {
            self.world.instances_mut().notify_changed(id, member);
        }
        Ok(())
    }
}

#[asterune_macros::api(class = "ScrollingFrame", family = "scrolling_frame.canvas", read = ScrollingFrameRef)]
impl ScrollingFrameMut<'_> {
    /// Whether it scrolls.
    #[api(
        property = "ScrollingEnabled", get = scrolling_enabled, replicate, changed,
        reflect = property("ScrollingEnabled", Variant::Bool(true))
    )]
    pub fn set_scrolling_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.edit("ScrollingEnabled", |scrolling| {
            scrolling.scrolling_enabled = enabled;
        })
    }

    /// How far it is scrolled, in pixels from the canvas's corner (no axis
    /// below 0).
    #[api(
        property = "CanvasPosition", get = canvas_position, replicate, changed,
        reflect = property("CanvasPosition", Variant::Vector2([0.0, 0.0]))
    )]
    pub fn set_canvas_position(&mut self, position: glam::Vec2) -> Result<(), WorldError> {
        if !position.is_finite() {
            return Err(WorldError::Invalid {
                property: "CanvasPosition",
                reason: "must be finite".into(),
            });
        }
        self.edit("CanvasPosition", |scrolling| {
            scrolling.canvas_position = position.max(Vec2::ZERO).to_array();
        })
    }

    /// How big its canvas is: a share of the frame plus pixels.
    #[api(
        property = "CanvasSize", get = canvas_size, replicate, changed,
        reflect = {
            let zero = UDimValue { scale: 0.0, offset: 0 };
            property("CanvasSize", Variant::UDim2([zero, zero]))
        }
    )]
    pub fn set_canvas_size(&mut self, size: crate::world_api::UDim2) -> Result<(), WorldError> {
        self.edit("CanvasSize", |scrolling| {
            scrolling.canvas_size = size.to_values();
        })
    }

    /// How thick its scroll bars are, in pixels (0 or more).
    #[api(
        property = "ScrollBarThickness", get = scroll_bar_thickness, replicate, changed,
        reflect = property("ScrollBarThickness", Variant::Int(12))
    )]
    pub fn set_scroll_bar_thickness(&mut self, thickness: i64) -> Result<(), WorldError> {
        let thickness = thickness.clamp(0, i64::from(i32::MAX)) as i32;
        self.edit("ScrollBarThickness", |scrolling| {
            scrolling.scroll_bar_thickness = thickness;
        })
    }

    /// Its scroll bars' colour.
    #[api(property = "ScrollBarColor", get = scroll_bar_color, replicate, changed)]
    pub fn set_scroll_bar_color(
        &mut self,
        color: crate::world_api::Color,
    ) -> Result<(), WorldError> {
        let color = color.to_array().map(|channel| channel.clamp(0.0, 1.0));
        self.edit("ScrollBarColor", |scrolling| {
            scrolling.scroll_bar_color = color;
        })
    }

    /// How solid its scroll bars are (0 to 1).
    #[api(property = "ScrollBarOpacity", get = scroll_bar_opacity, replicate, changed)]
    pub fn set_scroll_bar_opacity(&mut self, opacity: f32) -> Result<(), WorldError> {
        if !opacity.is_finite() {
            return Err(WorldError::Invalid {
                property: "ScrollBarOpacity",
                reason: "must be finite".into(),
            });
        }
        self.edit("ScrollBarOpacity", |scrolling| {
            scrolling.scroll_bar_opacity = opacity.clamp(0.0, 1.0);
        })
    }
}
