use glam::Vec2;

use super::math::Color;
use super::{Class, EngineEnum, GuiObject, Handle, WorldEdit, WorldError, WorldRead, finite};
use crate::gui::GuiObjectComponent;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::{GuiEditError, GuiProperty, UDim2, World};

pub struct GuiRef<'w> {
    gui: &'w GuiObjectComponent,
    world: &'w World,
    #[allow(dead_code)]
    id: InstanceId,
}

pub struct TextBoxRef<'w>(GuiRef<'w>);

impl<'w> TextBoxRef<'w> {
    #[inline]
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id).map(|node| node.class) {
            Some(ClassId::TextBox) => GuiRef::of(world, id).map(Self),
            Some(class) => Err(WorldError::WrongClass {
                expected: "TextBox",
                found: class.name(),
                id,
            }),
            None => Err(WorldError::Gone {
                class: "TextBox",
                id,
            }),
        }
    }
}

impl<'w> std::ops::Deref for TextBoxRef<'w> {
    type Target = GuiRef<'w>;

    fn deref(&self) -> &GuiRef<'w> {
        &self.0
    }
}

impl<'w> GuiRef<'w> {
    #[inline]
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id).map(|node| (&node.component, node.class)) {
            Some((InstanceComponent::GuiObject(gui), _)) => Ok(Self { gui, world, id }),
            Some((_, class)) => Err(WorldError::WrongClass {
                expected: "GuiObject",
                found: class.name(),
                id,
            }),
            None => Err(WorldError::Gone {
                class: "GuiObject",
                id,
            }),
        }
    }

    pub fn size(&self) -> UDim2 {
        UDim2::from_values(self.gui.size)
    }

    pub fn position(&self) -> UDim2 {
        UDim2::from_values(self.gui.position)
    }

    pub fn visible(&self) -> bool {
        self.gui.visible
    }

    pub fn background_color(&self) -> Color {
        let [r, g, b] = self.gui.background_color;
        Color::new(r, g, b)
    }

    pub fn background_transparency(&self) -> f32 {
        self.gui.background_transparency
    }

    pub fn text(&self) -> Option<&str> {
        self.gui.text.as_deref().map(|text| text.text.as_str())
    }

    pub fn clips_descendants(&self) -> bool {
        self.gui.clips_descendants
    }

    pub fn draggable(&self) -> bool {
        self.gui.draggable
    }

    pub fn interactable(&self) -> bool {
        self.gui.interactable
    }

    pub fn auto_button_color(&self) -> bool {
        self.gui
            .button
            .as_ref()
            .is_some_and(|button| button.auto_button_color)
    }

    pub fn modal(&self) -> bool {
        self.gui.button.as_ref().is_some_and(|button| button.modal)
    }

    pub fn text_content(&self) -> String {
        self.text().unwrap_or_default().to_owned()
    }

    pub fn text_color(&self) -> Color {
        self.gui
            .text
            .as_deref()
            .map_or(Color::new(0.0, 0.0, 0.0), |text| {
                let [r, g, b] = text.text_color;
                Color::new(r, g, b)
            })
    }

    pub fn image(&self) -> String {
        self.gui
            .image
            .as_ref()
            .map_or_else(String::new, |image| image.image.clone())
    }

    fn image_part(&self) -> crate::gui::ImageProperties {
        self.gui.image.as_deref().cloned().unwrap_or_default()
    }

    pub fn image_transparency(&self) -> f32 {
        self.image_part().image_transparency
    }
    pub fn image_rect_offset(&self) -> Vec2 {
        Vec2::from_array(self.image_part().image_rect_offset)
    }
    pub fn image_rect_size(&self) -> Vec2 {
        Vec2::from_array(self.image_part().image_rect_size)
    }
    pub fn scale_type(&self) -> crate::world_api::ScaleType {
        crate::world_api::ScaleType::from_value(self.image_part().scale_type)
            .unwrap_or(crate::world_api::ScaleType::Stretch)
    }
    pub fn slice_scale(&self) -> f32 {
        self.image_part().slice_scale
    }
    pub fn resample_mode(&self) -> crate::world_api::ResamplerMode {
        crate::world_api::ResamplerMode::from_value(u32::from(self.image_part().resample_mode))
            .unwrap_or(crate::world_api::ResamplerMode::Default)
    }
    pub fn tile_size(&self) -> crate::world::UDim2 {
        let [x, y] = self.image_part().tile_size;
        crate::world::UDim2::new(x.scale, x.offset, y.scale, y.offset)
    }
    pub fn slice_center(&self) -> crate::world_api::Rect {
        crate::world_api::Rect::from_array(self.image_part().slice_center)
    }

    pub fn image_color(&self) -> Color {
        self.gui
            .image
            .as_ref()
            .map_or(Color::new(1.0, 1.0, 1.0), |image| {
                let [r, g, b] = image.image_color;
                Color::new(r, g, b)
            })
    }

    pub fn text_size(&self) -> f32 {
        self.gui.text.as_deref().map_or(0.0, |text| text.text_size)
    }

    pub fn text_wrapped(&self) -> bool {
        self.gui
            .text
            .as_deref()
            .is_some_and(|text| text.text_wrapped)
    }

    pub fn line_height(&self) -> f32 {
        self.gui
            .text
            .as_deref()
            .map_or(1.0, |text| text.line_height)
    }

    pub fn letter_spacing(&self) -> f32 {
        self.gui
            .text
            .as_deref()
            .map_or(0.0, |text| text.letter_spacing)
    }

    pub fn max_visible_graphemes(&self) -> i64 {
        self.gui
            .text
            .as_deref()
            .map_or(-1, |text| i64::from(text.max_visible_graphemes))
    }

    pub fn z_index(&self) -> i32 {
        self.gui.z_index
    }

    pub fn active(&self) -> bool {
        self.gui.active
    }

    pub fn anchor_point(&self) -> Vec2 {
        Vec2::from_array(self.gui.anchor_point)
    }

    pub fn layout_order(&self) -> i32 {
        self.gui.layout_order
    }

    pub fn border_size_pixel(&self) -> i32 {
        self.gui.border_size_pixel
    }

    pub fn corner_radius(&self) -> f32 {
        self.gui.corner_radius
    }
}

pub struct GuiMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

fn gui_error(id: InstanceId) -> impl Fn(GuiEditError) -> WorldError {
    move |error| match error {
        GuiEditError::NotGui => WorldError::Gone {
            class: "GuiObject",
            id,
        },
        GuiEditError::NotAMember(property) => WorldError::Invalid {
            property,
            reason: "is not a member of this element".into(),
        },
        GuiEditError::NotFinite(property) => WorldError::Invalid {
            property,
            reason: "must be finite".into(),
        },
    }
}

impl<'w> GuiMut<'w> {
    #[inline]
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    #[inline]
    fn set(&mut self, property: GuiProperty) -> Result<(), WorldError> {
        self.world
            .set_gui(self.id, property)
            .map_err(gui_error(self.id))
    }

    pub fn get(&self) -> GuiRef<'_> {
        match &self
            .world
            .node(self.id)
            .expect("a GuiMut's element is alive")
            .component
        {
            InstanceComponent::GuiObject(gui) => GuiRef {
                gui,
                world: self.world,
                id: self.id,
            },
            _ => unreachable!("a GuiMut is only made for a GUI element"),
        }
    }

    pub fn set_focused(&mut self, focused: bool) -> Result<(), WorldError> {
        let request = if focused { 1 } else { -1 };
        let id = self.id;
        let node = self.world.node_mut(id).ok_or(WorldError::Gone {
            class: "TextBox",
            id,
        })?;
        let InstanceComponent::GuiObject(gui) = &mut node.component else {
            return Err(WorldError::Invalid {
                property: "Focus",
                reason: "is a text box's".into(),
            });
        };
        let Some(text_box) = gui.text_box.as_mut() else {
            return Err(WorldError::Invalid {
                property: "Focus",
                reason: "is a text box's".into(),
            });
        };
        text_box.focus_request = request;
        self.world.instances_mut().note_focus_request(id, request);
        Ok(())
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.behavior", read = GuiRef)]
impl GuiMut<'_> {
    /// Whether what its children draw outside its rectangle is cut away.
    #[api(
        property = "ClipsDescendants", get = clips_descendants, replicate, changed,
        reflect = property("ClipsDescendants", Variant::Bool(false))
    )]
    #[inline]
    pub fn set_clips_descendants(&mut self, clips: bool) -> Result<(), WorldError> {
        self.set(GuiProperty::ClipsDescendants(clips))
    }

    /// Whether the player can drag it.
    #[api(
        property = "Draggable", get = draggable, replicate, changed,
        reflect = deprecated_property("Draggable", Variant::Bool(false))
            .in_category(PropertyCategory::Behavior)
    )]
    #[inline]
    pub fn set_draggable(&mut self, draggable: bool) -> Result<(), WorldError> {
        self.set(GuiProperty::Draggable(draggable))
    }

    /// Whether it answers the pointer at all (off, a button is greyed out).
    #[api(
        property = "Interactable", get = interactable, replicate, changed,
        reflect = property("Interactable", Variant::Bool(true))
    )]
    #[inline]
    pub fn set_interactable(&mut self, interactable: bool) -> Result<(), WorldError> {
        self.set(GuiProperty::Interactable(interactable))
    }
}

