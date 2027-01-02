use asterune_runtime::gui::{
    BackdropBlur, EffectTarget, GuiLayoutComponent, GuiLayoutKind, GuiObjectComponent,
    GuiObjectKind, ShadowCast,
};
use asterune_runtime::instance::{ClassId, InstanceComponent, InstanceId};

use super::effects::Scene;
use crate::render::gui::expand::{render_gui_sequence_with_clipping, render_gui_window_sequence};
use crate::render::gui::set_gui_clock;
use crate::render::gui::types::GuiRenderData;

const SIZE: (u32, u32) = (512, 384);
const BACKGROUND: [f32; 4] = [0.1, 0.2, 0.3, 1.0];

struct Desk {
    scene: Scene,
    dot: InstanceId,
    panel: InstanceId,
    row: InstanceId,
    label: InstanceId,
    glass: InstanceId,
    tile: InstanceId,
}

impl Desk {
    fn component(
        &mut self,
        on: InstanceId,
        kind: GuiLayoutKind,
        configure: impl FnOnce(&mut GuiLayoutComponent),
    ) {
        let mut component = GuiLayoutComponent::new(kind);
        configure(&mut component);
        self.scene.arena.add_gui_component(on, component).unwrap();
    }

    fn text(&mut self, parent: InstanceId, text: &str) -> InstanceId {
        let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
        label.background_transparency = 1.0;
        label.size = [
            asterune_runtime::reflection::UDimValue {
                scale: 0.0,
                offset: 160,
            },
            asterune_runtime::reflection::UDimValue {
                scale: 0.0,
                offset: 24,
            },
        ];
        label.text.as_mut().unwrap().text = text.into();
        let id = self.scene.arena.allocate(
            ClassId::TextLabel,
            "Label",
            InstanceComponent::GuiObject(label),
        );
        self.scene.arena.set_parent(id, Some(parent)).unwrap();
        id
    }

    fn new() -> Self {
        let mut scene = Scene::new();
        let sky = scene.frame(None, [0, 0, 512, 384], [0.2, 0.3, 0.5]);
        let moving = scene.shader(
            "fn shade(input: EffectInput) -> vec4<f32> {\n    return vec4<f32>(fract(input.uv.x + time() * 0.1), input.uv.y, 0.5, 1.0);\n}\n",
        );
        scene.effect(sky, Some(moving), EffectTarget::Fill, |_| {});
        let dot = scene.frame(None, [20, 20, 30, 30], [1.0, 0.9, 0.1]);
        let panel = scene.frame(None, [140, 40, 340, 300], [0.15, 0.15, 0.2]);
        let row = scene.frame(Some(panel), [20, 20, 200, 40], [0.3, 0.3, 0.35]);
        let glass = scene.frame(None, [60, 120, 140, 90], [1.0, 1.0, 1.0]);
        let tile = scene.frame(Some(panel), [60, 150, 200, 100], [0.7, 0.2, 0.3]);
        let inner = scene.frame(Some(tile), [70, 30, 60, 40], [0.1, 0.8, 0.4]);
        scene
            .arena
            .edit_gui(inner, |gui| gui.rotation_degrees = 20.0);
        let invert = scene.shader(
            "fn shade(input: EffectInput) -> vec4<f32> {\n    return sample_layer_px(input.pixel + vec2<f32>(6.0, 0.0));\n}\n",
        );
        scene.effect(tile, Some(invert), EffectTarget::Layer, |effect| {
            effect.overflow = 12.0;
        });
        scene
            .arena
            .edit_gui(glass, |gui| gui.background_transparency = 0.8);
        let mut desk = Self {
            scene,
            dot,
            panel,
            row,
            label: row,
            glass,
            tile: inner,
        };
        desk.component(panel, GuiLayoutKind::Corner, |corner| {
            corner.corner_radius.offset = 18;
        });
        desk.component(panel, GuiLayoutKind::Stroke, |stroke| {
            stroke.stroke_color = [0.9, 0.9, 1.0];
            stroke.stroke_transparency = 0.5;
        });
        desk.component(panel, GuiLayoutKind::Shadow, |shadow| {
            shadow.shadow = ShadowCast {
                color: [0.0; 3],
                opacity: 0.6,
                blur: 24.0,
                spread: 2.0,
                offset: [0.0, 8.0],
                inset: false,
            };
        });
        desk.component(panel, GuiLayoutKind::InnerShadow, |shadow| {
            shadow.shadow = ShadowCast {
                color: [1.0; 3],
                opacity: 0.4,
                blur: 6.0,
                spread: 1.0,
                offset: [2.0, 3.0],
                inset: true,
            };
        });
        desk.component(glass, GuiLayoutKind::Corner, |corner| {
            corner.corner_radius.offset = 12;
        });
        desk.component(glass, GuiLayoutKind::Backdrop, |glass| {
            glass.backdrop = BackdropBlur {
                blur: 8.0,
                saturation: 1.3,
            };
        });
        desk.label = desk.text(row, "Before");
        desk
    }

