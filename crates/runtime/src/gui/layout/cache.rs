use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

use rustc_hash::FxHashMap;

use super::{GuiClipRect, GuiLayoutRect};
use crate::instance::InstanceId;
use crate::phase;

const CAPACITY: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
struct MemoKey {
    root: InstanceId,
    canvas: [u32; 4],
    enabled: bool,
}

impl MemoKey {
    fn new(root: InstanceId, canvas: GuiClipRect, enabled: bool) -> Self {
        Self {
            root,
            canvas: [
                canvas.x.to_bits(),
                canvas.y.to_bits(),
                canvas.w.to_bits(),
                canvas.h.to_bits(),
            ],
            enabled,
        }
    }
}

struct MemoEntry {
    key: MemoKey,
    layouts: Arc<Vec<GuiLayoutRect>>,
    index: Option<FxHashMap<InstanceId, u32>>,
    paint_stale: bool,
}

struct AutomaticSizes {
    key: MemoKey,
    topology: u64,
    settled: bool,
    sizes: Arc<FxHashMap<InstanceId, [f32; 2]>>,
}

#[derive(Default)]
pub struct GuiSpecialIds {
    pub screens: Vec<InstanceId>,
    pub world_layers: Vec<InstanceId>,
    pub surfaces: Vec<InstanceId>,
    pub scene_frames: Vec<InstanceId>,
}

#[derive(Default)]
pub struct GuiLayoutMemo {
    topology: Option<u64>,
    entries: Vec<MemoEntry>,
    automatic: Vec<AutomaticSizes>,
    special: Option<(u64, Arc<GuiSpecialIds>)>,
}

impl GuiLayoutMemo {
    pub(crate) fn special_ids(
        memo: &RwLock<Self>,
        revision: u64,
        build: impl FnOnce() -> GuiSpecialIds,
    ) -> Arc<GuiSpecialIds> {
        {
            let guard = read(memo);
            if let Some((stored, ids)) = &guard.special
                && *stored == revision
            {
                return Arc::clone(ids);
            }
        }
        let ids = Arc::new(build());
        let mut guard = write(memo);
        guard.special = Some((revision, Arc::clone(&ids)));
        ids
    }
    /// Fixed-size text edits do not move rectangles, clips, or descendants.
    /// Update only the cached paint data. Held shared snapshots stay immutable.
    pub(crate) fn update_text(&mut self, id: InstanceId, text: &str) {
        for entry in &mut self.entries {
            entry.ensure_index();
            let Some(&slot) = entry.index.as_ref().and_then(|index| index.get(&id)) else {
                continue;
            };
            if let Some(properties) = Arc::make_mut(&mut entry.layouts)[slot as usize]
                .component
                .text
                .as_mut()
            {
                properties.text.clear();
                properties.text.push_str(text);
            }
        }
    }

    pub(crate) fn update_local_paint(
        &mut self,
        id: InstanceId,
        source: &crate::gui::GuiObjectComponent,
    ) {
        for entry in &mut self.entries {
            entry.ensure_index();
            let Some(&slot) = entry.index.as_ref().and_then(|index| index.get(&id)) else {
                continue;
            };
            let dst = &mut Arc::make_mut(&mut entry.layouts)[slot as usize].component;
            dst.background_color = source.background_color;
            dst.background_transparency = source.background_transparency;
            dst.gui_state = source.gui_state;
            dst.image = source.image.clone();
            if let (Some(dst_text), Some(src_text)) = (&mut dst.text, &source.text) {
                dst_text.text_color = src_text.text_color;
                dst_text.text_transparency = src_text.text_transparency;
                dst_text.placeholder_color = src_text.placeholder_color;
            }
            if let (Some(dst_scroll), Some(src_scroll)) = (&mut dst.scrolling, &source.scrolling) {
                dst_scroll.scroll_bar_color = src_scroll.scroll_bar_color;
                dst_scroll.scroll_bar_opacity = src_scroll.scroll_bar_opacity;
            }
        }
    }

    pub fn invalidate(&mut self, layer: Option<InstanceId>) {
        self.invalidate_with_sizes(layer, false);
    }

    pub(crate) fn invalidate_paint(&mut self, layer: Option<InstanceId>) {
        for entry in &mut self.entries {
            if layer.is_none_or(|layer| entry.key.root == layer) {
                entry.paint_stale = true;
            }
        }
    }

    pub(crate) fn invalidate_with_sizes(
        &mut self,
        layer: Option<InstanceId>,
        preserve_sizes: bool,
    ) {
        match layer {
            Some(layer) => self.entries.retain(|entry| entry.key.root != layer),
            None => self.entries.clear(),
        }
        if !preserve_sizes {
            for entry in &mut self.automatic {
                if layer.is_none_or(|layer| entry.key.root == layer) {
                    entry.settled = false;
                }
            }
        }
    }

    fn get(&mut self, topology: u64, key: MemoKey) -> Option<Arc<Vec<GuiLayoutRect>>> {
        if self.topology != Some(topology) {
            self.topology = Some(topology);
            self.entries.clear();
            return None;
        }
        let position = self
            .entries
            .iter()
            .position(|entry| entry.key == key && !entry.paint_stale)?;
        let entry = self.entries.remove(position);
        let layouts = Arc::clone(&entry.layouts);
        self.entries.push(entry);
        Some(layouts)
    }