#[asterune_macros::api(class = "GuiButton", family = "gui_button.behavior", read = GuiRef)]
impl GuiMut<'_> {
    /// Whether it darkens when pressed and hovered.
    #[api(
        property = "AutoButtonColor", get = auto_button_color, replicate, changed,
        reflect = property("AutoButtonColor", Variant::Bool(true))
    )]
    #[inline]
    pub fn set_auto_button_color(&mut self, auto: bool) -> Result<(), WorldError> {
        self.set(GuiProperty::AutoButtonColor(auto))
    }

    /// Whether it frees the mouse while shown (a menu over a first-person
    /// game).
    #[api(
        property = "Modal", get = modal, replicate, changed,
        reflect = property("Modal", Variant::Bool(false))
    )]
    #[inline]
    pub fn set_modal(&mut self, modal: bool) -> Result<(), WorldError> {
        self.set(GuiProperty::Modal(modal))
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.text", read = GuiRef)]
impl GuiMut<'_> {
    /// What a text element (TextLabel, TextButton, TextBox) shows.
    #[api(
        property = "Text", get = text_content, replicate, changed,
        reflect = property(
            "Text",
            Variant::String(
                match id {
                    ClassId::TextLabel => "Label",
                    ClassId::TextButton => "Button",
                    _ => "",
                }
                .into(),
            ),
        )
    )]
    pub fn set_text(&mut self, text: String) -> Result<(), WorldError> {
        self.set(GuiProperty::Text(text))
    }

    /// The text's size in pixels (1 to 100).
    #[api(
        property = "TextSize", get = text_size, replicate, changed,
        reflect = property("TextSize", Variant::Float(8.0))
    )]
    pub fn set_text_size(&mut self, size: f32) -> Result<(), WorldError> {
        self.set(GuiProperty::TextSize(size))
    }

    /// The text's colour.
    #[api(
        property = "TextColor", get = text_color, replicate, changed,
        reflect = appearance("TextColor", Variant::Color([0.0, 0.0, 0.0]))
    )]
    pub fn set_text_color(&mut self, color: Color) -> Result<(), WorldError> {
        self.set(GuiProperty::TextColor(color.to_array()))
    }

    /// Whether lines wrap at the element's width.
    #[api(
        property = "TextWrapped", get = text_wrapped, replicate, changed,
        reflect = property("TextWrapped", Variant::Bool(false))
    )]
    pub fn set_text_wrapped(&mut self, wrapped: bool) -> Result<(), WorldError> {
        self.set(GuiProperty::TextWrapped(wrapped))
    }

    /// Line spacing, as a multiple of the text size (1 to 3).
    #[api(property = "LineHeight", get = line_height, changed)]
    pub fn set_line_height(&mut self, height: f32) -> Result<(), WorldError> {
        self.set(GuiProperty::LineHeight(height))
    }

    /// Extra space between letters, in pixels (-8 to 32).
    #[api(property = "LetterSpacing", get = letter_spacing, changed)]
    pub fn set_letter_spacing(&mut self, spacing: f32) -> Result<(), WorldError> {
        self.set(GuiProperty::LetterSpacing(spacing))
    }

    /// How many graphemes show, from the start (-1: all): a typewriter's
    /// reveal.
    #[api(property = "MaxVisibleGraphemes", get = max_visible_graphemes, changed)]
    pub fn set_max_visible_graphemes(&mut self, count: i64) -> Result<(), WorldError> {
        self.set(GuiProperty::MaxVisibleGraphemes(count))
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.image", read = GuiRef)]
impl GuiMut<'_> {
    /// The image an image element (ImageLabel, ImageButton) draws: an asset
    /// ID.
    #[api(
        property = "Image", get = image, ty = "Content", replicate, changed,
        reflect = appearance("Image", Variant::ContentId(String::new()))
    )]
    pub fn set_image(&mut self, image: String) -> Result<(), WorldError> {
        self.set(GuiProperty::Image(image))
    }

    /// The image's tint.
    #[api(
        property = "ImageColor", get = image_color, replicate, changed,
        reflect = appearance("ImageColor", Variant::Color([1.0; 3]))
    )]
    pub fn set_image_color(&mut self, color: Color) -> Result<(), WorldError> {
        self.set(GuiProperty::ImageColor(color.to_array()))
    }

    /// How see-through the picture is (0 to 1).
    #[api(
        property = "ImageTransparency", get = image_transparency, replicate, changed,
        reflect = appearance("ImageTransparency", Variant::Float(0.0))
    )]
    pub fn set_image_transparency(&mut self, transparency: f32) -> Result<(), WorldError> {
        self.set(GuiProperty::ImageTransparency(transparency))
    }

    /// The corner of the part of the picture drawn, in its pixels.
    #[api(
        property = "ImageRectOffset", get = image_rect_offset, replicate, changed,
        reflect = property("ImageRectOffset", Variant::Vector2([0.0; 2]))
    )]
    pub fn set_image_rect_offset(&mut self, offset: Vec2) -> Result<(), WorldError> {
        self.set(GuiProperty::ImageRectOffset(offset.to_array()))
    }

    /// The size of the part of the picture drawn (zero: all of it).
    #[api(
        property = "ImageRectSize", get = image_rect_size, replicate, changed,
        reflect = property("ImageRectSize", Variant::Vector2([0.0; 2]))
    )]
    pub fn set_image_rect_size(&mut self, size: Vec2) -> Result<(), WorldError> {
        self.set(GuiProperty::ImageRectSize(size.to_array()))
    }

    /// How the picture fills the element.
    #[api(
        property = "ScaleType", get = scale_type, ty = "Enum.ScaleType", replicate, changed,
        reflect = property("ScaleType", Variant::Enum(EnumValue { enum_name: "ScaleType", value: 0 }))
    )]
    pub fn set_scale_type(&mut self, scale: crate::world_api::ScaleType) -> Result<(), WorldError> {
        self.set(GuiProperty::ScaleType(scale.value()))
    }

    /// A 9-slice's middle, in the picture's pixels.
    #[api(
        property = "SliceCenter", get = slice_center, ty = "Rect", replicate, changed,
        reflect = property("SliceCenter", Variant::Rect([0.0; 4]))
    )]
    pub fn set_slice_center(&mut self, center: crate::world_api::Rect) -> Result<(), WorldError> {
        self.set(GuiProperty::SliceCenter(center.to_array()))
    }

    /// How much a 9-slice's corners scale (0 to 16).
    #[api(
        property = "SliceScale", get = slice_scale, replicate, changed,
        reflect = property("SliceScale", Variant::Float(1.0))
    )]
    pub fn set_slice_scale(&mut self, scale: f32) -> Result<(), WorldError> {
        self.set(GuiProperty::SliceScale(scale))
    }

    /// Whether the picture is drawn smooth or with hard pixels.
    #[api(
        property = "ResampleMode", get = resample_mode, ty = "Enum.ResamplerMode", replicate, changed,
        reflect = property("ResampleMode", Variant::Enum(EnumValue { enum_name: "ResamplerMode", value: 0 }))
    )]
    pub fn set_resample_mode(
        &mut self,
        mode: crate::world_api::ResamplerMode,
    ) -> Result<(), WorldError> {
        self.set(GuiProperty::ResampleMode(mode.value() as u8))
    }

    /// A tile's size, when the picture tiles.
    #[api(
        property = "TileSize", get = tile_size, replicate, changed,
        reflect = property("TileSize", Variant::UDim2([crate::reflection::UDimValue { scale: 1.0, offset: 0 }; 2]))
    )]
    pub fn set_tile_size(&mut self, size: crate::world::UDim2) -> Result<(), WorldError> {
        self.set(GuiProperty::TileSize([
            crate::reflection::UDimValue {
                scale: size.x_scale,
                offset: size.x_offset,
            },
            crate::reflection::UDimValue {
                scale: size.y_scale,
                offset: size.y_offset,
            },
        ]))
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.style", read = GuiRef)]
impl GuiMut<'_> {
    /// Which point of the element its position names, 0..1 per axis.
    #[api(
        property = "AnchorPoint", get = anchor_point, replicate, changed,
        reflect = property("AnchorPoint", Variant::Vector2([0.0, 0.0]))
    )]
    #[inline]
    pub fn set_anchor_point(&mut self, point: Vec2) -> Result<(), WorldError> {
        self.set(GuiProperty::AnchorPoint(point.to_array()))
    }

    /// The colour behind its content.
    #[api(
        property = "BackgroundColor", get = background_color, replicate, changed,
        reflect = appearance("BackgroundColor", Variant::Color([163.0 / 255.0, 162.0 / 255.0, 165.0 / 255.0]))
    )]
    #[inline]
    pub fn set_background_color(&mut self, color: Color) -> Result<(), WorldError> {
        self.set(GuiProperty::BackgroundColor(color.to_array()))
    }

    /// How see-through its background is: 0 opaque, 1 invisible.
    #[api(
        property = "BackgroundTransparency", get = background_transparency, replicate, changed,
        reflect = appearance("BackgroundTransparency", Variant::Float(0.0))
    )]
    #[inline]
    pub fn set_background_transparency(&mut self, transparency: f32) -> Result<(), WorldError> {
        self.set(GuiProperty::BackgroundTransparency(transparency))
    }

    /// Which elements it draws over among its siblings (1 to 100).
    #[api(
        property = "ZIndex", get = z_index, replicate, changed,
        reflect = property("ZIndex", Variant::Int(1))
    )]
    #[inline]
    pub fn set_z_index(&mut self, z: i32) -> Result<(), WorldError> {
        self.set(GuiProperty::ZIndex(z))
    }

    /// Where a layout puts it among its siblings: lower first.
    #[api(
        property = "LayoutOrder", get = layout_order, replicate, changed,
        reflect = property("LayoutOrder", Variant::Int(0))
    )]
    #[inline]
    pub fn set_layout_order(&mut self, order: i32) -> Result<(), WorldError> {
        self.set(GuiProperty::LayoutOrder(order))
    }

    /// How round its corners are, in pixels (at least 0).
    #[api(
        property = "CornerRadius", get = corner_radius, replicate, changed,
        reflect = appearance("CornerRadius", Variant::Float(0.0))
    )]
    #[inline]
    pub fn set_corner_radius(&mut self, radius: f32) -> Result<(), WorldError> {
        self.set(GuiProperty::CornerRadius(radius))
    }

    /// Its border's width in pixels (at least 0).
    #[api(
        property = "BorderSizePixel", get = border_size_pixel, replicate, changed,
        reflect = appearance("BorderSizePixel", Variant::Int(1))
    )]
    #[inline]
    pub fn set_border_size_pixel(&mut self, size: i32) -> Result<(), WorldError> {
        self.set(GuiProperty::BorderSizePixel(size))
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.layout", read = GuiRef)]
impl GuiMut<'_> {
    /// Its size: a scale of its parent's plus pixels, per axis.
    #[api(
        property = "Size", get = size, replicate, changed,
        reflect = property("Size", Variant::UDim2([UDimValue { scale: 0.0, offset: 0 }, UDimValue { scale: 0.0, offset: 0 }]))
    )]
    #[inline]
    pub fn set_size(&mut self, size: UDim2) -> Result<(), WorldError> {
        self.set(GuiProperty::Size(size))
    }

    /// Where its anchor point is: a scale of its parent's size plus pixels.
    #[api(
        property = "Position", get = position, replicate, changed,
        reflect = property("Position", Variant::UDim2([UDimValue { scale: 0.0, offset: 0 }, UDimValue { scale: 0.0, offset: 0 }]))
    )]
    #[inline]
    pub fn set_position(&mut self, position: UDim2) -> Result<(), WorldError> {
        self.set(GuiProperty::Position(position))
    }

    /// Whether it (and what is in it) shows.
    #[api(
        property = "Visible", get = visible, replicate, changed,
        reflect = appearance("Visible", Variant::Bool(true))
    )]
    #[inline]
    pub fn set_visible(&mut self, visible: bool) -> Result<(), WorldError> {
        self.set(GuiProperty::Visible(visible))
    }

    /// Whether it takes the pointer and touches over it, so they do not
    /// reach the world.
    #[api(
        property = "Active", get = active, replicate, changed,
        reflect = property("Active", Variant::Bool(matches!(id, ImageButton | TextButton | TextBox | ScrollingFrame)))
    )]
    #[inline]
    pub fn set_active(&mut self, active: bool) -> Result<(), WorldError> {
        self.set(GuiProperty::Active(active))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GuiRect {
    pub position: Vec2,
    pub size: Vec2,
}

impl GuiRect {
    pub fn centre(&self) -> Vec2 {
        self.position + self.size / 2.0
    }

    pub fn contains(&self, at: Vec2) -> bool {
        at.cmpge(self.position).all() && at.cmple(self.position + self.size).all()
    }
}

#[derive(Clone, Copy)]
pub struct ScreenGuiRef<'w> {
    layer: &'w crate::gui::GuiLayerComponent,
}

