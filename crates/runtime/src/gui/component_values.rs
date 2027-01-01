use super::{Align, EffectTarget, Flow, GuiLayoutComponent, GuiLayoutKind, Justify};
use crate::instance::object::BuiltinComponent;
use crate::reflection::UDimValue;
use crate::world::UDim2;
use crate::world_api::{Color, GuiShader, Handle};

fn pixels(offset: i32) -> UDimValue {
    UDimValue { scale: 0.0, offset }
}

macro_rules! gui_value {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name(GuiLayoutComponent);

        impl From<$name> for BuiltinComponent {
            fn from(value: $name) -> Self {
                BuiltinComponent::Gui(Box::new(value.0))
            }
        }

        impl From<$name> for GuiLayoutComponent {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    )*};
}

gui_value!(Corner, Stroke, Padding, Layout, Effect,);

impl Corner {
    pub fn radius(pixels: i32) -> Self {
        let mut corner = GuiLayoutComponent::new(GuiLayoutKind::Corner);
        corner.corner_radius = UDimValue {
            scale: 0.0,
            offset: pixels,
        };
        Self(corner)
    }

    pub fn scale(scale: f32) -> Self {
        let mut corner = GuiLayoutComponent::new(GuiLayoutKind::Corner);
        corner.corner_radius = UDimValue { scale, offset: 0 };
        Self(corner)
    }
}

impl Stroke {
    pub fn new(thickness: f32) -> Self {
        let mut stroke = GuiLayoutComponent::new(GuiLayoutKind::Stroke);
        stroke.stroke_thickness = thickness;
        Self(stroke)
    }

    pub fn color(mut self, color: Color) -> Self {
        self.0.stroke_color = [color.r, color.g, color.b];
        self
    }

    pub fn transparency(mut self, transparency: f32) -> Self {
        self.0.stroke_transparency = transparency;
        self
    }
}

impl Padding {
    pub fn all(pixels: i32) -> Self {
        Self::edges(pixels, pixels, pixels, pixels)
    }

    pub fn symmetric(horizontal: i32, vertical: i32) -> Self {
        Self::edges(horizontal, horizontal, vertical, vertical)
    }

    pub fn edges(left: i32, right: i32, top: i32, bottom: i32) -> Self {
        let mut padding = GuiLayoutComponent::new(GuiLayoutKind::Padding);
        padding.padding_left = pixels(left);
        padding.padding_right = pixels(right);
        padding.padding_top = pixels(top);
        padding.padding_bottom = pixels(bottom);
        Self(padding)
    }
}

impl Layout {
    fn flow(flow: Flow) -> Self {
        let mut layout = GuiLayoutComponent::new(GuiLayoutKind::Layout);
        layout.flow = flow;
        Self(layout)
    }

    pub fn row() -> Self {
        Self::flow(Flow::Row)
    }

    pub fn column() -> Self {
        Self::flow(Flow::Column)
    }

    pub fn grid(cell: UDim2) -> Self {
        let mut layout = Self::flow(Flow::Grid);
        layout.0.cell_size = [
            UDimValue {
                scale: cell.x_scale,
                offset: cell.x_offset,
            },
            UDimValue {
                scale: cell.y_scale,
                offset: cell.y_offset,
            },
        ];
        layout
    }

    pub fn pages() -> Self {
        Self::flow(Flow::Pages)
    }

    pub fn gap(mut self, pixels: i32) -> Self {
        self.0.gap = self::pixels(pixels);
        self.0.cell_padding = [self::pixels(pixels); 2];
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.0.align = align;
        self
    }

    pub fn justify(mut self, justify: Justify) -> Self {
        self.0.justify = justify;
        self
    }

    pub fn wrap(mut self) -> Self {
        self.0.wrap = true;
        self
    }
}

impl Effect {
    pub fn new(shader: Handle<GuiShader>) -> Self {
        let mut effect = GuiLayoutComponent::new(GuiLayoutKind::Effect);
        effect.effect.shader = Some(shader.id());
        Self(effect)
    }

    pub fn target(mut self, target: EffectTarget) -> Self {
        self.0.effect.target = target;
        self
    }

    pub fn overflow(mut self, pixels: f32) -> Self {
        self.0.effect.overflow = pixels.clamp(0.0, 512.0);
        self
    }

    pub fn duration(mut self, seconds: f32) -> Self {
        self.0.effect.duration = seconds.max(0.0);
        self
    }

    pub fn replay(mut self, replay: i32) -> Self {
        self.0.effect.replay = replay;
        self
    }

    pub fn progress(mut self, progress: f32) -> Self {
        self.0.effect.progress = progress;
        self
    }

    pub fn intensity(mut self, intensity: f32) -> Self {
        self.0.effect.intensity = intensity;
        self
    }

    pub fn speed(mut self, speed: f32) -> Self {
        self.0.effect.speed = speed;
        self
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.0.effect.scale = scale;
        self
    }

    pub fn seed(mut self, seed: f32) -> Self {
        self.0.effect.seed = seed;
        self
    }

    pub fn origin(mut self, x: f32, y: f32) -> Self {
        self.0.effect.origin = [x, y];
        self
    }

    pub fn direction(mut self, x: f32, y: f32) -> Self {
        self.0.effect.direction = [x, y];
        self
    }

    pub fn colors(mut self, first: Color, second: Color, third: Color) -> Self {
        self.0.effect.color = [first.r, first.g, first.b];
        self.0.effect.color2 = [second.r, second.g, second.b];
        self.0.effect.color3 = [third.r, third.g, third.b];
        self
    }

    pub fn behind_blur(mut self, pixels: f32) -> Self {
        self.0.effect.behind_blur = pixels.clamp(0.0, 512.0);
        self
    }
}
