use std::sync::LazyLock;

use asterune_game_core::astrux::{
    El, TextXAlignment, UDim2, Vec2, enum_item, frame, host, image_label, text_label, udim,
};
use asterune_game_core::reflection::Variant;
pub use asterune_game_core::world_api::{
    AutomaticSize as Fit, FontWeight as Weight, GuiLayout as Keep, TextYAlignment as TextY,
};
use asterune_game_core::world_api::{Color, TextTruncate};

use super::tokens::{self, clear, color, control, radius, text as type_size};

macro_rules! items {
    ($(#[$doc:meta])* $name:ident($of:literal) { $($item:ident),* }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($item),* }

        impl $name {
            pub fn variant(self) -> Variant {
                static ITEMS: LazyLock<Vec<Variant>> =
                    LazyLock::new(|| vec![$(enum_item($of, stringify!($item))),*]);
                ITEMS[self as usize].clone()
            }
        }
    };
}

items!(Flow("Flow") { Row, Column });
items!(Align("Align") { Start, Center, End, Stretch });
items!(Justify("Justify") { Start, Center, End });
items!(Side("StrokeAlign") { Inside });
items!(Outline("ApplyStrokeMode") { Border });

pub fn pane() -> El {
    frame()
        .background_transparency(1.0)
        .border_size(0)
        .catches_pointer(false)
}

pub fn text(content: impl Into<String>, size: f32, weight: Weight) -> El {
    text_label(content)
        .background_transparency(1.0)
        .border_size(0)
        .catches_pointer(false)
        .text_color(color::TEXT)
        .text_size(size)
        .text_x_alignment(TextXAlignment::Left)
        .font_weight(weight)
}

pub fn line(content: impl Into<String>, size: f32, weight: Weight) -> El {
    text(content, size, weight).text_truncate(TextTruncate::AtEnd)
}

pub fn paragraph(content: impl Into<String>, size: f32) -> El {
    text(content, size, Weight::Regular)
        .size(UDim2::new(1.0, 0, 0.0, 0))
        .automatic_size(Fit::Y)
        .text_color(color::MUTED)
        .text_wrapped(true)
        .text_y_alignment(TextY::Top)
}

pub fn icon(name: &str, size: i32, tint: Color) -> El {
    image_label(format!("asterune://icon/{name}"))
        .background_transparency(1.0)
        .border_size(0)
        .catches_pointer(false)
        .image_color(tint)
        .size(UDim2::from_offset(size, size))
}

pub fn flow(flow: Flow, gap: i32, align: Align, justify: Justify) -> El {
    host("Layout")
        .key("flow")
        .set("Flow", flow.variant())
        .set("Gap", udim(0.0, gap))
        .set("Align", align.variant())
        .set("Justify", justify.variant())
}

pub fn inset(x: i32, y: i32) -> El {
    host("Padding")
        .key("inset")
        .set("Left", udim(0.0, x))
        .set("Right", udim(0.0, x))
        .set("Top", udim(0.0, y))
        .set("Bottom", udim(0.0, y))
}

pub fn limit(least: Vec2, most: Vec2) -> El {
    host("SizeLimit")
        .key("limit")
        .set("MinSize", least)
        .set("MaxSize", most)
}

pub fn edge(seen: f32) -> El {
    host("Stroke")
        .key("edge")
        .set("Alignment", Side::Inside.variant())
        .set("Color", color::LIGHT)
        .set("Mode", Outline::Border.variant())
        .set("Thickness", 1.0_f32)
        .set("Transparency", seen)
}

pub fn shadow() -> El {
    host("Shadow")
        .key("shadow")
        .set("Blur", 48.0_f32)
        .set("Cast", Vec2::new(0.0, 16.0))
        .set("Color", color::SHADOW)
        .set("Opacity", 0.45_f32)
        .set("Spread", 0.0_f32)
}

pub fn frost() -> El {
    host("Backdrop")
        .key("frost")
        .set("Blur", 20.0_f32)
        .set("Saturation", 1.0_f32)
}

pub fn glass(seen: f32, corner: f32) -> El {
    frame()
        .background(color::GLASS)
        .background_transparency(seen)
        .border_size(0)
        .corner_radius(corner)
        .child(edge(clear::EDGE))
}

pub fn rule() -> El {
    pane()
        .background(color::LIGHT)
        .background_transparency(clear::LINE)
        .size(UDim2::new(1.0, 0, 0.0, 1))
}

pub fn mark(size: i32) -> El {
    let face = |key: &'static str, tint: Color| icon(key, size, tint).key(key).name(key);
    pane()
        .name("Mark")
        .size(UDim2::from_offset(size, size))
        .children([
            face("mark-left", color::ACCENT),
            face("mark-right", color::ACCENT_PRESSED),
            face("mark-top", color::ACCENT_TEXT),
        ])
}

pub fn keycap(legend: impl Into<String>) -> El {
    let size = control::KEY;
    text(legend, type_size::MICRO, Weight::SemiBold)
        .name("Keycap")
        .automatic_size(Fit::X)
        .background(color::LIGHT)
        .background_transparency(clear::CONTROL)
        .corner_radius(radius::INNER)
        .size(UDim2::from_offset(0, size))
        .text_color(color::MUTED)
        .text_x_alignment(TextXAlignment::Center)
        .child(inset(6, 0))
        .child(limit(
            Vec2::splat(size as f32),
            Vec2::new(400.0, size as f32),
        ))
}

pub fn chip(label: impl Into<String>, tint: Color) -> El {
    text(label, type_size::MICRO, Weight::SemiBold)
        .automatic_size(Fit::X)
        .background(tint)
        .background_transparency(clear::TINT)
        .corner_radius(radius::INNER)
        .size(UDim2::from_offset(0, control::CHIP))
        .text_color(tint)
        .text_x_alignment(TextXAlignment::Center)
        .child(inset(7, 0))
}

pub fn hex(tint: Color) -> String {
    let [r, g, b] = tint.to_array().map(|part| (part * 255.0).round() as u8);
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub fn escape(content: &str) -> String {
    content
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn tile_corner(size: i32) -> f32 {
    (size as f32 / 4.0).round()
}

pub fn tile(mark: &str, size: i32, tint: Color) -> El {
    pane()
        .name("Tile")
        .background(tint)
        .background_transparency(clear::TINT)
        .corner_radius(tile_corner(size))
        .size(UDim2::from_offset(size, size))
        .child(
            icon(mark, control::TILE_ICON, tint)
                .key("icon")
                .name("Icon")
                .anchor_point(Vec2::splat(0.5))
                .position(UDim2::from_scale(0.5, 0.5)),
        )
}

pub fn avatar(name: &str, size: i32) -> El {
    let first: String = name
        .chars()
        .take(1)
        .map(|letter| letter.to_ascii_uppercase())
        .collect();
    let tint = tokens::person(name);
    text(first, (size as f32 * 0.46).round(), Weight::SemiBold)
        .name("Avatar")
        .background(tint)
        .background_transparency(clear::TINT)
        .corner_radius(tile_corner(size))
        .size(UDim2::from_offset(size, size))
        .text_color(tint)
        .text_x_alignment(TextXAlignment::Center)
}