impl<'w> ScreenGuiRef<'w> {
    #[inline]
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        let node = world.node(id).ok_or(WorldError::Gone {
            class: "ScreenGui",
            id,
        })?;
        match (node.class, node.gui_layer()) {
            (ClassId::ScreenGui, Some(layer)) => Ok(Self { layer }),
            (class, _) => Err(WorldError::WrongClass {
                expected: "ScreenGui",
                found: class.name(),
                id,
            }),
        }
    }

    pub fn enabled(&self) -> bool {
        self.layer.enabled
    }

    pub fn ignore_gui_inset(&self) -> bool {
        self.layer.ignore_gui_inset
    }

    pub fn display_order(&self) -> i32 {
        self.layer.display_order
    }
}

pub struct ScreenGuiMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> ScreenGuiMut<'w> {
    #[inline]
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    pub fn get(&self) -> Result<ScreenGuiRef<'_>, WorldError> {
        ScreenGuiRef::of(self.world, self.id)
    }

    #[inline]
    fn set_field<T: PartialEq>(
        &mut self,
        name: &'static str,
        value: T,
        field: impl FnOnce(&mut crate::gui::GuiLayerComponent) -> &mut T,
    ) -> Result<(), WorldError> {
        let id = self.id;
        let node = self.world.node_mut(id).ok_or(WorldError::Gone {
            class: "ScreenGui",
            id,
        })?;
        let class = node.class;
        let layer = node
            .gui_layer_mut()
            .filter(|_| class == ClassId::ScreenGui)
            .ok_or(WorldError::WrongClass {
                expected: "ScreenGui",
                found: class.name(),
                id,
            })?;
        let slot = field(layer);
        if *slot != value {
            *slot = value;
            self.world.instances_mut().notify_changed(id, name);
        }
        Ok(())
    }
}

#[asterune_macros::api(class = "ScreenGui", family = "screen_gui.toggle", read = ScreenGuiRef)]
impl ScreenGuiMut<'_> {
    /// Whether it shows.
    #[api(
        property = "Enabled", get = enabled, replicate, changed,
        reflect = property("Enabled", Variant::Bool(true))
    )]
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.set_field("Enabled", enabled, |layer| &mut layer.enabled)
    }
}

#[asterune_macros::api(class = "ScreenGui", family = "screen_gui.layer", read = ScreenGuiRef)]
impl ScreenGuiMut<'_> {
    /// Which layers it draws over: higher over lower.
    #[api(
        property = "DisplayOrder", get = display_order, replicate, changed,
        reflect = property("DisplayOrder", Variant::Int(0))
    )]
    pub fn set_display_order(&mut self, order: i32) -> Result<(), WorldError> {
        self.set_field("DisplayOrder", order, |layer| &mut layer.display_order)
    }

    /// Whether it lays out over the whole screen, insets (notches, the
    /// topbar) included.
    #[api(
        property = "IgnoreGuiInset", get = ignore_gui_inset, replicate, changed,
        reflect = property("IgnoreGuiInset", Variant::Bool(false))
    )]
    pub fn set_ignore_gui_inset(&mut self, ignore: bool) -> Result<(), WorldError> {
        self.set_field("IgnoreGuiInset", ignore, |layer| {
            &mut layer.ignore_gui_inset
        })
    }
}

fn gui_rect(world: &World, id: InstanceId) -> GuiRect {
    let (x, y, w, h, _) = world.gui_absolute_rect(id);
    GuiRect {
        position: Vec2::new(x, y),
        size: Vec2::new(w, h),
    }
}

fn gui_service_flags(world: &World) -> (bool, bool) {
    world
        .data_model
        .get_service(ClassId::UI)
        .and_then(|id| match &world.node(id)?.component {
            InstanceComponent::UI(gui) => Some((gui.touch_controls_enabled, gui.menu_open)),
            _ => None,
        })
        .unwrap_or((true, false))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuiltInUI {
    Chat,
    Topbar,
    GameMenu,
    VersionTag,
    Notifications,
}

impl super::EngineEnum for BuiltInUI {
    const ENUM: &'static str = "BuiltInUI";

    fn items() -> &'static [(&'static str, u32)] {
        crate::enums::BUILT_IN_UI
    }

    fn from_value(value: u32) -> Option<Self> {
        u8::try_from(value).ok().and_then(BuiltInUI::from_value)
    }

    fn value(self) -> u32 {
        u32::from(BuiltInUI::value(self))
    }
}

impl BuiltInUI {
    pub const ALL: [BuiltInUI; 5] = [
        BuiltInUI::Chat,
        BuiltInUI::Topbar,
        BuiltInUI::GameMenu,
        BuiltInUI::VersionTag,
        BuiltInUI::Notifications,
    ];

    pub fn from_value(value: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|gui| gui.value() == value)
    }

    pub fn value(self) -> u8 {
        match self {
            BuiltInUI::Chat => 0,
            BuiltInUI::Topbar => 1,
            BuiltInUI::GameMenu => 2,
            BuiltInUI::VersionTag => 3,
            BuiltInUI::Notifications => 4,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            BuiltInUI::Chat => "Chat",
            BuiltInUI::Topbar => "Topbar",
            BuiltInUI::GameMenu => "GameMenu",
            BuiltInUI::VersionTag => "VersionTag",
            BuiltInUI::Notifications => "Notifications",
        }
    }
}

impl super::WorldRead<'_> {
    pub fn gui_rect<T: Class>(&self, handle: Handle<T>) -> Result<GuiRect, WorldError> {
        let id = self.resolve(handle)?;
        Ok(gui_rect(self.world, id))
    }

    pub fn touch_controls_enabled(&self) -> bool {
        gui_service_flags(self.world).0
    }

    pub fn menu_open(&self) -> bool {
        gui_service_flags(self.world).1
    }

    pub fn built_in_enabled(&self, gui: BuiltInUI) -> bool {
        self.world.data_model.built_in_enabled(gui.value())
    }
}

impl WorldEdit<'_> {
    pub fn gui_rect<T: Class>(&self, handle: Handle<T>) -> Result<GuiRect, WorldError> {
        self.read().gui_rect(handle)
    }

    pub fn set_built_in_enabled(&mut self, gui: BuiltInUI, enabled: bool) {
        self.world
            .data_model
            .set_built_in_enabled(gui.value(), enabled);
    }

    pub fn built_in_enabled(&self, gui: BuiltInUI) -> bool {
        self.read().built_in_enabled(gui)
    }

    pub fn toggle_built_in(&mut self, gui: BuiltInUI) {
        self.world.toggle_ui(gui.name());
    }

    pub fn toggle_ui(&mut self, name: &str) {
        self.world.toggle_ui(name);
    }

    pub fn ui_toggles_since(&self, cursor: u64) -> (Vec<String>, u64) {
        let log = self.world.ui_toggles();
        (log.since(cursor).cloned().collect(), log.end())
    }

    pub fn screen_gui_mut(
        &mut self,
        handle: Handle<super::ScreenGui>,
    ) -> Result<ScreenGuiMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        Ok(ScreenGuiMut {
            world: self.world,
            id,
        })
    }

    pub fn create<T: Class, P: Class>(
        &mut self,
        parent: Handle<P>,
    ) -> Result<Handle<T>, WorldError> {
        let parent = super::handle::resolve(self.world, parent)?;
        let class = ClassId::from_name(T::NAME).ok_or(WorldError::Refused {
            operation: "create",
            reason: format!("{} is an abstract class", T::NAME),
        })?;
        let id = self
            .world
            .create_instance(class)
            .ok_or(WorldError::Refused {
                operation: "create",
                reason: format!("a {} cannot be created", T::NAME),
            })?;
        self.place_new(id, parent)?;
        Ok(Handle::new(self.id(), id))
    }

    pub fn gui<T: Class<Family = GuiObject>>(
        &self,
        handle: Handle<T>,
    ) -> Result<GuiRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        match &self.world.node(id).expect("resolved").component {
            InstanceComponent::GuiObject(gui) => Ok(GuiRef {
                gui,
                world: self.world,
                id,
            }),
            _ => Err(WorldError::Gone { class: T::NAME, id }),
        }
    }

    pub fn gui_mut<T: Class<Family = GuiObject>>(
        &mut self,
        handle: Handle<T>,
    ) -> Result<GuiMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        if !matches!(
            self.world.node(id).map(|node| &node.component),
            Some(InstanceComponent::GuiObject(_))
        ) {
            return Err(WorldError::Gone { class: T::NAME, id });
        }
        Ok(GuiMut {
            world: self.world,
            id,
        })
    }
}

super::engine_enum::engine_enum! {
    AutomaticSize = "AutomaticSize", crate::enums::AUTOMATIC_SIZES {
        None = 0,
        X = 1,
        Y = 2,
        XY = 3,
    }
}