    fn store(
        &mut self,
        topology: u64,
        key: MemoKey,
        layouts: Arc<Vec<GuiLayoutRect>>,
        settled: bool,
    ) {
        if self.topology != Some(topology) {
            self.topology = Some(topology);
            self.entries.clear();
        }
        self.entries.retain(|entry| entry.key != key);
        if self.entries.len() >= CAPACITY {
            self.entries.remove(0);
        }
        self.entries.push(MemoEntry {
            key,
            layouts: Arc::clone(&layouts),
            index: None,
            paint_stale: false,
        });
        self.automatic.retain(|known| known.key != key);
        if !settled {
            return;
        }
        if self.automatic.len() >= CAPACITY {
            self.automatic.remove(0);
        }
        self.automatic.push(AutomaticSizes {
            key,
            topology,
            settled: true,
            sizes: Arc::new(
                layouts
                    .iter()
                    .filter(|rect| rect.component.automatic_size != 0)
                    .map(|rect| (rect.instance_id, [rect.w, rect.h]))
                    .collect(),
            ),
        });
    }

    fn rect(&mut self, topology: u64, key: MemoKey, id: InstanceId) -> Option<GuiLayoutRect> {
        if self.topology != Some(topology) {
            self.topology = Some(topology);
            self.entries.clear();
            return None;
        }
        let entry = self.entries.iter_mut().find(|entry| entry.key == key)?;
        entry.ensure_index();
        let slot = *entry.index.as_ref()?.get(&id)? as usize;
        entry.layouts.get(slot).cloned()
    }

    fn peek(&self, topology: u64, key: MemoKey) -> Option<Arc<Vec<GuiLayoutRect>>> {
        if self.topology != Some(topology) {
            return None;
        }
        self.entries
            .iter()
            .find(|entry| entry.key == key && !entry.paint_stale)
            .map(|entry| Arc::clone(&entry.layouts))
    }

    fn peek_rect(&self, topology: u64, key: MemoKey, id: InstanceId) -> Option<GuiLayoutRect> {
        if self.topology != Some(topology) {
            return None;
        }
        let entry = self.entries.iter().find(|entry| entry.key == key)?;
        let slot = *entry.index.as_ref()?.get(&id)? as usize;
        entry.layouts.get(slot).cloned()
    }
}

pub(in crate::gui) fn warm(
    memo: &RwLock<GuiLayoutMemo>,
    topology: u64,
    root: InstanceId,
    canvas: GuiClipRect,
    enabled: bool,
    resolve: impl FnOnce() -> (Vec<GuiLayoutRect>, bool),
) {
    cached(memo, topology, root, canvas, enabled, resolve);
    let key = MemoKey::new(root, canvas, enabled);
    if let Some(entry) = write(memo)
        .entries
        .iter_mut()
        .find(|entry| entry.key == key)
    {
        entry.ensure_index();
    }
}

pub(super) fn automatic_sizes(
    memo: &RwLock<GuiLayoutMemo>,
    topology: u64,
    root: InstanceId,
    canvas: GuiClipRect,
    enabled: bool,
) -> Option<(Arc<FxHashMap<InstanceId, [f32; 2]>>, bool)> {
    let key = MemoKey::new(root, canvas, enabled);
    read(memo)
        .automatic
        .iter()
        .find(|known| known.key == key)
        .map(|entry| {
            (
                Arc::clone(&entry.sizes),
                entry.settled && entry.topology == topology,
            )
        })
}

impl MemoEntry {
    fn ensure_index(&mut self) {
        if self.index.is_none() {
            self.index = Some(
                self.layouts
                    .iter()
                    .enumerate()
                    .map(|(slot, layout)| (layout.instance_id, slot as u32))
                    .collect(),
            );
        }
    }
}

fn read(lock: &RwLock<GuiLayoutMemo>) -> RwLockReadGuard<'_, GuiLayoutMemo> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write(lock: &RwLock<GuiLayoutMemo>) -> RwLockWriteGuard<'_, GuiLayoutMemo> {
    lock.write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn cached(
    memo: &RwLock<GuiLayoutMemo>,
    topology: u64,
    root: InstanceId,
    canvas: GuiClipRect,
    enabled: bool,
    resolve: impl FnOnce() -> (Vec<GuiLayoutRect>, bool),
) -> Arc<Vec<GuiLayoutRect>> {
    let key = MemoKey::new(root, canvas, enabled);
    if phase::in_parallel() {
        if let Some(hit) = read(memo).peek(topology, key) {
            return hit;
        }
        phase::note_cache_rebuild("the GUI layout memo");
        return Arc::new(resolve().0);
    }
    if let Some(hit) = write(memo).get(topology, key) {
        return hit;
    }
    let (layouts, settled) = resolve();
    let layouts = Arc::new(layouts);
    write(memo).store(topology, key, Arc::clone(&layouts), settled);
    layouts
}

pub(super) fn cached_rect(
    memo: &RwLock<GuiLayoutMemo>,
    topology: u64,
    root: InstanceId,
    canvas: GuiClipRect,
    enabled: bool,
    id: InstanceId,
    resolve: impl FnOnce() -> (Vec<GuiLayoutRect>, bool),
) -> Option<GuiLayoutRect> {
    let key = MemoKey::new(root, canvas, enabled);
    if phase::in_parallel() {
        if let Some(rect) = read(memo).peek_rect(topology, key, id) {
            return Some(rect);
        }
        phase::note_cache_rebuild("the GUI layout memo");
        return resolve()
            .0
            .into_iter()
            .find(|layout| layout.instance_id == id);
    }
    if let Some(rect) = write(memo).rect(topology, key, id) {
        return Some(rect);
    }
    cached(memo, topology, root, canvas, enabled, resolve);
    write(memo).rect(topology, key, id)
}

#[cfg(test)]
mod tests;
