use super::*;
use crate::gui::GuiComponents;

impl InstanceArena {
    /// Compares before bumping the Gui revision; get_mut would invalidate layout on a no-op write.
    pub fn edit_gui<R>(
        &mut self,
        id: InstanceId,
        edit: impl FnOnce(&mut GuiObjectComponent) -> R,
    ) -> Option<R> {
        let fixed_parent = self
            .live(id)
            .and_then(|node| node.parent)
            .and_then(|parent| self.live(parent))
            .is_some_and(|parent| match &parent.component {
                InstanceComponent::GuiObject(gui) => gui.automatic_size == 0,
                InstanceComponent::GuiLayer(_) => true,
                _ => false,
            });
        let node = self.node_mut(id).filter(|node| !node.destroyed)?;
        let InstanceComponent::GuiObject(component) = &mut node.component else {
            return None;
        };
        let mut before = component.clone();
        let result = edit(component);
        if *component != before {
            if local_paint_only(&before, component) {
                let snapshot = component.clone();
                self.gui_layouts
                    .get_mut()
                    .unwrap_or_else(|p| p.into_inner())
                    .update_local_paint(id, &snapshot);
                self.get_mut_with_gui_options(id, true, false);
                return Some(result);
            }
            if paint_only(&before, component) {
                self.note_gui_paint(id);
                return Some(result);
            }
            if component.automatic_size == 0 {
                if let (Some(before_text), Some(after_text)) = (&mut before.text, &component.text) {
                    before_text.text.clone_from(&after_text.text);
                }
                if *component == before {
                    if let Some(text) = &before.text {
                        self.gui_layouts
                            .get_mut()
                            .unwrap_or_else(|p| p.into_inner())
                            .update_text(id, &text.text);
                    }
                    self.get_mut_with_gui_options(id, true, false);
                    return Some(result);
                }
            }
            // Paint/input changes need current output and clipping, but do
            // not change intrinsic sizes. Keep the settled size solution.
            before.background_color = component.background_color;
            before.background_transparency = component.background_transparency;
            before.opacity = component.opacity;
            before.border_color = component.border_color;
            before.border_mode = component.border_mode;
            before.border_size_pixel = component.border_size_pixel;
            before.corner_radius = component.corner_radius;
            before.corner_radii = component.corner_radii;
            before.active = component.active;
            before.interactable = component.interactable;
            before.catches_pointer = component.catches_pointer;
            before.input_sink = component.input_sink;
            before.gui_state = component.gui_state;
            before.focus = component.focus.clone();
            before.z_index = component.z_index;
            if fixed_parent {
                before.position = component.position;
            }
            before.image = component.image.clone();
            before.text_box = component.text_box.clone();
            if component.automatic_size == 0 {
                before.text = component.text.clone();
            } else if let (Some(before), Some(after)) = (&mut before.text, &component.text) {
                before.text_color = after.text_color;
                before.text_transparency = after.text_transparency;
                before.text_stroke_color = after.text_stroke_color;
                before.text_stroke_transparency = after.text_stroke_transparency;
                before.placeholder_color = after.placeholder_color;
            }
            if let (Some(before), Some(after)) = (&mut before.scrolling, &component.scrolling) {
                if component.automatic_size == 0 {
                    before.canvas_position = after.canvas_position;
                }
                before.scroll_bar_color = after.scroll_bar_color;
                before.scroll_bar_opacity = after.scroll_bar_opacity;
            }
            let preserve_sizes = *component == before;
            self.get_mut_with_gui_sizes(id, preserve_sizes);
        }
        Some(result)
    }

    pub fn edit_video<R>(
        &mut self,
        id: InstanceId,
        edit: impl FnOnce(&mut crate::gui::VideoProperties) -> R,
    ) -> Option<R> {
        let has_video = self.live(id).is_some_and(|node| {
            matches!(&node.component, InstanceComponent::GuiObject(gui) if gui.video.is_some())
        });
        if !has_video {
            return None;
        }
        let node = self.get_mut_with_gui_options(id, true, false)?;
        let InstanceComponent::GuiObject(gui) = &mut node.component else {
            return None;
        };
        Some(edit(gui.video.as_deref_mut()?))
    }

    pub fn edit_gui_layer<R>(
        &mut self,
        id: InstanceId,
        edit: impl FnOnce(&mut GuiLayerComponent) -> R,
    ) -> Option<R> {
        let node = self.node_mut(id).filter(|node| !node.destroyed)?;
        let InstanceComponent::GuiLayer(component) = &mut node.component else {
            return None;
        };
        let before = component.clone();
        let result = edit(component);
        if *component != before {
            self.get_mut(id);
        }
        Some(result)
    }