super::engine_enum::engine_enum! {
    BorderMode = "BorderMode", crate::enums::BORDER_MODES {
        Outline = 0,
        Middle = 1,
        Inset = 2,
    }
}

super::engine_enum::engine_enum! {
    InputSink = "InputSink", crate::enums::INPUT_SINKS {
        None = 0,
        Activate = 1,
        All = 100,
    }
}

super::engine_enum::engine_enum! {
    SizeConstraint = "SizeConstraint", crate::enums::SIZE_CONSTRAINTS {
        RelativeXY = 0,
        RelativeXX = 1,
        RelativeYY = 2,
    }
}

super::engine_enum::engine_enum! {
    GuiLayout = "Layout", crate::enums::LAYOUT_MODES {
        Flow = 0,
        Free = 1,
    }
}

super::engine_enum::engine_enum! {
    GuiState = "GuiState", crate::enums::GUI_STATES {
        Idle = 0,
        Hover = 1,
        Press = 2,
        NonInteractable = 3,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerRadii(pub [f32; 4]);

fn stored_enum<E: super::EngineEnum>(stored: u8, fallback: E) -> E {
    E::from_value(u32::from(stored)).unwrap_or(fallback)
}

impl GuiRef<'_> {
    pub fn automatic_size(&self) -> AutomaticSize {
        stored_enum(self.gui.automatic_size, AutomaticSize::None)
    }
    pub fn border_mode(&self) -> BorderMode {
        stored_enum(self.gui.border_mode, BorderMode::Outline)
    }
    pub fn input_sink(&self) -> InputSink {
        stored_enum(self.gui.input_sink, InputSink::None)
    }
    pub fn size_constraint(&self) -> SizeConstraint {
        stored_enum(self.gui.size_constraint, SizeConstraint::RelativeXY)
    }
    pub fn layout(&self) -> GuiLayout {
        stored_enum(self.gui.layout.wire_value(), GuiLayout::Flow)
    }
    pub fn border_color(&self) -> Color {
        Color::from_array(self.gui.border_color)
    }
    pub fn grow(&self) -> f32 {
        self.gui.grow
    }
    pub fn corners(&self) -> CornerRadii {
        CornerRadii(self.gui.radii())
    }
    pub fn catches_pointer(&self) -> bool {
        self.gui.catches_pointer
    }
    pub fn opacity(&self) -> f32 {
        self.gui.opacity
    }
    pub fn rotation(&self) -> f32 {
        self.gui.rotation_degrees
    }
    pub fn skew(&self) -> Vec2 {
        Vec2::from_array(self.gui.skew)
    }
    fn neighbour(&self, id: Option<InstanceId>) -> Option<Handle<GuiObject>> {
        let id = id?;
        self.world
            .node(id)
            .map(|_| Handle::new(self.world.scene_id(), id))
    }
    pub fn focusable(&self) -> bool {
        self.gui.focus.focusable
    }
    fn access(&self) -> &crate::gui::access::GuiAccess {
        static NONE: crate::gui::access::GuiAccess = crate::gui::access::GuiAccess::NONE;
        self.gui.focus.access.as_deref().unwrap_or(&NONE)
    }
    pub fn accessible_name(&self) -> String {
        self.access().name.clone()
    }
    pub fn accessible_description(&self) -> String {
        self.access().description.clone()
    }
    pub fn accessible_text(&self) -> String {
        self.access().text.clone()
    }
    pub fn accessible_caret(&self) -> i32 {
        self.access().caret
    }
    pub fn accessible_role(&self) -> AccessibleRole {
        stored_enum(self.access().role.wire_value(), AccessibleRole::Auto)
    }
    pub fn accessible_hidden(&self) -> bool {
        self.access().hidden
    }
    pub fn accessible_checked(&self) -> AccessibleChecked {
        stored_enum(self.access().checked.wire_value(), AccessibleChecked::None)
    }
    pub fn accessible_expanded(&self) -> AccessibleExpanded {
        stored_enum(
            self.access().expanded.wire_value(),
            AccessibleExpanded::None,
        )
    }
    pub fn accessible_selected(&self) -> bool {
        self.access().selected
    }
    pub fn accessible_value(&self) -> f64 {
        self.access().value
    }
    pub fn accessible_min(&self) -> f64 {
        self.access().min
    }
    pub fn accessible_max(&self) -> f64 {
        self.access().max
    }
    pub fn focus_order(&self) -> i32 {
        self.gui.focus.order
    }
    pub fn focus_scope(&self) -> FocusScope {
        stored_enum(self.gui.focus.scope.wire_value(), FocusScope::None)
    }
    pub fn arrow_keys(&self) -> ArrowKeys {
        stored_enum(self.gui.focus.arrow_keys.wire_value(), ArrowKeys::None)
    }
    pub fn show_focus_ring(&self) -> bool {
        self.gui.focus.show_ring
    }
    pub fn next_focus_left(&self) -> Option<Handle<GuiObject>> {
        self.neighbour(self.gui.focus.neighbour(0))
    }
    pub fn next_focus_right(&self) -> Option<Handle<GuiObject>> {
        self.neighbour(self.gui.focus.neighbour(1))
    }
    pub fn next_focus_up(&self) -> Option<Handle<GuiObject>> {
        self.neighbour(self.gui.focus.neighbour(2))
    }
    pub fn next_focus_down(&self) -> Option<Handle<GuiObject>> {
        self.neighbour(self.gui.focus.neighbour(3))
    }
    pub fn focus_ring(&self) -> Option<Handle<GuiObject>> {
        self.neighbour(self.gui.focus.ring)
    }
    pub fn active_descendant(&self) -> Option<Handle<GuiObject>> {
        self.neighbour(self.gui.focus.active_descendant)
    }
}

fn replace<T: PartialEq>(slot: &mut T, value: T) -> bool {
    let changed = *slot != value;
    *slot = value;
    changed
}

impl GuiMut<'_> {
    fn edit_frame<T: PartialEq>(
        &mut self,
        member: &'static str,
        value: T,
        field: impl FnOnce(&mut GuiObjectComponent) -> &mut T,
    ) -> Result<(), WorldError> {
        let id = self.id;
        let changed = self
            .world
            .instances_mut()
            .edit_gui(id, |gui| replace(field(gui), value))
            .ok_or(WorldError::Gone {
                class: "GuiObject",
                id,
            })?;
        if changed {
            self.world.instances_mut().notify_changed(id, member);
        }
        Ok(())
    }

    fn edit_access(
        &mut self,
        member: &'static str,
        edit: impl FnOnce(&mut crate::gui::access::GuiAccess) -> bool,
    ) -> Result<(), WorldError> {
        let id = self.id;
        let changed = self
            .world
            .instances_mut()
            .edit_gui(id, |gui| {
                let access = gui.focus.access.get_or_insert_with(Box::default);
                let changed = edit(access);
                if access.is_default() {
                    gui.focus.access = None;
                }
                changed
            })
            .ok_or(WorldError::Gone {
                class: "GuiObject",
                id,
            })?;
        if changed {
            self.world.instances_mut().notify_changed(id, member);
        }
        Ok(())
    }

    fn gui_target(
        &self,
        member: &'static str,
        target: Option<Handle<GuiObject>>,
    ) -> Result<Option<InstanceId>, WorldError> {
        let Some(target) = target else {
            return Ok(None);
        };
        match self.world.node(target.id()).map(|node| &node.component) {
            Some(InstanceComponent::GuiObject(_)) => Ok(Some(target.id())),
            _ => Err(WorldError::Invalid {
                property: member,
                reason: "must be a GuiObject or nil".into(),
            }),
        }
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.frame", read = GuiRef)]
impl GuiMut<'_> {
    /// Whether it grows to fit what is in it.
    #[api(
        property = "AutomaticSize", get = automatic_size, ty = "Enum.AutomaticSize", replicate, changed,
        reflect = property("AutomaticSize", Variant::Enum(EnumValue { enum_name: "AutomaticSize", value: 0 }))
    )]
    pub fn set_automatic_size(&mut self, size: AutomaticSize) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.edit_frame("AutomaticSize", size.value() as u8, |gui| {
            &mut gui.automatic_size
        })
    }

    /// Where its border is drawn.
    #[api(
        property = "BorderMode", get = border_mode, ty = "Enum.BorderMode", replicate, changed,
        reflect = property("BorderMode", Variant::Enum(EnumValue { enum_name: "BorderMode", value: 0 }))
    )]
    pub fn set_border_mode(&mut self, mode: BorderMode) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.edit_frame("BorderMode", mode.value() as u8, |gui| &mut gui.border_mode)
    }

    /// What input it keeps from what is behind it.
    #[api(
        property = "InputSink", get = input_sink, ty = "Enum.InputSink", replicate, changed,
        reflect = property("InputSink", Variant::Enum(EnumValue { enum_name: "InputSink", value: 0 }))
    )]
    pub fn set_input_sink(&mut self, sink: InputSink) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.edit_frame("InputSink", sink.value() as u8, |gui| &mut gui.input_sink)
    }

    /// Which axes its scale is relative to.
    #[api(
        property = "SizeConstraint", get = size_constraint, ty = "Enum.SizeConstraint", replicate, changed,
        reflect = property("SizeConstraint", Variant::Enum(EnumValue { enum_name: "SizeConstraint", value: 0 }))
    )]
    pub fn set_size_constraint(&mut self, constraint: SizeConstraint) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.edit_frame("SizeConstraint", constraint.value() as u8, |gui| {
            &mut gui.size_constraint
        })
    }

    /// Whether it takes part in its parent's layout (Flow) or is placed by
    /// its own Position (Free).
    #[api(
        property = "Layout", get = layout, ty = "Enum.Layout", replicate, changed,
        reflect = property("Layout", Variant::Enum(EnumValue { enum_name: "Layout", value: 0 }))
    )]
    pub fn set_layout(&mut self, layout: GuiLayout) -> Result<(), WorldError> {
        use super::EngineEnum;
        let mode = crate::gui::LayoutMode::from_wire(layout.value() as u8)
            .unwrap_or(crate::gui::LayoutMode::Flow);
        self.edit_frame("Layout", mode, |gui| &mut gui.layout)
    }

    /// Its border's colour (each channel kept between 0 and 1).
    #[api(
        property = "BorderColor", get = border_color, replicate, changed,
        reflect = appearance("BorderColor", Variant::Color([27.0 / 255.0, 42.0 / 255.0, 53.0 / 255.0]))
    )]
    pub fn set_border_color(&mut self, color: Color) -> Result<(), WorldError> {
        let color = color.to_array().map(|channel| channel.clamp(0.0, 1.0));
        self.edit_frame("BorderColor", color, |gui| &mut gui.border_color)
    }

    /// How much of the free space in its parent's layout it takes (at least
    /// 0).
    #[api(
        property = "Grow", get = grow, replicate, changed,
        reflect = property("Grow", Variant::Float(0.0))
    )]
    pub fn set_grow(&mut self, grow: f32) -> Result<(), WorldError> {
        self.edit_frame("Grow", grow.max(0.0), |gui| &mut gui.grow)
    }

    /// Its corner radii, in pixels: one for all four, four in order (top
    /// left, top right, bottom right, bottom left) or by name; nil uses its
    /// corner radius for all four.
    #[api(
        property = "Corners", get = corners, ty = "{ number }", replicate, changed,
        reflect = appearance("Corners", Variant::Array(Vec::new()))
    )]
    pub fn set_corners(&mut self, corners: Option<CornerRadii>) -> Result<(), WorldError> {
        let radii = corners.map(|corners| corners.0.map(|radius| radius.max(0.0)));
        self.edit_frame("Corners", radii, |gui| &mut gui.corner_radii)
    }

    /// Whether it is hit-tested at all: when not, the pointer passes
    /// through it to what is behind.
    #[api(property = "CatchesPointer", get = catches_pointer, replicate, changed)]
    pub fn set_catches_pointer(&mut self, catches: bool) -> Result<(), WorldError> {
        self.set(GuiProperty::CatchesPointer(catches))
    }

    /// How opaque it and what is in it are (kept between 0 and 1).
    #[api(
        property = "Opacity", get = opacity, replicate, changed,
        reflect = appearance("Opacity", Variant::Float(1.0))
    )]
    pub fn set_opacity(&mut self, opacity: f32) -> Result<(), WorldError> {
        if !opacity.is_finite() {
            return Err(WorldError::Invalid {
                property: "Opacity",
                reason: "must be finite".into(),
            });
        }
        self.edit_frame("Opacity", opacity.clamp(0.0, 1.0), |gui| &mut gui.opacity)
    }

    /// How far it is turned about its centre, in degrees.
    #[api(
        property = "Rotation", get = rotation, replicate, changed,
        reflect = property("Rotation", Variant::Float(0.0))
    )]
    pub fn set_rotation(&mut self, degrees: f32) -> Result<(), WorldError> {
        if !degrees.is_finite() {
            return Err(WorldError::Invalid {
                property: "Rotation",
                reason: "must be finite".into(),
            });
        }
        self.edit_frame("Rotation", degrees, |gui| &mut gui.rotation_degrees)
    }

    /// How it is sheared on screen about its centre, along its own turned
    /// axes: X leans the top edge right by X times its height, Y drops the
    /// right edge by Y times its width. Its text and descendants shear with
    /// it and are hit where they are drawn; layout is unchanged.
    #[api(
        property = "Skew", get = skew, replicate, changed,
        reflect = property("Skew", Variant::Vector2([0.0, 0.0]))
    )]
    pub fn set_skew(&mut self, skew: Vec2) -> Result<(), WorldError> {
        if !skew.is_finite() {
            return Err(WorldError::Invalid {
                property: "Skew",
                reason: "must be finite".into(),
            });
        }
        self.edit_frame("Skew", skew.to_array(), |gui| &mut gui.skew)
    }
}

