use crate::gui::GuiObjectComponent;
use crate::instance::InstanceId;
use crate::reflection::UDimValue;
use crate::world::model::World;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UDim2 {
    pub x_scale: f32,
    pub x_offset: i32,
    pub y_scale: f32,
    pub y_offset: i32,
}

impl UDim2 {
    pub const fn new(x_scale: f32, x_offset: i32, y_scale: f32, y_offset: i32) -> Self {
        Self {
            x_scale,
            x_offset,
            y_scale,
            y_offset,
        }
    }

    pub const fn from_scale(x: f32, y: f32) -> Self {
        Self::new(x, 0, y, 0)
    }

    pub const fn from_offset(x: i32, y: i32) -> Self {
        Self::new(0.0, x, 0.0, y)
    }

    pub(crate) fn to_values(self) -> [UDimValue; 2] {
        [
            UDimValue {
                scale: self.x_scale,
                offset: self.x_offset,
            },
            UDimValue {
                scale: self.y_scale,
                offset: self.y_offset,
            },
        ]
    }

    pub(crate) fn from_values(values: [UDimValue; 2]) -> Self {
        Self::new(
            values[0].scale,
            values[0].offset,
            values[1].scale,
            values[1].offset,
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum GuiProperty {
    Size(UDim2),
    Position(UDim2),
    AnchorPoint([f32; 2]),
    BackgroundColor([f32; 3]),
    BackgroundTransparency(f32),
    Visible(bool),
    Text(String),
    TextColor([f32; 3]),
    TextSize(f32),
    TextXAlignment(crate::gui::TextXAlignment),
    ZIndex(i32),
    LayoutOrder(i32),
    CornerRadius(f32),
    Active(bool),
    CatchesPointer(bool),
    ClipsDescendants(bool),
    Draggable(bool),
    Interactable(bool),
    AutoButtonColor(bool),
    Modal(bool),
    BorderSizePixel(i32),
    TextWrapped(bool),
    LineHeight(f32),
    LetterSpacing(f32),
    MaxVisibleGraphemes(i64),
    Image(String),
    ImageColor([f32; 3]),
    ImageTransparency(f32),
    ImageRectOffset([f32; 2]),
    ImageRectSize([f32; 2]),
    ScaleType(u32),
    SliceScale(f32),
    ResampleMode(u8),
    TileSize([UDimValue; 2]),
    SliceCenter([f32; 4]),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuiEditError {
    NotGui,
    NotAMember(&'static str),
    NotFinite(&'static str),
}

impl std::fmt::Display for GuiEditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotGui => f.write_str("the instance is not a live GUI element"),
            Self::NotAMember(property) => write!(f, "{property} is not a member of this element"),
            Self::NotFinite(property) => write!(f, "{property} must be finite"),
        }
    }
}

impl std::error::Error for GuiEditError {}

fn finite(name: &'static str, value: f32) -> Result<f32, GuiEditError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(GuiEditError::NotFinite(name))
    }
}

fn clamp_color(color: [f32; 3]) -> [f32; 3] {
    color.map(|channel| {
        if channel.is_finite() {
            channel.clamp(0.0, 1.0)
        } else {
            0.0
        }
    })
}

impl GuiProperty {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Size(_) => "Size",
            Self::Position(_) => "Position",
            Self::AnchorPoint(_) => "AnchorPoint",
            Self::BackgroundColor(_) => "BackgroundColor",
            Self::BackgroundTransparency(_) => "BackgroundTransparency",
            Self::Visible(_) => "Visible",
            Self::Text(_) => "Text",
            Self::TextColor(_) => "TextColor",
            Self::TextSize(_) => "TextSize",
            Self::TextXAlignment(_) => "TextXAlignment",
            Self::ZIndex(_) => "ZIndex",
            Self::LayoutOrder(_) => "LayoutOrder",
            Self::CornerRadius(_) => "CornerRadius",
            Self::Active(_) => "Active",
            Self::CatchesPointer(_) => "CatchesPointer",
            Self::ClipsDescendants(_) => "ClipsDescendants",
            Self::Draggable(_) => "Draggable",
            Self::Interactable(_) => "Interactable",
            Self::AutoButtonColor(_) => "AutoButtonColor",
            Self::Modal(_) => "Modal",
            Self::BorderSizePixel(_) => "BorderSizePixel",
            Self::TextWrapped(_) => "TextWrapped",
            Self::LineHeight(_) => "LineHeight",
            Self::LetterSpacing(_) => "LetterSpacing",
            Self::MaxVisibleGraphemes(_) => "MaxVisibleGraphemes",
            Self::Image(_) => "Image",
            Self::ImageColor(_) => "ImageColor",
            Self::ImageTransparency(_) => "ImageTransparency",
            Self::ImageRectOffset(_) => "ImageRectOffset",
            Self::ImageRectSize(_) => "ImageRectSize",
            Self::ScaleType(_) => "ScaleType",
            Self::SliceScale(_) => "SliceScale",
            Self::ResampleMode(_) => "ResampleMode",
            Self::TileSize(_) => "TileSize",
            Self::SliceCenter(_) => "SliceCenter",
        }
    }