    pub fn gui_components(&self, id: InstanceId) -> Option<&GuiComponents> {
        match &self.get(id)?.component {
            InstanceComponent::GuiObject(object) => Some(&object.components),
            InstanceComponent::GuiLayer(layer) => Some(&layer.components),
            _ => None,
        }
    }

    fn gui_components_mut(&mut self, id: InstanceId) -> Option<&mut GuiComponents> {
        let node = self.node_mut(id).filter(|node| !node.destroyed)?;
        match &mut node.component {
            InstanceComponent::GuiObject(object) => Some(&mut object.components),
            InstanceComponent::GuiLayer(layer) => Some(&mut layer.components),
            _ => None,
        }
    }

    fn paints_only(kind: GuiLayoutKind) -> bool {
        matches!(
            kind,
            GuiLayoutKind::Corner
                | GuiLayoutKind::Stroke
                | GuiLayoutKind::Gradient
                | GuiLayoutKind::Outline
                | GuiLayoutKind::Shadow
                | GuiLayoutKind::InnerShadow
                | GuiLayoutKind::Backdrop
                | GuiLayoutKind::Line
                | GuiLayoutKind::Effect
        )
    }

    fn note_gui_component(&mut self, id: InstanceId, kind: GuiLayoutKind) {
        if Self::paints_only(kind) {
            self.note_gui_paint(id);
        } else {
            self.get_mut_with_gui_sizes(id, false);
        }
    }

    pub fn add_gui_component(
        &mut self,
        id: InstanceId,
        mut component: GuiLayoutComponent,
    ) -> Option<u64> {
        let stamp = self.next_builtin_stamp();
        component.stamp = stamp;
        let kind = component.kind;
        self.gui_components_mut(id)?.insert(component);
        self.note_gui_component(id, kind);
        Some(stamp)
    }

    pub fn remove_gui_component(
        &mut self,
        id: InstanceId,
        kind: GuiLayoutKind,
    ) -> Option<GuiLayoutComponent> {
        let removed = self.gui_components_mut(id)?.remove(kind)?;
        self.note_gui_component(id, kind);
        Some(removed)
    }

    pub fn edit_gui_component<R>(
        &mut self,
        id: InstanceId,
        kind: GuiLayoutKind,
        edit: impl FnOnce(&mut GuiLayoutComponent) -> R,
    ) -> Option<R> {
        let component = self.gui_components_mut(id)?.get_mut(kind)?;
        let before = component.clone();
        let result = edit(component);
        component.kind = before.kind;
        component.stamp = before.stamp;
        if *component != before {
            self.note_gui_component(id, kind);
        }
        Some(result)
    }

    fn note_gui_paint(&mut self, id: InstanceId) {
        let layer = self.owning_gui_layer(id);
        self.gui_layouts
            .get_mut()
            .unwrap_or_else(|p| p.into_inner())
            .invalidate_paint(layer);
        self.get_mut_with_gui_options(id, true, false);
    }

    pub(super) fn get_mut_beside_gui(&mut self, id: InstanceId) -> Option<&mut InstanceNode> {
        self.get_mut_with_gui_options(id, true, false)
    }

    pub(super) fn get_mut_with_gui_sizes(
        &mut self,
        id: InstanceId,
        preserve_gui_sizes: bool,
    ) -> Option<&mut InstanceNode> {
        self.get_mut_with_gui_options(id, preserve_gui_sizes, true)
    }

    fn get_mut_with_gui_options(
        &mut self,
        id: InstanceId,
        preserve_gui_sizes: bool,
        invalidate_gui: bool,
    ) -> Option<&mut InstanceNode> {
        let (parent, class, animation, object, scene_effect) = {
            let node = self.live(id)?;
            if !phase::allow_datamodel_write(node.class.name()) {
                return None;
            }
            (
                node.parent,
                ComponentClass::of_node(node.class, &node.component),
                is_animation_data(&node.component),
                matches!(node.component, InstanceComponent::Object(_)),
                is_scene_effect(&node.component),
            )
        };
        self.mutation_revision = self.mutation_revision.wrapping_add(1);
        let revision = self.mutation_revision;
        if scene_effect {
            self.scene_effect_revision = self.scene_effect_revision.wrapping_add(1);
        }
        if object {
            self.log_object_write_all(revision, id);
        }
        if animation {
            self.animation_revision = revision;
        }
        if let Some(class) = class {
            self.class_revision[class as usize] = revision;
            if class == ComponentClass::Gui {
                let layer = self.owning_gui_layer(id);
                if invalidate_gui {
                    self.gui_layouts
                        .get_mut()
                        .unwrap_or_else(|p| p.into_inner())
                        .invalidate_with_sizes(layer, preserve_gui_sizes);
                }
                if let Some(trace) = self.gui_write_trace.as_mut() {
                    *trace.entry(id).or_default() += 1;
                }
            }
        }
        if let Some(parent) = parent
            && let Some(parent_node) = self.node(parent)
        {
            parent_node.mutation_revision.set(revision);
        }
        let node = self.node_mut(id).filter(|node| !node.destroyed)?;
        node.mutation_revision.set(revision);
        Some(node)
    }