super::engine_enum::engine_enum! {
    AccessibleRole = "AccessibleRole", crate::enums::ACCESSIBLE_ROLES {
        Auto = 0,
        None = 1,
        Button = 2,
        CheckBox = 3,
        Switch = 4,
        RadioButton = 5,
        Tab = 6,
        TabList = 7,
        TabPanel = 8,
        List = 9,
        ListItem = 10,
        Tree = 11,
        TreeItem = 12,
        Grid = 13,
        GridCell = 14,
        Menu = 15,
        MenuBar = 16,
        MenuItem = 17,
        Toolbar = 18,
        Slider = 19,
        ComboBox = 20,
        TextInput = 21,
        Label = 22,
        Heading = 23,
        Image = 24,
        Link = 25,
        ProgressBar = 26,
        Group = 27,
        Region = 28,
        Dialog = 29,
        Status = 30,
        Splitter = 31,
    }
}

super::engine_enum::engine_enum! {
    AccessibleChecked = "AccessibleChecked", crate::enums::ACCESSIBLE_CHECKED {
        None = 0,
        Off = 1,
        On = 2,
        Mixed = 3,
    }
}

super::engine_enum::engine_enum! {
    AccessibleExpanded = "AccessibleExpanded", crate::enums::ACCESSIBLE_EXPANDED {
        None = 0,
        Collapsed = 1,
        Expanded = 2,
    }
}

super::engine_enum::engine_enum! {
    FocusScope = "FocusScope", crate::enums::FOCUS_SCOPES {
        None = 0,
        Group = 1,
        Trap = 2,
        Region = 3,
    }
}

