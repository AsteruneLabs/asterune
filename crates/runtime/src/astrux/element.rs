use std::any::{Any, TypeId};
use std::marker::PhantomData;
use std::sync::Arc;

use glam::Vec2;

use super::hooks::{Cx, ElementRef, Event};
use super::value::{IntoVariant, enum_item, udim};
use crate::gui::TextXAlignment;
use crate::instance::InstanceId;
use crate::native::GuiEventKind;
use crate::reflection::Variant;
use crate::world::{UDim2, World};
use crate::world_api::{
    AutomaticSize, Color, FontWeight, GuiLayout, GuiMut, ScrollingFrameMut, TextTruncate,
    TextYAlignment, WorldError,
};

#[derive(Clone)]
pub struct El(pub(super) Arc<Node>);

#[derive(Clone)]
pub(super) struct Node {
    pub(super) key: Option<String>,
    pub(super) kind: Kind,
}

#[derive(Clone)]
pub(super) enum Kind {
    Empty,
    Host(Host),
    Component(Arc<dyn AnyComponent>),
    Fragment(Vec<El>),
    Provider(Context, Vec<El>),
}

#[derive(Clone)]
pub(super) struct Context {
    pub(super) type_id: TypeId,
    pub(super) name: &'static str,
    pub(super) value: Arc<dyn Any + Send + Sync>,
}

#[derive(Clone)]
pub(super) struct Host {
    pub(super) class: &'static str,
    pub(super) name: Option<String>,
    pub(super) props: Vec<Prop>,
    pub(super) handlers: Vec<Handler>,
    pub(super) observers: Vec<Observer>,
    pub(super) element_ref: Option<ElementRef>,
    pub(super) children: Vec<El>,
}

pub(super) type HandlerFn =
    Arc<dyn Fn(&mut Event<'_, '_>) -> crate::native::Result + Send + Sync + 'static>;

#[derive(Clone)]
pub(super) struct Handler {
    pub(super) kind: GuiEventKind,
    pub(super) run: HandlerFn,
}

#[derive(Clone)]
pub(super) struct Observer {
    pub(super) property: String,
    pub(super) run: HandlerFn,
}

pub trait HandlerResult {
    fn into_result(self) -> crate::native::Result;
}

impl HandlerResult for () {
    fn into_result(self) -> crate::native::Result {
        Ok(())
    }
}

impl<E: Into<crate::native::Error>> HandlerResult for Result<(), E> {
    fn into_result(self) -> crate::native::Result {
        self.map_err(Into::into)
    }
}