    fn data(&self) -> GuiRenderData {
        GuiRenderData::from_arena(&self.scene.arena, SIZE, (0.0, 0.0, 0.0, 0.0))
    }

    /// Every kind of change, one a frame.
    fn frames(mut self) -> Vec<(&'static str, f32, GuiRenderData)> {
        let mut frames = vec![("first", 3.0, self.data()), ("still", 3.0, self.data())];
        let arena = &mut self.scene.arena;
        arena.edit_gui(self.dot, |gui| gui.position[0].offset = 42);
        frames.push(("moved beside the glass", 3.0, self.data()));
        let arena = &mut self.scene.arena;
        arena.edit_gui(self.row, |gui| gui.background_color = [0.5, 0.4, 0.35]);
        frames.push(("recolored on the panel", 3.0, self.data()));
        let arena = &mut self.scene.arena;
        arena.edit_gui(self.label, |gui| {
            gui.text.as_mut().unwrap().text = "After it".into();
        });
        frames.push(("text", 3.0, self.data()));
        let arena = &mut self.scene.arena;
        arena.edit_gui(self.tile, |gui| gui.rotation_degrees = 35.0);
        frames.push(("turned inside a layer", 3.0, self.data()));
        let added = self
            .scene
            .frame(Some(self.panel), [180, 80, 90, 50], [0.9, 0.5, 0.1]);
        frames.push(("added", 3.0, self.data()));
        let arena = &mut self.scene.arena;
        arena.edit_gui(added, |gui| gui.z_index = -3);
        arena.edit_gui(self.panel, |gui| gui.position[0].offset = 120);
        frames.push(("panel moved", 3.0, self.data()));
        let arena = &mut self.scene.arena;
        arena.edit_gui(self.glass, |gui| gui.visible = false);
        frames.push(("glass hidden", 3.0, self.data()));
        let arena = &mut self.scene.arena;
        arena.edit_gui(self.panel, |gui| gui.background_transparency = 0.5);
        frames.push(("panel see-through", 3.0, self.data()));
        frames.push(("effect moved on", 8.0, self.data()));
        frames
    }
}

fn worst(a: &[u8], b: &[u8]) -> (u8, usize) {
    let off = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
    (
        off.clone().max().unwrap_or(0),
        off.filter(|&off| off > 1).count(),
    )
}

#[test]
fn window_frames_match_full_redraws() {
    let frames = Desk::new().frames();
    let timed: Vec<(f32, GuiRenderData)> = frames
        .iter()
        .map(|(_, at, data)| (*at, data.clone()))
        .collect();
    let Some(shown) = render_gui_window_sequence(&timed, SIZE, BACKGROUND) else {
        return;
    };
    let whole: Vec<Vec<u8>> = timed
        .iter()
        .map(|(at, data)| {
            set_gui_clock(Some(*at));
            let drawn = render_gui_sequence_with_clipping(
                std::slice::from_ref(data),
                SIZE,
                BACKGROUND,
                false,
            );
            drawn.expect("the same adapter").0.remove(0)
        })
        .collect();
    set_gui_clock(None);
    for (index, (name, ..)) in frames.iter().enumerate() {
        let (most, count) = worst(&shown[index], &whole[index]);
        assert!(most <= 1, "{name}: {count} bytes differ by up to {most}");
    }
    for (index, (name, ..)) in frames.iter().enumerate().skip(2) {
        assert_ne!(shown[index - 1], shown[index], "{name} changes nothing");
    }
}