super::engine_enum::engine_enum! {
    ArrowKeys = "ArrowKeys", crate::enums::ARROW_KEYS {
        None = 0,
        Horizontal = 1,
        Vertical = 2,
        Both = 3,
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.focus", read = GuiRef)]
impl GuiMut<'_> {
    /// Whether it can hold the keyboard focus (true for buttons and text
    /// boxes, false otherwise). A press focuses a focusable element that is
    /// not a button (a text box, a list, an editor); buttons are focused by
    /// the keyboard and gamepads only.
    #[api(
        property = "Focusable", get = focusable, replicate, changed,
        reflect = property("Focusable", Variant::Bool(false))
    )]
    pub fn set_focusable(&mut self, focusable: bool) -> Result<(), WorldError> {
        self.edit_frame("Focusable", focusable, |gui| &mut gui.focus.focusable)
    }

    /// Its place in the Tab order: positive values come first, lowest
    /// first; 0 follows reading order; below 0 Tab skips it (an arrow, a
    /// press or a script still focuses it).
    #[api(
        property = "FocusOrder", get = focus_order, replicate, changed,
        reflect = property("FocusOrder", Variant::Int(0))
    )]
    pub fn set_focus_order(&mut self, order: i32) -> Result<(), WorldError> {
        self.edit_frame("FocusOrder", order, |gui| &mut gui.focus.order)
    }

    /// What it does to the focus inside it: a Group is one Tab stop the
    /// arrows move inside, a Trap keeps Tab inside while it shows (and
    /// gives focus back when it goes), a Region is a landmark F6 steps to.
    #[api(
        property = "FocusScope", get = focus_scope, ty = "Enum.FocusScope", replicate, changed,
        reflect = property("FocusScope", Variant::Enum(EnumValue { enum_name: "FocusScope", value: 0 }))
    )]
    pub fn set_focus_scope(&mut self, scope: FocusScope) -> Result<(), WorldError> {
        use super::EngineEnum;
        let scope = crate::gui::focus::FocusScope::from_wire(scope.value() as u8);
        self.edit_frame("FocusScope", scope, |gui| &mut gui.focus.scope)
    }

    /// Which arrow keys move focus between a group's members:
    /// Horizontal, Vertical, or Both (to the nearest member that way).
    #[api(
        property = "ArrowKeys", get = arrow_keys, ty = "Enum.ArrowKeys", replicate, changed,
        reflect = property("ArrowKeys", Variant::Enum(EnumValue { enum_name: "ArrowKeys", value: 0 }))
    )]
    pub fn set_arrow_keys(&mut self, keys: ArrowKeys) -> Result<(), WorldError> {
        use super::EngineEnum;
        let keys = crate::gui::focus::ArrowKeys::from_wire(keys.value() as u8);
        self.edit_frame("ArrowKeys", keys, |gui| &mut gui.focus.arrow_keys)
    }

    /// Whether a ring shows round it while it has focus from the keyboard
    /// or a gamepad (its `FocusRing`, else the engine's).
    #[api(
        property = "ShowFocusRing", get = show_focus_ring, replicate, changed,
        reflect = property("ShowFocusRing", Variant::Bool(true))
    )]
    pub fn set_show_focus_ring(&mut self, shown: bool) -> Result<(), WorldError> {
        self.edit_frame("ShowFocusRing", shown, |gui| &mut gui.focus.show_ring)
    }

    /// Where Left (an arrow, the D-pad) goes from it, over the nearest
    /// element that way (or none).
    #[api(
        property = "NextFocusLeft", get = next_focus_left, replicate, changed,
        reflect = property("NextFocusLeft", Variant::Instance(None))
    )]
    pub fn set_next_focus_left(
        &mut self,
        target: Option<Handle<GuiObject>>,
    ) -> Result<(), WorldError> {
        let target = self.gui_target("NextFocusLeft", target)?;
        self.edit_frame("NextFocusLeft", target, |gui| gui.focus.neighbour_mut(0))
    }

    /// Where Right goes from it (or none: the nearest element that way).
    #[api(
        property = "NextFocusRight", get = next_focus_right, replicate, changed,
        reflect = property("NextFocusRight", Variant::Instance(None))
    )]
    pub fn set_next_focus_right(
        &mut self,
        target: Option<Handle<GuiObject>>,
    ) -> Result<(), WorldError> {
        let target = self.gui_target("NextFocusRight", target)?;
        self.edit_frame("NextFocusRight", target, |gui| gui.focus.neighbour_mut(1))
    }

    /// Where Up goes from it (or none: the nearest element that way).
    #[api(
        property = "NextFocusUp", get = next_focus_up, replicate, changed,
        reflect = property("NextFocusUp", Variant::Instance(None))
    )]
    pub fn set_next_focus_up(
        &mut self,
        target: Option<Handle<GuiObject>>,
    ) -> Result<(), WorldError> {
        let target = self.gui_target("NextFocusUp", target)?;
        self.edit_frame("NextFocusUp", target, |gui| gui.focus.neighbour_mut(2))
    }

    /// Where Down goes from it (or none: the nearest element that way).
    #[api(
        property = "NextFocusDown", get = next_focus_down, replicate, changed,
        reflect = property("NextFocusDown", Variant::Instance(None))
    )]
    pub fn set_next_focus_down(
        &mut self,
        target: Option<Handle<GuiObject>>,
    ) -> Result<(), WorldError> {
        let target = self.gui_target("NextFocusDown", target)?;
        self.edit_frame("NextFocusDown", target, |gui| gui.focus.neighbour_mut(3))
    }

    /// Drawn over it while it shows focus, in place of the engine's ring
    /// (or none).
    #[api(
        property = "FocusRing", get = focus_ring, replicate, changed,
        reflect = property("FocusRing", Variant::Instance(None))
    )]
    pub fn set_focus_ring(&mut self, target: Option<Handle<GuiObject>>) -> Result<(), WorldError> {
        let target = self.gui_target("FocusRing", target)?;
        self.edit_frame("FocusRing", target, |gui| &mut gui.focus.ring)
    }

    /// The item a list that keeps the focus itself shows as active (its
    /// rows are pooled, so focus stays on the list): the ring is drawn on
    /// it and screen readers hear it.
    #[api(
        property = "ActiveDescendant", get = active_descendant, replicate, changed,
        reflect = property("ActiveDescendant", Variant::Instance(None))
    )]
    pub fn set_active_descendant(
        &mut self,
        target: Option<Handle<GuiObject>>,
    ) -> Result<(), WorldError> {
        let target = self.gui_target("ActiveDescendant", target)?;
        self.edit_frame("ActiveDescendant", target, |gui| {
            &mut gui.focus.active_descendant
        })
    }

    /// What a screen reader calls it. Empty: its text, the labels inside
    /// it (a button), or its placeholder (a text box). Give every
    /// icon-only button one.
    #[api(
        property = "AccessibleName", get = accessible_name, replicate, changed,
        reflect = property("AccessibleName", Variant::String(String::new()))
    )]
    pub fn set_accessible_name(&mut self, name: String) -> Result<(), WorldError> {
        self.edit_access("AccessibleName", |access| replace(&mut access.name, name))
    }

    /// What a screen reader says after its name: what it does, its
    /// shortcut, the current line.
    #[api(
        property = "AccessibleDescription", get = accessible_description, replicate, changed,
        reflect = property("AccessibleDescription", Variant::String(String::new()))
    )]
    pub fn set_accessible_description(&mut self, description: String) -> Result<(), WorldError> {
        self.edit_access("AccessibleDescription", |access| {
            replace(&mut access.description, description)
        })
    }

    /// The whole text of a control that draws its own, such as a code
    /// editor: a screen reader reads it line by line and word by word, as
    /// it would a TextBox's. Set it only while `UI.ScreenReaderActive`.
    #[api(
        property = "AccessibleText", get = accessible_text, replicate, changed,
        reflect = property("AccessibleText", Variant::String(String::new()))
    )]
    pub fn set_accessible_text(&mut self, text: String) -> Result<(), WorldError> {
        self.edit_access("AccessibleText", |access| replace(&mut access.text, text))
    }

    /// Where the caret is in `AccessibleText`, in bytes from its start. A
    /// screen reader moving the caret writes it; the control follows.
    #[api(
        property = "AccessibleCaret", get = accessible_caret, replicate, changed,
        reflect = property("AccessibleCaret", Variant::Int(0))
    )]
    pub fn set_accessible_caret(&mut self, caret: i32) -> Result<(), WorldError> {
        self.edit_access("AccessibleCaret", |access| {
            replace(&mut access.caret, caret.max(0))
        })
    }

    /// What it is to assistive technology. Auto works it out: a button is
    /// a Button, a text box a TextInput, a label a Label, a trap a Dialog, a
    /// region a Region; a frame with nothing to say is left out and its
    /// children speak.
    #[api(
        property = "AccessibleRole", get = accessible_role, ty = "Enum.AccessibleRole", replicate, changed,
        reflect = property("AccessibleRole", Variant::Enum(EnumValue { enum_name: "AccessibleRole", value: 0 }))
    )]
    pub fn set_accessible_role(&mut self, role: AccessibleRole) -> Result<(), WorldError> {
        use super::EngineEnum;
        let role = crate::gui::access::AccessibleRole::from_wire(role.value() as u8);
        self.edit_access("AccessibleRole", |access| replace(&mut access.role, role))
    }

    /// Decoration: left out for assistive technology, with all it holds.
    #[api(
        property = "AccessibleHidden", get = accessible_hidden, replicate, changed,
        reflect = property("AccessibleHidden", Variant::Bool(false))
    )]
    pub fn set_accessible_hidden(&mut self, hidden: bool) -> Result<(), WorldError> {
        self.edit_access("AccessibleHidden", |access| {
            replace(&mut access.hidden, hidden)
        })
    }

    /// Whether it is on (a check box, a switch, a radio button, a menu
    /// item that checks); None when it does not check.
    #[api(
        property = "AccessibleChecked", get = accessible_checked, ty = "Enum.AccessibleChecked", replicate, changed,
        reflect = property("AccessibleChecked", Variant::Enum(EnumValue { enum_name: "AccessibleChecked", value: 0 }))
    )]
    pub fn set_accessible_checked(&mut self, checked: AccessibleChecked) -> Result<(), WorldError> {
        use super::EngineEnum;
        let checked = crate::gui::access::Checked::from_wire(checked.value() as u8);
        self.edit_access("AccessibleChecked", |access| {
            replace(&mut access.checked, checked)
        })
    }

    /// Whether it is open (a tree row, a combo box, a submenu); None when
    /// it does not open.
    #[api(
        property = "AccessibleExpanded", get = accessible_expanded, ty = "Enum.AccessibleExpanded", replicate, changed,
        reflect = property("AccessibleExpanded", Variant::Enum(EnumValue { enum_name: "AccessibleExpanded", value: 0 }))
    )]
    pub fn set_accessible_expanded(
        &mut self,
        expanded: AccessibleExpanded,
    ) -> Result<(), WorldError> {
        use super::EngineEnum;
        let expanded = crate::gui::access::Expanded::from_wire(expanded.value() as u8);
        self.edit_access("AccessibleExpanded", |access| {
            replace(&mut access.expanded, expanded)
        })
    }

    /// Whether it is the chosen one: a tab, a list or tree row, a cell.
    /// Tab entering a group goes to its selected or checked member first.
    #[api(
        property = "AccessibleSelected", get = accessible_selected, replicate, changed,
        reflect = property("AccessibleSelected", Variant::Bool(false))
    )]
    pub fn set_accessible_selected(&mut self, selected: bool) -> Result<(), WorldError> {
        self.edit_access("AccessibleSelected", |access| {
            replace(&mut access.selected, selected)
        })
    }

    /// A slider's or progress bar's value, between `AccessibleMin` and
    /// `AccessibleMax` (said only when the maximum is above the minimum).
    #[api(
        property = "AccessibleValue", get = accessible_value, replicate, changed,
        reflect = property("AccessibleValue", Variant::Float(0.0))
    )]
    pub fn set_accessible_value(&mut self, value: f64) -> Result<(), WorldError> {
        let value = finite("AccessibleValue", value)?;
        self.edit_access("AccessibleValue", |access| {
            replace(&mut access.value, value)
        })
    }

    /// The lowest `AccessibleValue`.
    #[api(
        property = "AccessibleMin", get = accessible_min, replicate, changed,
        reflect = property("AccessibleMin", Variant::Float(0.0))
    )]
    pub fn set_accessible_min(&mut self, min: f64) -> Result<(), WorldError> {
        let min = finite("AccessibleMin", min)?;
        self.edit_access("AccessibleMin", |access| replace(&mut access.min, min))
    }

    /// The highest `AccessibleValue`.
    #[api(
        property = "AccessibleMax", get = accessible_max, replicate, changed,
        reflect = property("AccessibleMax", Variant::Float(0.0))
    )]
    pub fn set_accessible_max(&mut self, max: f64) -> Result<(), WorldError> {
        let max = finite("AccessibleMax", max)?;
        self.edit_access("AccessibleMax", |access| replace(&mut access.max, max))
    }
}

pub struct GuiBaseRef<'w> {
    world: &'w World,
    id: InstanceId,
}

impl<'w> GuiBaseRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id) {
            Some(node) if node.class.is_a("GuiBase2d") => Ok(Self { world, id }),
            Some(node) => Err(WorldError::WrongClass {
                expected: "GuiBase2d",
                found: node.class.name(),
                id,
            }),
            None => Err(WorldError::Gone {
                class: "GuiBase2d",
                id,
            }),
        }
    }
}

pub struct GuiBaseMut<'w> {
    _world: std::marker::PhantomData<&'w mut World>,
}

impl<'w> GuiBaseMut<'w> {
    #[allow(dead_code)]
    pub(crate) fn unchecked(_: &'w mut World, _: InstanceId) -> Self {
        Self {
            _world: std::marker::PhantomData,
        }
    }
}

impl WorldRead<'_> {
    pub fn gui<T: Class<Family = GuiObject>>(
        &self,
        handle: Handle<T>,
    ) -> Result<GuiRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        GuiRef::of(self.world, id)
    }

    pub fn gui_base<C: Class>(&self, handle: Handle<C>) -> Result<GuiBaseRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        GuiBaseRef::of(self.world, id)
    }
}

#[asterune_macros::api(class = "GuiBase2d", family = "gui_base2d.geometry", read = GuiBaseRef)]
impl GuiBaseRef<'_> {
    /// Its top-left corner on screen, in pixels.
    #[api(
        property = "AbsolutePosition", read_only,
        reflect = property("AbsolutePosition", Variant::Vector2([0.0; 2])).in_category(PropertyCategory::State).read_only()
    )]
    pub fn absolute_position(&self) -> Vec2 {
        let (x, y, _, _, _) = self.world.gui_absolute_rect(self.id);
        Vec2::new(x, y)
    }

    /// Its size on screen, in pixels.
    #[api(
        property = "AbsoluteSize", read_only,
        reflect = property("AbsoluteSize", Variant::Vector2([0.0; 2])).in_category(PropertyCategory::State).read_only()
    )]
    pub fn absolute_size(&self) -> Vec2 {
        let (_, _, w, h, _) = self.world.gui_absolute_rect(self.id);
        Vec2::new(w, h)
    }

    /// How far it is turned on screen, its ancestors' turns included, in
    /// degrees.
    #[api(
        property = "AbsoluteRotation", read_only,
        reflect = property("AbsoluteRotation", Variant::Float(0.0)).in_category(PropertyCategory::State).read_only()
    )]
    pub fn absolute_rotation(&self) -> f32 {
        let (_, _, _, _, rotation) = self.world.gui_absolute_rect(self.id);
        rotation
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.state", read = GuiRef)]
impl GuiRef<'_> {
    /// How the pointer stands with it (NonInteractable when it does not
    /// answer).
    #[api(
        property = "GuiState", read_only, ty = "Enum.GuiState",
        reflect = property("GuiState", Variant::Enum(EnumValue { enum_name: "GuiState", value: 0 })).in_category(PropertyCategory::State).read_only()
    )]
    pub fn gui_state(&self) -> GuiState {
        if self.gui.interactable {
            stored_enum(self.gui.gui_state, GuiState::Idle)
        } else {
            GuiState::NonInteractable
        }
    }
}