fn handler<R: HandlerResult>(
    run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
) -> HandlerFn {
    Arc::new(move |event| run(event).into_result())
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Prop {
    Size(UDim2),
    Position(UDim2),
    AnchorPoint(Vec2),
    BackgroundColor(Color),
    BackgroundTransparency(f32),
    Opacity(f32),
    Visible(bool),
    Active(bool),
    ZIndex(i32),
    LayoutOrder(i32),
    CornerRadius(f32),
    BorderSizePixel(i32),
    Text(String),
    TextColor(Color),
    TextSize(f32),
    TextXAlignment(TextXAlignment),
    TextWrapped(bool),
    TextTruncate(TextTruncate),
    AutomaticSize(AutomaticSize),
    Layout(GuiLayout),
    Grow(f32),
    FontWeight(FontWeight),
    TextYAlignment(TextYAlignment),
    TextTransparency(f32),
    ImageTransparency(f32),
    Rotation(f32),
    RichText(bool),
    Placeholder(String),
    Image(String),
    ImageColor(Color),
    CatchesPointer(bool),
    ClipsDescendants(bool),
    Interactable(bool),
    AutoButtonColor(bool),
    Modal(bool),
    ScrollBarColor(Color),
    ScrollBarOpacity(f32),
    Named(String, Variant),
}

impl Prop {
    pub(super) fn name(&self) -> &str {
        match self {
            Self::Size(_) => "Size",
            Self::Position(_) => "Position",
            Self::AnchorPoint(_) => "AnchorPoint",
            Self::BackgroundColor(_) => "BackgroundColor",
            Self::BackgroundTransparency(_) => "BackgroundTransparency",
            Self::Opacity(_) => "Opacity",
            Self::Visible(_) => "Visible",
            Self::Active(_) => "Active",
            Self::ZIndex(_) => "ZIndex",
            Self::LayoutOrder(_) => "LayoutOrder",
            Self::CornerRadius(_) => "CornerRadius",
            Self::BorderSizePixel(_) => "BorderSizePixel",
            Self::Text(_) => "Text",
            Self::TextColor(_) => "TextColor",
            Self::TextSize(_) => "TextSize",
            Self::TextXAlignment(_) => "TextXAlignment",
            Self::TextWrapped(_) => "TextWrapped",
            Self::TextTruncate(_) => "TextTruncate",
            Self::AutomaticSize(_) => "AutomaticSize",
            Self::Layout(_) => "Layout",
            Self::Grow(_) => "Grow",
            Self::FontWeight(_) => "FontWeight",
            Self::TextYAlignment(_) => "TextYAlignment",
            Self::TextTransparency(_) => "TextTransparency",
            Self::ImageTransparency(_) => "ImageTransparency",
            Self::Rotation(_) => "Rotation",
            Self::RichText(_) => "RichText",
            Self::Placeholder(_) => "PlaceholderText",
            Self::Image(_) => "Image",
            Self::ImageColor(_) => "ImageColor",
            Self::CatchesPointer(_) => "CatchesPointer",
            Self::ClipsDescendants(_) => "ClipsDescendants",
            Self::Interactable(_) => "Interactable",
            Self::AutoButtonColor(_) => "AutoButtonColor",
            Self::Modal(_) => "Modal",
            Self::ScrollBarColor(_) => "ScrollBarColor",
            Self::ScrollBarOpacity(_) => "ScrollBarOpacity",
            Self::Named(name, _) => name,
        }
    }

    pub(super) fn apply(&self, world: &mut World, id: InstanceId) -> Result<(), WorldError> {
        let mut gui = GuiMut::unchecked(world, id);
        match self {
            Self::Size(size) => gui.set_size(*size),
            Self::Position(position) => gui.set_position(*position),
            Self::AnchorPoint(point) => gui.set_anchor_point(*point),
            Self::BackgroundColor(color) => gui.set_background_color(*color),
            Self::BackgroundTransparency(value) => gui.set_background_transparency(*value),
            Self::Opacity(value) => gui.set_opacity(*value),
            Self::Visible(visible) => gui.set_visible(*visible),
            Self::Active(active) => gui.set_active(*active),
            Self::ZIndex(z) => gui.set_z_index(*z),
            Self::LayoutOrder(order) => gui.set_layout_order(*order),
            Self::CornerRadius(radius) => gui.set_corner_radius(*radius),
            Self::BorderSizePixel(size) => gui.set_border_size_pixel(*size),
            Self::Text(text) => gui.set_text(text.clone()),
            Self::TextColor(color) => gui.set_text_color(*color),
            Self::TextSize(size) => gui.set_text_size(*size),
            Self::TextXAlignment(alignment) => gui.set_text_x_alignment(*alignment),
            Self::TextWrapped(wrapped) => gui.set_text_wrapped(*wrapped),
            Self::TextTruncate(truncate) => gui.set_text_truncate(*truncate),
            Self::AutomaticSize(value) => gui.set_automatic_size(*value),
            Self::Layout(value) => gui.set_layout(*value),
            Self::Grow(value) => gui.set_grow(*value),
            Self::FontWeight(value) => gui.set_font_weight(*value),
            Self::TextYAlignment(value) => gui.set_text_y_alignment(*value),
            Self::TextTransparency(value) => gui.set_text_transparency(*value),
            Self::ImageTransparency(value) => gui.set_image_transparency(*value),
            Self::Rotation(value) => gui.set_rotation(*value),
            Self::RichText(value) => gui.set_rich_text(*value),
            Self::Placeholder(text) => gui.set_placeholder(text.clone()),
            Self::Image(image) => gui.set_image(image.clone()),
            Self::ImageColor(color) => gui.set_image_color(*color),
            Self::CatchesPointer(catches) => gui.set_catches_pointer(*catches),
            Self::ClipsDescendants(clips) => gui.set_clips_descendants(*clips),
            Self::Interactable(interactable) => gui.set_interactable(*interactable),
            Self::AutoButtonColor(auto) => gui.set_auto_button_color(*auto),
            Self::Modal(modal) => gui.set_modal(*modal),
            Self::ScrollBarColor(color) => {
                ScrollingFrameMut::unchecked(world, id).set_scroll_bar_color(*color)
            }
            Self::ScrollBarOpacity(value) => {
                ScrollingFrameMut::unchecked(world, id).set_scroll_bar_opacity(*value)
            }
            Self::Named(name, value) => write_named(world, id, name, value.clone()),
        }
    }
}

pub(super) fn write_named(
    world: &mut World,
    id: InstanceId,
    name: &str,
    value: Variant,
) -> Result<(), WorldError> {
    crate::reflection::write(world.instances_mut(), id, name, value).map_err(|error| {
        WorldError::Refused {
            operation: "set a property",
            reason: format!("{name}: {error}"),
        }
    })?;
    world.instances_mut().notify_changed(id, name.to_owned());
    Ok(())
}

pub(super) trait AnyComponent: Send + Sync {
    fn identity(&self) -> TypeId;
    fn name(&self) -> &'static str;
    fn render(&self, cx: &mut Cx<'_>) -> El;
    fn same_props(&self, previous: &dyn AnyComponent) -> bool;
    fn as_any(&self) -> &dyn Any;
}

struct Plain<F, P, R> {
    render: F,
    props: P,
    _returns: PhantomData<fn() -> R>,
}

impl<F, P, R> AnyComponent for Plain<F, P, R>
where
    F: Fn(&mut Cx<'_>, &P) -> R + Send + Sync + 'static,
    P: Send + Sync + 'static,
    R: Into<El> + 'static,
{
    fn identity(&self) -> TypeId {
        TypeId::of::<F>()
    }

    fn name(&self) -> &'static str {
        std::any::type_name::<F>()
    }

    fn render(&self, cx: &mut Cx<'_>) -> El {
        (self.render)(cx, &self.props).into()
    }

    fn same_props(&self, _: &dyn AnyComponent) -> bool {
        false
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct Memo<F, P, R> {
    render: F,
    props: P,
    _returns: PhantomData<fn() -> R>,
}

impl<F, P, R> AnyComponent for Memo<F, P, R>
where
    F: Fn(&mut Cx<'_>, &P) -> R + Send + Sync + 'static,
    P: PartialEq + Send + Sync + 'static,
    R: Into<El> + 'static,
{
    fn identity(&self) -> TypeId {
        TypeId::of::<F>()
    }

    fn name(&self) -> &'static str {
        std::any::type_name::<F>()
    }

    fn render(&self, cx: &mut Cx<'_>) -> El {
        (self.render)(cx, &self.props).into()
    }

    fn same_props(&self, previous: &dyn AnyComponent) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|previous| previous.props == self.props)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub fn component<F, P, R>(render: F, props: P) -> El
where
    F: Fn(&mut Cx<'_>, &P) -> R + Send + Sync + 'static,
    P: Send + Sync + 'static,
    R: Into<El> + 'static,
{
    El::of(Kind::Component(Arc::new(Plain {
        render,
        props,
        _returns: PhantomData,
    })))
}

pub fn memo<F, P, R>(render: F, props: P) -> El
where
    F: Fn(&mut Cx<'_>, &P) -> R + Send + Sync + 'static,
    P: PartialEq + Send + Sync + 'static,
    R: Into<El> + 'static,
{
    El::of(Kind::Component(Arc::new(Memo {
        render,
        props,
        _returns: PhantomData,
    })))
}

pub fn stateful<F, R>(render: F) -> El
where
    F: Fn(&mut Cx<'_>) -> R + Send + Sync + 'static,
    R: Into<El> + 'static,
{
    El::of(Kind::Component(Arc::new(NoProps {
        render,
        _returns: PhantomData,
    })))
}

struct NoProps<F, R> {
    render: F,
    _returns: PhantomData<fn() -> R>,
}

impl<F, R> AnyComponent for NoProps<F, R>
where
    F: Fn(&mut Cx<'_>) -> R + Send + Sync + 'static,
    R: Into<El> + 'static,
{
    fn identity(&self) -> TypeId {
        TypeId::of::<F>()
    }

    fn name(&self) -> &'static str {
        std::any::type_name::<F>()
    }

    fn render(&self, cx: &mut Cx<'_>) -> El {
        (self.render)(cx).into()
    }

    fn same_props(&self, _: &dyn AnyComponent) -> bool {
        false
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub fn fragment(children: impl IntoIterator<Item = El>) -> El {
    El::of(Kind::Fragment(children.into_iter().collect()))
}

pub fn empty() -> El {
    El::of(Kind::Empty)
}

pub fn provide<T: Send + Sync + 'static>(value: T, children: impl IntoIterator<Item = El>) -> El {
    El::of(Kind::Provider(
        Context {
            type_id: TypeId::of::<T>(),
            name: std::any::type_name::<T>(),
            value: Arc::new(value),
        },
        children.into_iter().collect(),
    ))
}

pub fn host(class: &'static str) -> El {
    El::of(Kind::Host(Host {
        class,
        name: None,
        props: Vec::new(),
        handlers: Vec::new(),
        observers: Vec::new(),
        element_ref: None,
        children: Vec::new(),
    }))
}

pub fn frame() -> El {
    host("Frame")
}

pub fn text_label(text: impl Into<String>) -> El {
    host("TextLabel").text(text)
}

pub fn text_button(text: impl Into<String>) -> El {
    host("TextButton").text(text)
}

pub fn text_box() -> El {
    host("TextBox")
}

pub fn image_label(image: impl Into<String>) -> El {
    host("ImageLabel").image(image)
}

pub fn image_button(image: impl Into<String>) -> El {
    host("ImageButton").image(image)
}

pub fn scrolling_frame() -> El {
    host("ScrollingFrame")
}

pub fn screen_gui() -> El {
    host("ScreenGui")
}

pub fn billboard_gui() -> El {
    host("BillboardGui")
}

pub fn corner(radius: f32) -> El {
    host("Corner").set("Radius", udim(0.0, radius.round() as i32))
}

pub fn stroke(color: Color, thickness: f32) -> El {
    host("Stroke")
        .set("Color", color)
        .set("Thickness", thickness)
}

pub fn padding(pixels: i32) -> El {
    let edge = udim(0.0, pixels);
    host("Padding")
        .set("Top", edge)
        .set("Bottom", edge)
        .set("Left", edge)
        .set("Right", edge)
}

pub fn column(gap: i32) -> El {
    host("Layout")
        .set("Flow", enum_item("Flow", "Column"))
        .set("Gap", udim(0.0, gap))
}

pub fn row(gap: i32) -> El {
    host("Layout")
        .set("Flow", enum_item("Flow", "Row"))
        .set("Gap", udim(0.0, gap))
}

pub fn grid(cell: UDim2, gap: UDim2) -> El {
    host("Layout")
        .set("Flow", enum_item("Flow", "Grid"))
        .set("CellSize", cell)
        .set("CellPadding", gap)
}

pub fn scale(scale: f32) -> El {
    host("Scale").set("Value", scale)
}

impl El {
    fn of(kind: Kind) -> Self {
        Self(Arc::new(Node { key: None, kind }))
    }

    pub fn class(&self) -> Option<&'static str> {
        match &self.0.kind {
            Kind::Host(host) => Some(host.class),
            _ => None,
        }
    }

    fn edit_host(mut self, edit: impl FnOnce(&mut Host)) -> Self {
        match &mut Arc::make_mut(&mut self.0).kind {
            Kind::Host(host) => edit(host),
            _ => debug_assert!(false, "a property, event or child for a host element"),
        }
        self
    }

    fn prop(self, prop: Prop) -> Self {
        self.edit_host(|host| {
            host.props.retain(|known| known.name() != prop.name());
            host.props.push(prop);
        })
    }

    pub fn key(mut self, key: impl std::fmt::Display) -> Self {
        Arc::make_mut(&mut self.0).key = Some(key.to_string());
        self
    }

    pub fn name(self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.edit_host(|host| host.name = Some(name))
    }

    pub fn set(self, name: &str, value: impl IntoVariant) -> Self {
        self.prop(Prop::Named(name.to_owned(), value.into_variant()))
    }

    pub fn size(self, size: UDim2) -> Self {
        self.prop(Prop::Size(size))
    }

    pub fn position(self, position: UDim2) -> Self {
        self.prop(Prop::Position(position))
    }

    pub fn anchor_point(self, point: Vec2) -> Self {
        self.prop(Prop::AnchorPoint(point))
    }

    pub fn background(self, color: Color) -> Self {
        self.prop(Prop::BackgroundColor(color))
    }

    pub fn background_transparency(self, value: f32) -> Self {
        self.prop(Prop::BackgroundTransparency(value))
    }

    pub fn opacity(self, value: f32) -> Self {
        self.prop(Prop::Opacity(value))
    }

    pub fn visible(self, visible: bool) -> Self {
        self.prop(Prop::Visible(visible))
    }

    pub fn active(self, active: bool) -> Self {
        self.prop(Prop::Active(active))
    }

    pub fn z_index(self, z: i32) -> Self {
        self.prop(Prop::ZIndex(z))
    }

    pub fn layout_order(self, order: i32) -> Self {
        self.prop(Prop::LayoutOrder(order))
    }

    pub fn corner_radius(self, radius: f32) -> Self {
        self.prop(Prop::CornerRadius(radius))
    }

    pub fn border_size(self, pixels: i32) -> Self {
        self.prop(Prop::BorderSizePixel(pixels))
    }

    pub fn text(self, text: impl Into<String>) -> Self {
        self.prop(Prop::Text(text.into()))
    }

    pub fn text_color(self, color: Color) -> Self {
        self.prop(Prop::TextColor(color))
    }

    pub fn text_size(self, size: f32) -> Self {
        self.prop(Prop::TextSize(size))
    }

    pub fn text_x_alignment(self, alignment: TextXAlignment) -> Self {
        self.prop(Prop::TextXAlignment(alignment))
    }

    pub fn text_wrapped(self, wrapped: bool) -> Self {
        self.prop(Prop::TextWrapped(wrapped))
    }

    pub fn automatic_size(self, value: AutomaticSize) -> Self {
        self.prop(Prop::AutomaticSize(value))
    }

    pub fn layout(self, value: GuiLayout) -> Self {
        self.prop(Prop::Layout(value))
    }

    pub fn grow(self, value: f32) -> Self {
        self.prop(Prop::Grow(value))
    }

    pub fn font_weight(self, value: FontWeight) -> Self {
        self.prop(Prop::FontWeight(value))
    }

    pub fn text_y_alignment(self, value: TextYAlignment) -> Self {
        self.prop(Prop::TextYAlignment(value))
    }

    pub fn text_transparency(self, value: f32) -> Self {
        self.prop(Prop::TextTransparency(value))
    }

    pub fn image_transparency(self, value: f32) -> Self {
        self.prop(Prop::ImageTransparency(value))
    }

    pub fn rotation(self, value: f32) -> Self {
        self.prop(Prop::Rotation(value))
    }

    pub fn rich_text(self, value: bool) -> Self {
        self.prop(Prop::RichText(value))
    }

    pub fn text_truncate(self, truncate: TextTruncate) -> Self {
        self.prop(Prop::TextTruncate(truncate))
    }

    pub fn placeholder(self, text: impl Into<String>) -> Self {
        self.prop(Prop::Placeholder(text.into()))
    }

    pub fn scroll_bar_color(self, color: Color) -> Self {
        self.prop(Prop::ScrollBarColor(color))
    }

    pub fn scroll_bar_opacity(self, value: f32) -> Self {
        self.prop(Prop::ScrollBarOpacity(value))
    }

    pub fn image(self, image: impl Into<String>) -> Self {
        self.prop(Prop::Image(image.into()))
    }

    pub fn image_color(self, color: Color) -> Self {
        self.prop(Prop::ImageColor(color))
    }

    pub fn catches_pointer(self, catches: bool) -> Self {
        self.prop(Prop::CatchesPointer(catches))
    }

    pub fn clips_descendants(self, clips: bool) -> Self {
        self.prop(Prop::ClipsDescendants(clips))
    }

    pub fn interactable(self, interactable: bool) -> Self {
        self.prop(Prop::Interactable(interactable))
    }

    pub fn auto_button_color(self, auto: bool) -> Self {
        self.prop(Prop::AutoButtonColor(auto))
    }

    pub fn modal(self, modal: bool) -> Self {
        self.prop(Prop::Modal(modal))
    }

    pub fn focusable(self, focusable: bool) -> Self {
        self.prop(Prop::Named(
            "Focusable".to_owned(),
            Variant::Bool(focusable),
        ))
    }

    pub fn focus_order(self, order: i32) -> Self {
        self.prop(Prop::Named(
            "FocusOrder".to_owned(),
            Variant::Int(order.into()),
        ))
    }

    pub fn focus_scope(self, scope: crate::gui::focus::FocusScope) -> Self {
        self.prop(Prop::Named(
            "FocusScope".to_owned(),
            Variant::Enum(crate::reflection::EnumValue {
                enum_name: "FocusScope",
                value: scope.wire_value().into(),
            }),
        ))
    }

    pub fn arrow_keys(self, keys: crate::gui::focus::ArrowKeys) -> Self {
        self.prop(Prop::Named(
            "ArrowKeys".to_owned(),
            Variant::Enum(crate::reflection::EnumValue {
                enum_name: "ArrowKeys",
                value: keys.wire_value().into(),
            }),
        ))
    }

    pub fn accessible_name(self, name: impl Into<String>) -> Self {
        self.prop(Prop::Named(
            "AccessibleName".to_owned(),
            Variant::String(name.into()),
        ))
    }

    pub fn accessible_text(self, text: impl Into<String>, caret: i32) -> Self {
        self.prop(Prop::Named(
            "AccessibleText".to_owned(),
            Variant::String(text.into()),
        ))
        .prop(Prop::Named(
            "AccessibleCaret".to_owned(),
            Variant::Int(i64::from(caret)),
        ))
    }

    pub fn accessible_description(self, description: impl Into<String>) -> Self {
        self.prop(Prop::Named(
            "AccessibleDescription".to_owned(),
            Variant::String(description.into()),
        ))
    }

    pub fn accessible_role(self, role: crate::gui::access::AccessibleRole) -> Self {
        self.prop(Prop::Named(
            "AccessibleRole".to_owned(),
            Variant::Enum(crate::reflection::EnumValue {
                enum_name: "AccessibleRole",
                value: role.wire_value().into(),
            }),
        ))
    }

    pub fn accessible_hidden(self, hidden: bool) -> Self {
        self.prop(Prop::Named(
            "AccessibleHidden".to_owned(),
            Variant::Bool(hidden),
        ))
    }

    pub fn accessible_checked(self, checked: crate::gui::access::Checked) -> Self {
        self.prop(Prop::Named(
            "AccessibleChecked".to_owned(),
            Variant::Enum(crate::reflection::EnumValue {
                enum_name: "AccessibleChecked",
                value: checked.wire_value().into(),
            }),
        ))
    }

    pub fn accessible_expanded(self, expanded: crate::gui::access::Expanded) -> Self {
        self.prop(Prop::Named(
            "AccessibleExpanded".to_owned(),
            Variant::Enum(crate::reflection::EnumValue {
                enum_name: "AccessibleExpanded",
                value: expanded.wire_value().into(),
            }),
        ))
    }

    pub fn accessible_selected(self, selected: bool) -> Self {
        self.prop(Prop::Named(
            "AccessibleSelected".to_owned(),
            Variant::Bool(selected),
        ))
    }

    pub fn accessible_value(self, value: f64, min: f64, max: f64) -> Self {
        self.prop(Prop::Named(
            "AccessibleValue".to_owned(),
            Variant::Float(value),
        ))
        .prop(Prop::Named("AccessibleMin".to_owned(), Variant::Float(min)))
        .prop(Prop::Named("AccessibleMax".to_owned(), Variant::Float(max)))
    }

    pub fn child(self, child: impl Into<El>) -> Self {
        let child = child.into();
        self.edit_host(|host| host.children.push(child))
    }

    pub fn children(self, children: impl IntoIterator<Item = El>) -> Self {
        self.edit_host(|host| host.children.extend(children))
    }

    pub fn on<R: HandlerResult>(
        self,
        kind: GuiEventKind,
        run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
    ) -> Self {
        let run = handler(run);
        self.edit_host(|host| host.handlers.push(Handler { kind, run }))
    }

    pub fn on_activated<R: HandlerResult>(
        self,
        run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
    ) -> Self {
        self.on(GuiEventKind::Activated, run)
    }

    pub fn on_pressed<R: HandlerResult>(
        self,
        run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
    ) -> Self {
        self.on(GuiEventKind::Pressed, run)
    }

    pub fn on_released<R: HandlerResult>(
        self,
        run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
    ) -> Self {
        self.on(GuiEventKind::Released, run)
    }

    pub fn on_pointer_entered<R: HandlerResult>(
        self,
        run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
    ) -> Self {
        self.on(GuiEventKind::PointerEntered, run)
    }

    pub fn on_pointer_exited<R: HandlerResult>(
        self,
        run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
    ) -> Self {
        self.on(GuiEventKind::PointerExited, run)
    }

    pub fn on_focused<R: HandlerResult>(
        self,
        run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
    ) -> Self {
        self.on(GuiEventKind::Focused, run)
    }

    pub fn on_focus_lost<R: HandlerResult>(
        self,
        run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
    ) -> Self {
        self.on(GuiEventKind::FocusLost, run)
    }

    pub fn on_key<R: HandlerResult>(
        self,
        key: impl Into<crate::gui::focus::KeyChord>,
        run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
    ) -> Self {
        self.on(GuiEventKind::Key(key.into()), run)
    }

    pub fn on_submitted<R: HandlerResult>(
        self,
        run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
    ) -> Self {
        self.on(GuiEventKind::Submitted, run)
    }

    pub fn on_change<R: HandlerResult>(
        self,
        property: &str,
        run: impl Fn(&mut Event<'_, '_>) -> R + Send + Sync + 'static,
    ) -> Self {
        let observer = Observer {
            property: property.to_owned(),
            run: handler(run),
        };
        self.edit_host(|host| host.observers.push(observer))
    }

    pub fn action(self, action: impl Into<String>) -> Self {
        let action = action.into();
        self.on_activated(move |event| event.emit(action.clone()))
    }

    pub fn element_ref(self, element: ElementRef) -> Self {
        self.edit_host(|host| host.element_ref = Some(element))
    }
}

impl From<()> for El {
    fn from((): ()) -> Self {
        empty()
    }
}

impl<T: Into<El>> From<Option<T>> for El {
    fn from(element: Option<T>) -> Self {
        element.map_or_else(empty, Into::into)
    }
}

impl From<Vec<El>> for El {
    fn from(children: Vec<El>) -> Self {
        fragment(children)
    }
}

pub struct Callback<A = ()>(
    Arc<dyn Fn(&mut Event<'_, '_>, A) -> crate::native::Result + Send + Sync>,
);

impl<A> Callback<A> {
    pub fn new<R: HandlerResult>(
        run: impl Fn(&mut Event<'_, '_>, A) -> R + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(move |event, argument| {
            run(event, argument).into_result()
        }))
    }

    pub fn call(&self, event: &mut Event<'_, '_>, argument: A) -> crate::native::Result {
        (self.0)(event, argument)
    }
}

impl<A> Clone for Callback<A> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<A> PartialEq for Callback<A> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<A> std::fmt::Debug for Callback<A> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Callback")
    }
}