    pub fn apply(self, gui: &mut GuiObjectComponent) -> Result<(), GuiEditError> {
        let name = self.name();
        match self {
            Self::Size(size) => gui.size = size.to_values(),
            Self::Position(position) => gui.position = position.to_values(),
            Self::AnchorPoint(point) => {
                if !point.iter().all(|value| value.is_finite()) {
                    return Err(GuiEditError::NotFinite(name));
                }
                gui.anchor_point = point.map(|value| value.clamp(0.0, 1.0));
            }
            Self::BackgroundColor(color) => gui.background_color = clamp_color(color),
            Self::BackgroundTransparency(value) => {
                if !value.is_finite() {
                    return Err(GuiEditError::NotFinite(name));
                }
                gui.background_transparency = value.clamp(0.0, 1.0);
            }
            Self::Visible(visible) => gui.visible = visible,
            Self::Text(text) => {
                gui.text
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .text = crate::gui::limit_text(text);
            }
            Self::TextColor(color) => {
                gui.text
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .text_color = clamp_color(color);
            }
            Self::TextSize(size) => {
                if !size.is_finite() {
                    return Err(GuiEditError::NotFinite(name));
                }
                let text = gui.text.as_mut().ok_or(GuiEditError::NotAMember(name))?;
                text.text_size = size.clamp(1.0, 100.0);
                text.font_size = text.text_size.round().clamp(1.0, 512.0) as u16;
            }
            Self::TextXAlignment(alignment) => {
                gui.text
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .text_x_alignment = alignment;
            }
            Self::ZIndex(z) => gui.z_index = z.clamp(1, 100),
            Self::LayoutOrder(order) => gui.layout_order = order,
            Self::CornerRadius(radius) => {
                if !radius.is_finite() {
                    return Err(GuiEditError::NotFinite(name));
                }
                gui.corner_radius = radius.max(0.0);
            }
            Self::Active(active) => gui.active = active,
            Self::CatchesPointer(catches) => gui.catches_pointer = catches,
            Self::ClipsDescendants(clips) => gui.clips_descendants = clips,
            Self::Draggable(draggable) => gui.draggable = draggable,
            Self::Interactable(interactable) => {
                gui.interactable = interactable;
                gui.gui_state = if interactable { 0 } else { 3 };
            }
            Self::AutoButtonColor(auto) => {
                gui.button
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .auto_button_color = auto;
            }
            Self::Modal(modal) => {
                gui.button
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .modal = modal;
            }
            Self::BorderSizePixel(size) => gui.border_size_pixel = size.max(0),
            Self::TextWrapped(wrapped) => {
                gui.text
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .text_wrapped = wrapped;
            }
            Self::LineHeight(height) => {
                if !height.is_finite() {
                    return Err(GuiEditError::NotFinite(name));
                }
                gui.text
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .line_height = height.clamp(1.0, 3.0);
            }
            Self::LetterSpacing(spacing) => {
                if !spacing.is_finite() {
                    return Err(GuiEditError::NotFinite(name));
                }
                gui.text
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .letter_spacing = spacing.clamp(-8.0, 32.0);
            }
            Self::MaxVisibleGraphemes(count) => {
                gui.text
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .max_visible_graphemes = if count < 0 {
                    -1
                } else {
                    count.min(i64::from(i32::MAX)) as i32
                };
            }
            Self::Image(image) => {
                gui.image
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .image = image;
            }
            Self::ImageColor(color) => {
                gui.image
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .image_color = clamp_color(color);
            }
            Self::ImageTransparency(value) => {
                let image = gui.image.as_mut().ok_or(GuiEditError::NotAMember(name))?;
                image.image_transparency = finite(name, value)?.clamp(0.0, 1.0);
            }
            Self::ImageRectOffset(value) => {
                let image = gui.image.as_mut().ok_or(GuiEditError::NotAMember(name))?;
                image.image_rect_offset = value.map(|axis| axis.max(0.0));
            }
            Self::ImageRectSize(value) => {
                let image = gui.image.as_mut().ok_or(GuiEditError::NotAMember(name))?;
                image.image_rect_size = value.map(|axis| axis.max(0.0));
            }
            Self::ScaleType(value) => {
                gui.image
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .scale_type = value.min(4);
            }
            Self::SliceScale(value) => {
                let image = gui.image.as_mut().ok_or(GuiEditError::NotAMember(name))?;
                image.slice_scale = finite(name, value)?.clamp(0.0, 16.0);
            }
            Self::ResampleMode(value) => {
                gui.image
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .resample_mode = value.min(1);
            }
            Self::TileSize(value) => {
                gui.image
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .tile_size = value;
            }
            Self::SliceCenter(value) => {
                gui.image
                    .as_mut()
                    .ok_or(GuiEditError::NotAMember(name))?
                    .slice_center = value.map(|edge| edge.max(0.0));
            }
        }
        Ok(())
    }
}