super::engine_enum::engine_enum! {
    FontWeight = "FontWeight", crate::enums::FONT_WEIGHTS {
        Thin = 100,
        ExtraLight = 200,
        Light = 300,
        Regular = 400,
        Medium = 500,
        SemiBold = 600,
        Bold = 700,
        ExtraBold = 800,
        Heavy = 900,
    }
}

super::engine_enum::engine_enum! {
    FontStyle = "FontStyle", crate::enums::FONT_STYLES {
        Normal = 0,
        Italic = 1,
    }
}

super::engine_enum::engine_enum! {
    TextTruncate = "TextTruncate", crate::enums::TEXT_TRUNCATES {
        None = 0,
        AtEnd = 1,
        SplitWord = 2,
    }
}

pub use crate::gui::{TextXAlignment, TextYAlignment};

impl super::EngineEnum for TextXAlignment {
    const ENUM: &'static str = "TextXAlignment";

    fn items() -> &'static [(&'static str, u32)] {
        crate::enums::TEXT_X_ALIGNMENTS
    }

    fn from_value(value: u32) -> Option<Self> {
        Self::from_wire(value)
    }

    fn value(self) -> u32 {
        self.wire_value()
    }
}

impl super::EngineEnum for TextYAlignment {
    const ENUM: &'static str = "TextYAlignment";

    fn items() -> &'static [(&'static str, u32)] {
        crate::enums::TEXT_Y_ALIGNMENTS
    }

    fn from_value(value: u32) -> Option<Self> {
        Self::from_wire(value)
    }

    fn value(self) -> u32 {
        self.wire_value()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FontFace {
    Default,
    Asset(String),
    Font {
        family: String,
        weight: u32,
        italic: bool,
    },
}

fn caret_source(gui: &GuiObjectComponent) -> String {
    let Some(text) = gui.text.as_ref() else {
        return String::new();
    };
    match gui.text_box.as_ref() {
        Some(text_box) if text.caret_in_content(text_box) => text.content().as_str().to_owned(),
        _ => text.text.clone(),
    }
}

impl GuiRef<'_> {
    fn text_properties(&self) -> Option<&crate::gui::TextProperties> {
        self.gui.text.as_deref()
    }
    pub fn font_weight(&self) -> FontWeight {
        self.text_properties()
            .and_then(|text| FontWeight::from_value(text.font_weight))
            .unwrap_or(FontWeight::Regular)
    }
    pub fn font_style(&self) -> FontStyle {
        if self.text_properties().is_some_and(|text| text.font_italic) {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        }
    }
    pub fn font_face(&self) -> FontFace {
        let Some(text) = self.text_properties() else {
            return FontFace::Default;
        };
        FontFace::Font {
            family: if text.font_face.is_empty() {
                "Legacy".to_owned()
            } else {
                text.font_face.clone()
            },
            weight: text.font_weight,
            italic: text.font_italic,
        }
    }
    pub fn font_mono(&self) -> bool {
        self.text_properties().is_some_and(|text| text.font_mono)
    }
    pub fn rich_text(&self) -> bool {
        self.text_properties().is_some_and(|text| text.rich_text)
    }
    pub fn text_scaled(&self) -> bool {
        self.text_properties().is_some_and(|text| text.text_scaled)
    }
    pub fn text_transparency(&self) -> f32 {
        self.text_properties()
            .map_or(0.0, |text| text.text_transparency)
    }
    pub fn text_stroke_color(&self) -> Color {
        Color::from_array(
            self.text_properties()
                .map_or([0.0; 3], |text| text.text_stroke_color),
        )
    }
    pub fn text_stroke_transparency(&self) -> f32 {
        self.text_properties()
            .map_or(1.0, |text| text.text_stroke_transparency)
    }
    pub fn text_truncate(&self) -> TextTruncate {
        self.text_properties()
            .and_then(|text| TextTruncate::from_value(u32::from(text.text_truncate)))
            .unwrap_or(TextTruncate::None)
    }
    pub fn text_x_alignment(&self) -> TextXAlignment {
        self.text_properties()
            .map_or(TextXAlignment::Center, |text| text.text_x_alignment)
    }
    pub fn text_y_alignment(&self) -> TextYAlignment {
        self.text_properties()
            .map_or(TextYAlignment::Center, |text| text.text_y_alignment)
    }
    pub fn placeholder(&self) -> String {
        self.text_properties()
            .map_or_else(String::new, |text| text.placeholder.clone())
    }
    pub fn placeholder_color(&self) -> Color {
        Color::from_array(
            self.text_properties()
                .map_or([0.7; 3], |text| text.placeholder_color),
        )
    }
    fn text_box(&self) -> Option<&crate::gui::TextBoxProperties> {
        self.gui.text_box.as_ref()
    }
    pub fn clear_text_on_focus(&self) -> bool {
        self.text_box()
            .is_some_and(|text_box| text_box.clear_text_on_focus)
    }
    pub fn multi_line(&self) -> bool {
        self.text_box().is_some_and(|text_box| text_box.multi_line)
    }
    pub fn text_editable(&self) -> bool {
        self.text_box()
            .is_some_and(|text_box| text_box.text_editable)
    }
    pub fn cursor_position(&self) -> i64 {
        let Some(text_box) = self.text_box() else {
            return -1;
        };
        let source = caret_source(self.gui);
        let byte = crate::gui::clamp_text_index(&source, text_box.cursor_position);
        source[..byte].chars().count() as i64 + 1
    }
    pub fn selection_start(&self) -> i64 {
        let Some(start) = self
            .text_box()
            .and_then(|text_box| text_box.selection_start)
        else {
            return -1;
        };
        let source = caret_source(self.gui);
        let byte = crate::gui::clamp_text_index(&source, start);
        source[..byte].chars().count() as i64 + 1
    }
}