    pub(crate) fn gui_layout_memo(&self) -> (&RwLock<GuiLayoutMemo>, u64) {
        let fonts = crate::text_metrics::font_generation();
        (
            &self.gui_layouts,
            self.gui_topology_revision.wrapping_add(fonts),
        )
    }

    pub fn gui_special_ids(&self) -> Arc<crate::gui::GuiSpecialIds> {
        let rev = self.class_topology_revision[ComponentClass::Gui as usize];
        GuiLayoutMemo::special_ids(&self.gui_layouts, rev, || {
            let mut out = crate::gui::GuiSpecialIds::default();
            for &id in self.component_ids(ComponentClass::Gui).iter() {
                let Some(node) = self.get(id) else {
                    continue;
                };
                match node.class {
                    ClassId::ScreenGui => out.screens.push(id),
                    ClassId::BillboardGui => out.world_layers.push(id),
                    ClassId::SurfaceGui => {
                        out.world_layers.push(id);
                        out.surfaces.push(id);
                    }
                    _ => {
                        if matches!(
                            &node.component,
                            InstanceComponent::GuiObject(gui) if gui.scene.is_some()
                        ) {
                            out.scene_frames.push(id);
                        }
                    }
                }
            }
            out
        })
    }

    pub(super) fn note_gui_move(
        &mut self,
        moved: &[InstanceId],
        old_parent: Option<InstanceId>,
        parent: Option<InstanceId>,
    ) {
        let is_gui = |node: Option<&InstanceNode>| {
            node.is_some_and(|node| {
                ComponentClass::of_node(node.class, &node.component) == Some(ComponentClass::Gui)
            })
        };
        if !is_gui(old_parent.and_then(|old| self.node(old)))
            && !is_gui(parent.and_then(|new| self.node(new)))
            && !moved.iter().any(|moved| is_gui(self.node(*moved)))
        {
            return;
        }
        let moves_layer = moved.iter().any(|moved| {
            self.node(*moved)
                .is_some_and(|node| matches!(node.component, InstanceComponent::GuiLayer(_)))
        });
        if moves_layer {
            self.gui_topology_revision = self.gui_topology_revision.wrapping_add(1);
            return;
        }
        let layers = [old_parent, parent].map(|at| at.and_then(|at| self.owning_gui_layer(at)));
        let memo = self
            .gui_layouts
            .get_mut()
            .unwrap_or_else(|p| p.into_inner());
        for layer in layers.into_iter().flatten() {
            memo.invalidate(Some(layer));
        }
    }

    pub(super) fn owning_gui_layer(&self, id: InstanceId) -> Option<InstanceId> {
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            let node = self.node(current)?;
            if matches!(node.component, InstanceComponent::GuiLayer(_)) {
                return Some(current);
            }
            cursor = node.parent;
        }
        None
    }
}

fn local_paint_only(before: &GuiObjectComponent, after: &GuiObjectComponent) -> bool {
    let mut painted = before.clone();
    painted.background_color = after.background_color;
    painted.background_transparency = after.background_transparency;
    painted.gui_state = after.gui_state;
    painted.image = after.image.clone();
    if let (Some(painted), Some(after)) = (&mut painted.text, &after.text) {
        painted.text_color = after.text_color;
        painted.text_transparency = after.text_transparency;
        painted.placeholder_color = after.placeholder_color;
    }
    if let (Some(painted), Some(after)) = (&mut painted.scrolling, &after.scrolling) {
        painted.scroll_bar_color = after.scroll_bar_color;
        painted.scroll_bar_opacity = after.scroll_bar_opacity;
    }
    painted == *after
}

fn paint_only(before: &GuiObjectComponent, after: &GuiObjectComponent) -> bool {
    let mut painted = before.clone();
    painted.background_color = after.background_color;
    painted.background_transparency = after.background_transparency;
    painted.opacity = after.opacity;
    painted.border_color = after.border_color;
    painted.gui_state = after.gui_state;
    painted.image = after.image.clone();
    if let (Some(painted), Some(after)) = (&mut painted.text, &after.text) {
        painted.text_color = after.text_color;
        painted.text_transparency = after.text_transparency;
        painted.text_stroke_color = after.text_stroke_color;
        painted.text_stroke_transparency = after.text_stroke_transparency;
        painted.placeholder_color = after.placeholder_color;
    }
    if let (Some(painted), Some(after)) = (&mut painted.scrolling, &after.scrolling) {
        painted.scroll_bar_color = after.scroll_bar_color;
        painted.scroll_bar_opacity = after.scroll_bar_opacity;
    }
    painted == *after
}