impl World {
    pub fn set_gui(&mut self, id: InstanceId, property: GuiProperty) -> Result<(), GuiEditError> {
        let name = property.name();
        let before = self.instances().event_count();
        self.instances_mut()
            .edit_gui(id, |gui| property.apply(gui))
            .ok_or(GuiEditError::NotGui)??;
        let instances = self.instances_mut();
        if !instances.changed_since(before, id, name) {
            instances.notify_changed(id, name);
        }
        Ok(())
    }
}

impl World {
    pub fn gui_content_size(&self, element: InstanceId) -> (f32, f32) {
        let arena = self.instances();
        if arena.get(element).is_none() {
            return (0.0, 0.0);
        }
        let parent = element;
        let mut cursor = Some(parent);
        let mut root = None;
        while let Some(current) = cursor {
            let Some(node) = arena.get(current) else {
                break;
            };
            if node.class == crate::instance::ClassId::ScreenGui {
                root = Some(current);
                break;
            }
            cursor = node.parent;
        }
        let Some(root) = root else {
            return (0.0, 0.0);
        };
        let children: std::collections::HashSet<InstanceId> =
            arena.child_ids(parent).iter().copied().collect();
        let (viewport, inset) = self.gui_viewport();
        let mut low = [f32::INFINITY; 2];
        let mut high = [f32::NEG_INFINITY; 2];
        for rect in crate::gui::resolve_gui_layout(arena, root, viewport, inset) {
            if !rect.visible || !children.contains(&rect.instance_id) {
                continue;
            }
            low = [low[0].min(rect.x), low[1].min(rect.y)];
            high = [high[0].max(rect.x + rect.w), high[1].max(rect.y + rect.h)];
        }
        if low[0] > high[0] {
            return (0.0, 0.0);
        }
        (high[0] - low[0], high[1] - low[1])
    }

    pub fn gui_absolute_rect(&self, id: InstanceId) -> (f32, f32, f32, f32, f32) {
        let Some(node) = self.node(id) else {
            return (0.0, 0.0, 0.0, 0.0, 0.0);
        };
        let (viewport, inset) = self.gui_viewport();
        if node.class == crate::instance::ClassId::ScreenGui {
            let (left, top, right, bottom) = inset;
            let width = (viewport.0 as f32 - left - right).max(0.0);
            let height = (viewport.1 as f32 - top - bottom).max(0.0);
            return (left, top, width, height, 0.0);
        }
        let mut cursor = Some(id);
        let mut root = None;
        while let Some(current) = cursor {
            let Some(node) = self.node(current) else {
                break;
            };
            if node.class == crate::instance::ClassId::ScreenGui {
                root = Some(current);
                break;
            }
            cursor = node.parent;
        }
        let arena = self.instances();
        root.and_then(|root| {
            let (canvas, enabled) = crate::gui::screen_canvas(arena, root, viewport, inset)?;
            crate::gui::resolve_gui_layout_rect(arena, root, canvas, enabled, id)
        })
        .map_or((0.0, 0.0, 0.0, 0.0, 0.0), |layout| {
            (
                layout.x,
                layout.y,
                layout.w,
                layout.h,
                layout.rotation_degrees,
            )
        })
    }
}
