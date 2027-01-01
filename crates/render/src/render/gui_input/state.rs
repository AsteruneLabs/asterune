use asterune_runtime::gui::GuiLayoutRect;
use asterune_runtime::instance::InstanceId;

use crate::render::gui_input::layouts::{point_in_layout, signal_position};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuiSignal {
    MouseEnter {
        target: InstanceId,
        x: i32,
        y: i32,
    },
    MouseLeave {
        target: InstanceId,
        x: i32,
        y: i32,
    },
    MouseButton1Down {
        target: InstanceId,
        x: i32,
        y: i32,
    },
    MouseButton1Up {
        target: InstanceId,
        x: i32,
        y: i32,
    },
    MouseButton1Click {
        target: InstanceId,
    },
    MouseMoved {
        target: InstanceId,
        x: i32,
        y: i32,
    },
    InputBegan {
        target: InstanceId,
        x: i32,
        y: i32,
    },
    InputBeganRight {
        target: InstanceId,
        x: i32,
        y: i32,
    },
    InputChanged {
        target: InstanceId,
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    },
    InputEnded {
        target: InstanceId,
        x: i32,
        y: i32,
    },
    InputEndedRight {
        target: InstanceId,
        x: i32,
        y: i32,
    },
    DragBegin {
        target: InstanceId,
    },
    DragMoved {
        target: InstanceId,
        dx: i32,
        dy: i32,
    },
    DragStopped {
        target: InstanceId,
        x: i32,
        y: i32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuiPointerEvent {
    Moved((f32, f32)),
    Refresh,
    Button1Pressed,
    Button1Released,
    Button2Pressed,
    Button2Released,
    LeftViewport,
    Cancel,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GuiInputResult {
    pub sunk: bool,
    pub signals: Vec<GuiSignal>,
}

#[derive(Clone, Debug, Default)]
pub struct GuiInputState {
    mouse_position: Option<(f32, f32)>,
    hovered: Option<InstanceId>,
    active_hovered: Option<InstanceId>,
    mouse_down_target: Option<InstanceId>,
    input_down_target: Option<InstanceId>,
    right_input_down_target: Option<InstanceId>,
    dragging_target: Option<InstanceId>,
}

impl GuiInputState {
    pub fn active_hovered(&self) -> Option<InstanceId> {
        self.active_hovered
    }

    pub fn hovered(&self) -> Option<InstanceId> {
        self.hovered
    }

    pub fn pressed(&self) -> Option<InstanceId> {
        self.mouse_down_target
    }

    pub fn mouse_position(&self) -> Option<(f32, f32)> {
        self.mouse_position
    }

    pub fn pointer_captured(&self) -> bool {
        self.mouse_down_target.is_some()
    }

    #[cfg(test)]
    pub fn process(&mut self, layouts: &[GuiLayoutRect], event: GuiPointerEvent) -> GuiInputResult {
        self.process_layered(&[layouts], event)
    }

    pub fn process_layered(
        &mut self,
        layouts: &[&[GuiLayoutRect]],
        event: GuiPointerEvent,
    ) -> GuiInputResult {
        let mut result = GuiInputResult::default();

        match event {
            GuiPointerEvent::Moved(point) => {
                let previous = self.mouse_position.unwrap_or(point);
                self.mouse_position = Some(point);
                self.update_hover(layouts, point, &mut result.signals);
                if let Some(target) = self.hovered {
                    let (x, y) = signal_position(point);
                    result.signals.push(GuiSignal::MouseMoved { target, x, y });
                    result.signals.push(GuiSignal::InputChanged {
                        target,
                        x,
                        y,
                        dx: (point.0 - previous.0) as i32,
                        dy: (point.1 - previous.1) as i32,
                    });
                }
                if let Some(target) = self
                    .mouse_down_target
                    .filter(|target| Some(*target) != self.hovered)
                {
                    let (x, y) = signal_position(point);
                    result.signals.push(GuiSignal::MouseMoved { target, x, y });
                    result.signals.push(GuiSignal::InputChanged {
                        target,
                        x,
                        y,
                        dx: (point.0 - previous.0) as i32,
                        dy: (point.1 - previous.1) as i32,
                    });
                }
                if let Some(target) = self.dragging_target {
                    result.signals.push(GuiSignal::DragMoved {
                        target,
                        dx: (point.0 - previous.0) as i32,
                        dy: (point.1 - previous.1) as i32,
                    });
                }
                result.sunk = self.active_hovered.is_some() || self.mouse_down_target.is_some();
            }
            GuiPointerEvent::Refresh => {
                let Some(point) = self.mouse_position else {
                    return result;
                };
                self.update_hover(layouts, point, &mut result.signals);
                result.sunk = self.active_hovered.is_some();
            }
            GuiPointerEvent::Button1Pressed => {
                let Some(point) = self.mouse_position else {
                    return result;
                };
                let active = self.update_hover(layouts, point, &mut result.signals);
                if let Some(target) = self.hovered {
                    self.input_down_target = Some(target);
                    let (x, y) = signal_position(point);
                    result.signals.push(GuiSignal::InputBegan { target, x, y });
                }
                if let Some(layout) =
                    active.filter(|layout| layout.component.active && layout.component.interactable)
                {
                    let target = layout.instance_id;
                    let draggable = layout.component.draggable;
                    self.mouse_down_target = Some(target);
                    let (x, y) = signal_position(point);
                    result
                        .signals
                        .push(GuiSignal::MouseButton1Down { target, x, y });
                    if draggable {
                        self.dragging_target = Some(target);
                        result.signals.push(GuiSignal::DragBegin { target });
                    }
                    result.sunk = true;
                }
            }
            GuiPointerEvent::Button1Released => {
                let point = self.mouse_position.unwrap_or((0.0, 0.0));
                self.update_hover(layouts, point, &mut result.signals);
                if let Some(target) = self.input_down_target.take() {
                    let (x, y) = signal_position(point);
                    result.signals.push(GuiSignal::InputEnded { target, x, y });
                }
                if let Some(target) = self.mouse_down_target.take() {
                    let (x, y) = signal_position(point);
                    result
                        .signals
                        .push(GuiSignal::MouseButton1Up { target, x, y });
                    if self.dragging_target.take() == Some(target) {
                        result.signals.push(GuiSignal::DragStopped { target, x, y });
                    }
                    if self.active_hovered == Some(target) {
                        result.signals.push(GuiSignal::MouseButton1Click { target });
                    }
                    result.sunk = true;
                } else {
                    result.sunk = self.active_hovered.is_some();
                }
            }
            GuiPointerEvent::Button2Pressed => {
                let Some(point) = self.mouse_position else {
                    return result;
                };
                self.update_hover(layouts, point, &mut result.signals);
                if let Some(target) = self.hovered {
                    self.right_input_down_target = Some(target);
                    let (x, y) = signal_position(point);
                    result
                        .signals
                        .push(GuiSignal::InputBeganRight { target, x, y });
                }
                result.sunk = self.active_hovered.is_some();
            }
            GuiPointerEvent::Button2Released => {
                let point = self.mouse_position.unwrap_or((0.0, 0.0));
                self.update_hover(layouts, point, &mut result.signals);
                if let Some(target) = self.right_input_down_target.take() {
                    let (x, y) = signal_position(point);
                    result
                        .signals
                        .push(GuiSignal::InputEndedRight { target, x, y });
                }
                result.sunk = self.active_hovered.is_some();
            }
            GuiPointerEvent::LeftViewport => {
                let point = self.mouse_position.unwrap_or((0.0, 0.0));
                self.mouse_position = None;
                self.active_hovered = None;
                if let Some(target) = self.hovered.take() {
                    let (x, y) = signal_position(point);
                    result.signals.push(GuiSignal::MouseLeave { target, x, y });
                }
            }
            GuiPointerEvent::Cancel => {
                let point = self.mouse_position.unwrap_or((0.0, 0.0));
                self.mouse_position = None;
                self.active_hovered = None;
                self.mouse_down_target = None;
                self.input_down_target = None;
                self.right_input_down_target = None;
                self.dragging_target = None;
                if let Some(target) = self.hovered.take() {
                    let (x, y) = signal_position(point);
                    result.signals.push(GuiSignal::MouseLeave { target, x, y });
                }
            }
        }

        result
    }

    fn update_hover<'l>(
        &mut self,
        layouts: &[&'l [GuiLayoutRect]],
        point: (f32, f32),
        signals: &mut Vec<GuiSignal>,
    ) -> Option<&'l GuiLayoutRect> {
        let mut next = None;
        let mut active = None;
        for rect in layouts.iter().rev().flat_map(|list| list.iter().rev()) {
            if !catches_pointer_at(rect, point) {
                continue;
            }
            if next.is_none() {
                next = Some(rect.instance_id);
            }
            if takes_input(rect) {
                active = Some(rect);
                break;
            }
        }
        self.active_hovered = active.map(|rect| rect.instance_id);
        if next == self.hovered {
            return active;
        }
        let (x, y) = signal_position(point);
        let previous = self.hovered;
        self.hovered = next;
        if let Some(target) = previous {
            signals.push(GuiSignal::MouseLeave { target, x, y });
        }
        if let Some(target) = next {
            signals.push(GuiSignal::MouseEnter { target, x, y });
        }
        active
    }
}

pub(super) fn catches_pointer_at(rect: &GuiLayoutRect, point: (f32, f32)) -> bool {
    rect.visible
        && rect.component.catches_pointer
        && rect.w > 0.0
        && rect.h > 0.0
        && point_in_layout(rect, point)
}

pub(super) fn takes_input(rect: &GuiLayoutRect) -> bool {
    rect.component.active || rect.component.input_sink != 0
}

pub fn takes_input_at(layers: &[&[GuiLayoutRect]], point: (f32, f32)) -> bool {
    layers
        .iter()
        .rev()
        .find_map(|layer| {
            layer
                .iter()
                .rev()
                .find(|rect| catches_pointer_at(rect, point))
        })
        .is_some_and(takes_input)
}

pub fn element_at<'a>(
    layers: &[&'a [GuiLayoutRect]],
    point: (f32, f32),
    wanted: impl Fn(&GuiLayoutRect) -> bool,
) -> Option<&'a GuiLayoutRect> {
    layers.iter().rev().find_map(|layer| {
        layer.iter().rev().find(|rect| {
            rect.visible
                && rect.w > 0.0
                && rect.h > 0.0
                && super::layouts::point_in_layout(rect, point)
                && wanted(rect)
        })
    })
}

#[cfg(any(test, feature = "test-support"))]
pub fn hit_test(gui_rects: &[GuiLayoutRect], point: (f32, f32)) -> Option<&GuiLayoutRect> {
    gui_rects
        .iter()
        .rev()
        .find(|rect| catches_pointer_at(rect, point))
}