impl GuiMut<'_> {
    fn text_field<T: PartialEq>(
        &mut self,
        member: &'static str,
        value: T,
        field: impl FnOnce(&mut crate::gui::TextProperties) -> &mut T,
    ) -> Result<(), WorldError> {
        let id = self.id;
        let changed = self
            .world
            .instances_mut()
            .edit_gui(id, |gui| {
                let text = gui.text.as_deref_mut()?;
                let slot = field(text);
                let changed = *slot != value;
                *slot = value;
                Some(changed)
            })
            .ok_or(WorldError::Gone {
                class: "GuiObject",
                id,
            })?
            .ok_or(WorldError::Invalid {
                property: member,
                reason: "is a text element's".into(),
            })?;
        if changed {
            self.world.instances_mut().notify_changed(id, member);
        }
        Ok(())
    }

    fn text_box_field(
        &mut self,
        member: &'static str,
        change: impl FnOnce(&mut crate::gui::TextBoxProperties, &str),
    ) -> Result<(), WorldError> {
        let id = self.id;
        self.world
            .instances_mut()
            .edit_gui(id, |gui| {
                let source = caret_source(gui);
                let text_box = gui.text_box.as_mut()?;
                change(text_box, &source);
                Some(())
            })
            .ok_or(WorldError::Gone {
                class: "GuiObject",
                id,
            })?
            .ok_or(WorldError::Invalid {
                property: member,
                reason: "is a text box's".into(),
            })?;
        self.world.instances_mut().notify_changed(id, member);
        Ok(())
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.typography", read = GuiRef)]
impl GuiMut<'_> {
    /// How heavy its face is.
    #[api(
        property = "FontWeight", get = font_weight, ty = "Enum.FontWeight", replicate, changed,
        reflect = property("FontWeight", Variant::Enum(EnumValue { enum_name: "FontWeight", value: 400 }))
    )]
    pub fn set_font_weight(&mut self, weight: FontWeight) -> Result<(), WorldError> {
        self.text_field("FontWeight", weight.value(), |text| &mut text.font_weight)
    }

    /// Whether its face slants.
    #[api(
        property = "FontStyle", get = font_style, ty = "Enum.FontStyle", replicate, changed,
        reflect = property("FontStyle", Variant::Enum(EnumValue { enum_name: "FontStyle", value: 0 }))
    )]
    pub fn set_font_style(&mut self, style: FontStyle) -> Result<(), WorldError> {
        self.text_field("FontStyle", style == FontStyle::Italic, |text| {
            &mut text.font_italic
        })
    }

    /// The face it draws with: a Font (family, weight and style), a
    /// project font's content id, or nil for the engine's own face.
    #[api(
        property = "FontFace", get = font_face, ty = "Font", replicate, changed,
        reflect = property("FontFace", Variant::ContentId(String::new()))
    )]
    pub fn set_font_face(&mut self, face: FontFace) -> Result<(), WorldError> {
        let (family, style) = match face {
            FontFace::Default => (String::new(), None),
            FontFace::Asset(id) => (id, None),
            FontFace::Font {
                family,
                weight,
                italic,
            } => (
                if family == "Legacy" {
                    String::new()
                } else {
                    family
                },
                Some((weight, italic)),
            ),
        };
        self.text_field("FontFace", family, |text| &mut text.font_face)?;
        if let Some((weight, italic)) = style {
            self.text_field("FontFace", weight, |text| &mut text.font_weight)?;
            self.text_field("FontFace", italic, |text| &mut text.font_italic)?;
        }
        Ok(())
    }

    /// Whether it draws in the engine's monospaced face.
    #[api(property = "FontMono", get = font_mono, replicate, changed)]
    pub fn set_font_mono(&mut self, mono: bool) -> Result<(), WorldError> {
        self.text_field("FontMono", mono, |text| &mut text.font_mono)
    }

    /// Whether its text is read as rich text: tags for colour, weight,
    /// links (`<a href>`) and inline pictures (`<img src="…" width="16"
    /// height="1.2em" rect="x,y,w,h" color="#fff" alt="…"/>`, any Image
    /// source; 1em square unless sized, read and copied as its `alt`).
    #[api(property = "RichText", get = rich_text, replicate, changed)]
    pub fn set_rich_text(&mut self, rich: bool) -> Result<(), WorldError> {
        self.text_field("RichText", rich, |text| &mut text.rich_text)
    }

    /// Whether its text grows or shrinks to fill it.
    #[api(property = "TextScaled", get = text_scaled, replicate, changed)]
    pub fn set_text_scaled(&mut self, scaled: bool) -> Result<(), WorldError> {
        self.text_field("TextScaled", scaled, |text| &mut text.text_scaled)
    }

    /// How see-through its text is (kept between 0 and 1).
    #[api(
        property = "TextTransparency", get = text_transparency, replicate, changed,
        reflect = appearance("TextTransparency", Variant::Float(0.0))
    )]
    pub fn set_text_transparency(&mut self, transparency: f32) -> Result<(), WorldError> {
        self.text_field("TextTransparency", transparency.clamp(0.0, 1.0), |text| {
            &mut text.text_transparency
        })
    }

    /// Its text's outline colour (each channel kept between 0 and 1).
    #[api(
        property = "TextStrokeColor", get = text_stroke_color, replicate, changed,
        reflect = appearance("TextStrokeColor", Variant::Color([0.0, 0.0, 0.0]))
    )]
    pub fn set_text_stroke_color(&mut self, color: Color) -> Result<(), WorldError> {
        let color = color.to_array().map(|channel| channel.clamp(0.0, 1.0));
        self.text_field("TextStrokeColor", color, |text| &mut text.text_stroke_color)
    }

    /// How see-through its text's outline is (kept between 0 and 1).
    #[api(
        property = "TextStrokeTransparency", get = text_stroke_transparency, replicate, changed,
        reflect = appearance("TextStrokeTransparency", Variant::Float(1.0))
    )]
    pub fn set_text_stroke_transparency(&mut self, transparency: f32) -> Result<(), WorldError> {
        self.text_field(
            "TextStrokeTransparency",
            transparency.clamp(0.0, 1.0),
            |text| &mut text.text_stroke_transparency,
        )
    }

    /// How its text is cut when it does not fit.
    #[api(property = "TextTruncate", get = text_truncate, ty = "EnumItem", replicate, changed)]
    pub fn set_text_truncate(&mut self, truncate: TextTruncate) -> Result<(), WorldError> {
        self.text_field("TextTruncate", truncate.value() as u8, |text| {
            &mut text.text_truncate
        })
    }

    /// Which side its lines keep to.
    #[api(
        property = "TextXAlignment", get = text_x_alignment, ty = "Enum.TextXAlignment", replicate, changed,
        reflect = property("TextXAlignment", Variant::Enum(EnumValue { enum_name: "TextXAlignment", value: 2 }))
    )]
    pub fn set_text_x_alignment(&mut self, alignment: TextXAlignment) -> Result<(), WorldError> {
        self.text_field("TextXAlignment", alignment, |text| {
            &mut text.text_x_alignment
        })
    }

    /// Where its lines sit vertically.
    #[api(
        property = "TextYAlignment", get = text_y_alignment, ty = "Enum.TextYAlignment", replicate, changed,
        reflect = property("TextYAlignment", Variant::Enum(EnumValue { enum_name: "TextYAlignment", value: 1 }))
    )]
    pub fn set_text_y_alignment(&mut self, alignment: TextYAlignment) -> Result<(), WorldError> {
        self.text_field("TextYAlignment", alignment, |text| {
            &mut text.text_y_alignment
        })
    }
}

#[asterune_macros::api(class = "GuiObject", family = "gui_object.text_layout", read = GuiRef)]
impl GuiRef<'_> {
    /// The text it shows: rich text's tags taken out, cut at
    /// MaxVisibleGraphemes.
    #[api(property = "ContentText", read_only)]
    pub fn content_text(&self) -> String {
        let Some(text) = self.text_properties() else {
            return String::new();
        };
        let content = text.content();
        let shown = match usize::try_from(text.max_visible_graphemes) {
            Ok(limit) => crate::text_metrics::grapheme_prefix(content.as_str(), limit),
            Err(_) => content.as_str().len(),
        };
        match content.rich() {
            Some(rich) => rich.plain_until(shown).into_owned(),
            None => content.as_str()[..shown].to_owned(),
        }
    }

    /// The size its text takes, in pixels.
    #[api(property = "TextBounds", read_only)]
    pub fn text_bounds(&self) -> Vec2 {
        Vec2::from_array(self.measured_text())
    }

    /// Whether its text fits inside it.
    #[api(property = "TextFits", read_only)]
    pub fn text_fits(&self) -> bool {
        let [width, height] = self.measured_text();
        let [w, h] = self.text_room();
        width <= w && height <= h
    }
}

impl GuiRef<'_> {
    fn text_room(&self) -> [f32; 2] {
        let (x, y, w, h, _) = self.world.gui_absolute_rect(self.id);
        let [left, top, right, bottom] = crate::gui::own_padding(
            self.world.instances(),
            self.id,
            crate::gui::GuiClipRect { x, y, w, h },
        );
        [(w - left - right).max(0.0), (h - top - bottom).max(0.0)]
    }

    fn measured_text(&self) -> [f32; 2] {
        let Some(text) = self.text_properties() else {
            return [0.0; 2];
        };
        let [width, height] = self.text_room();
        if text.text_scaled {
            return [width, height];
        }
        let max_width = if text.text_wrapped {
            width
        } else {
            f32::INFINITY
        };
        crate::text_metrics::measure_properties(text, max_width)
    }
}

#[asterune_macros::api(class = "TextBox", family = "text_box.editing", read = GuiRef)]
impl GuiMut<'_> {
    /// Whether it empties when it gets the keyboard.
    #[api(
        property = "ClearTextOnFocus", get = clear_text_on_focus, replicate, changed,
        reflect = property("ClearTextOnFocus", Variant::Bool(true))
    )]
    pub fn set_clear_text_on_focus(&mut self, clear: bool) -> Result<(), WorldError> {
        self.text_box_field("ClearTextOnFocus", |text_box, _| {
            text_box.clear_text_on_focus = clear
        })
    }

    /// Whether it takes more than one line.
    #[api(
        property = "MultiLine", get = multi_line, replicate, changed,
        reflect = property("MultiLine", Variant::Bool(false))
    )]
    pub fn set_multi_line(&mut self, multi_line: bool) -> Result<(), WorldError> {
        self.text_box_field("MultiLine", |text_box, _| text_box.multi_line = multi_line)
    }

    /// Whether it can be typed into.
    #[api(
        property = "TextEditable", get = text_editable, replicate, changed,
        reflect = property("TextEditable", Variant::Bool(true))
    )]
    pub fn set_text_editable(&mut self, editable: bool) -> Result<(), WorldError> {
        self.text_box_field("TextEditable", |text_box, _| {
            text_box.text_editable = editable
        })
    }

    /// What it shows while it is empty (at most 1024 characters).
    #[api(property = "Placeholder", get = placeholder, replicate, changed)]
    pub fn set_placeholder(&mut self, text: String) -> Result<(), WorldError> {
        let text: String = text.chars().take(1024).collect();
        self.text_field("Placeholder", text, |properties| {
            &mut properties.placeholder
        })
    }

    /// The colour of what it shows while it is empty (each channel kept
    /// between 0 and 1).
    #[api(property = "PlaceholderColor", get = placeholder_color, replicate, changed)]
    pub fn set_placeholder_color(&mut self, color: Color) -> Result<(), WorldError> {
        let color = color.to_array().map(|channel| channel.clamp(0.0, 1.0));
        self.text_field("PlaceholderColor", color, |text| {
            &mut text.placeholder_color
        })
    }

    /// Where its caret is: a character position from 1 (kept within its
    /// text).
    #[api(property = "CursorPosition", get = cursor_position, ty = "number", replicate, changed)]
    pub fn set_cursor_position(&mut self, position: i64) -> Result<(), WorldError> {
        self.text_box_field("CursorPosition", |text_box, source| {
            let wanted = (position.max(1) - 1) as usize;
            text_box.cursor_position = source
                .char_indices()
                .nth(wanted)
                .map_or(source.len(), |(at, _)| at);
        })
    }

    /// Where its selection starts (a character position from 1), or -1 for
    /// none.
    #[api(property = "SelectionStart", get = selection_start, ty = "number", replicate, changed)]
    pub fn set_selection_start(&mut self, position: i64) -> Result<(), WorldError> {
        self.text_box_field("SelectionStart", |text_box, source| {
            text_box.selection_start = (position >= 0).then(|| {
                let wanted = (position.max(1) - 1) as usize;
                source
                    .char_indices()
                    .nth(wanted)
                    .map_or(source.len(), |(at, _)| at)
            });
        })
    }

    /// Gives it the keyboard: the GUI host acts on it next frame, and it
    /// hears `Focused`.
    #[api(method = "CaptureFocus", returns = "", parallel = "SerialOnly", reflect = method("CaptureFocus"))]
    pub fn capture_focus(&mut self) -> Result<(), WorldError> {
        self.set_focused(true)
    }

    /// Takes the keyboard from it: it hears `FocusLost`.
    #[api(method = "ReleaseFocus", returns = "", parallel = "SerialOnly", reflect = method("ReleaseFocus"))]
    pub fn release_focus(&mut self) -> Result<(), WorldError> {
        self.set_focused(false)
    }
}

#[asterune_macros::api(class = "TextBox", family = "text_box.selection", read = GuiRef)]
impl GuiRef<'_> {
    /// The text it has selected (empty when nothing is).
    #[api(property = "SelectedText", read_only)]
    pub fn selected_text(&self) -> String {
        let Some(text_box) = self.text_box() else {
            return String::new();
        };
        let source = caret_source(self.gui);
        crate::gui::text_edit_selection(&source, text_box)
            .unwrap_or_default()
            .to_owned()
    }
}
