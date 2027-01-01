use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use glam::{Quat, Vec2, Vec3};

use crate::animation::easing::bounce_out;
use crate::instance::{InstanceComponent, InstanceId};
use crate::reflection::UDimValue;
use crate::world::model::{EventLog, World};

const PI_HALF: f32 = std::f32::consts::FRAC_PI_2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TweenValue {
    Number(f32),
    Vec3(Vec3),
    Color([f32; 3]),
    UDim2([UDimValue; 2]),
    Vec2(Vec2),
    UDim(UDimValue),
    Transform(Vec3, Quat),
}

impl TweenValue {
    pub fn lerp(start: Self, goal: Self, factor: f32) -> Self {
        let udim = |a: UDimValue, b: UDimValue| UDimValue {
            scale: a.scale + (b.scale - a.scale) * factor,
            offset: (a.offset as f32 + (b.offset - a.offset) as f32 * factor).round() as i32,
        };
        match (start, goal) {
            (Self::Number(a), Self::Number(b)) => Self::Number(a + (b - a) * factor),
            (Self::Vec3(a), Self::Vec3(b)) => Self::Vec3(a + (b - a) * factor),
            (Self::Color(a), Self::Color(b)) => Self::Color([
                a[0] + (b[0] - a[0]) * factor,
                a[1] + (b[1] - a[1]) * factor,
                a[2] + (b[2] - a[2]) * factor,
            ]),
            (Self::Vec2(a), Self::Vec2(b)) => Self::Vec2(a + (b - a) * factor),
            (Self::UDim(a), Self::UDim(b)) => Self::UDim(udim(a, b)),
            (Self::Transform(ap, ar), Self::Transform(bp, br)) => {
                Self::Transform(ap + (bp - ap) * factor, ar.slerp(br, factor))
            }
            (Self::UDim2(a), Self::UDim2(b)) => Self::UDim2([udim(a[0], b[0]), udim(a[1], b[1])]),
            _ => goal,
        }
    }

    pub fn same_kind(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaybackState {
    Begin,
    Playing,
    Paused,
    Cancelled,
    Completed,
    Delayed,
}

impl PlaybackState {
    pub fn enum_value(self) -> u32 {
        match self {
            Self::Begin => 0,
            Self::Paused => 1,
            Self::Playing => 2,
            Self::Cancelled => 3,
            Self::Completed => 4,
            Self::Delayed => 5,
        }
    }

    pub fn enum_name(self) -> &'static str {
        match self {
            Self::Begin => "Begin",
            Self::Delayed => "Delayed",
            Self::Playing => "Playing",
            Self::Paused => "Paused",
            Self::Completed => "Completed",
            Self::Cancelled => "Cancelled",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TweenInfo {
    pub time: f32,
    pub style: &'static str,
    pub direction: &'static str,
    pub repeat_count: i32,
    pub reverses: bool,
    pub delay: f32,
}

impl Default for TweenInfo {
    fn default() -> Self {
        Self {
            time: 1.0,
            style: "Quad",
            direction: "Out",
            repeat_count: 0,
            reverses: false,
            delay: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TweenId(pub(crate) u64);

#[derive(Clone, Debug, PartialEq)]
pub struct TweenGoal {
    pub name: String,
    pub start: TweenValue,
    pub goal: TweenValue,
    pub generic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TweenEvent {
    pub tween: TweenId,
    pub state: PlaybackState,
}

#[derive(Debug)]
struct Tween {
    target: InstanceId,
    info: TweenInfo,
    goals: Vec<TweenGoal>,
    state: PlaybackState,
    active: bool,
    delay_left: f32,
    elapsed: f32,
    reversing: bool,
    repeats_left: i32,
    release_when_done: bool,
    planned: Vec<(String, TweenValue)>,
    component: Option<(crate::instance::object::ComponentKind, u64)>,
}

#[derive(Debug, Default)]
pub(crate) struct Tweens {
    next: u64,
    tweens: BTreeMap<TweenId, Tween>,
    events: EventLog<TweenEvent>,
    generic_writes: Vec<(InstanceId, String, TweenValue)>,
    released: Arc<Mutex<Vec<TweenId>>>,
}

impl World {
    pub fn create_tween(&mut self, target: InstanceId, info: TweenInfo) -> TweenId {
        let tweens = &mut self.tweens;
        tweens.next += 1;
        let id = TweenId(tweens.next);
        tweens.tweens.insert(
            id,
            Tween {
                target,
                info,
                goals: Vec::new(),
                state: PlaybackState::Begin,
                active: false,
                delay_left: 0.0,
                elapsed: 0.0,
                reversing: false,
                repeats_left: 0,
                release_when_done: false,
                planned: Vec::new(),
                component: None,
            },
        );
        id
    }

    pub fn plan_tween(
        &mut self,
        target: InstanceId,
        info: TweenInfo,
        goals: Vec<(String, TweenValue)>,
    ) -> Result<TweenId, String> {
        if self.node(target).is_none() {
            return Err("the instance is destroyed".into());
        }
        for (name, goal) in &goals {
            let start = read_tween_property(self, target, name)?;
            if !start.same_kind(goal) {
                return Err(format!("{name}'s goal is not the kind of value it holds"));
            }
        }
        let id = self.create_tween(target, info);
        if let Some(tween) = self.tweens.tweens.get_mut(&id) {
            tween.planned = goals;
        }
        Ok(id)
    }

    pub fn play_planned_tween(&mut self, id: TweenId, more: Vec<TweenGoal>) -> Result<(), String> {
        let Some(tween) = self.tweens.tweens.get(&id) else {
            return Err("the tween is gone".into());
        };
        if tween.active
            && matches!(
                tween.state,
                PlaybackState::Paused | PlaybackState::Playing | PlaybackState::Delayed
            )
        {
            self.play_tween(id, Vec::new());
            return Ok(());
        }
        let target = tween.target;
        let planned = tween.planned.clone();
        let mut goals = Vec::with_capacity(planned.len() + more.len());
        for (name, goal) in planned {
            let start = read_tween_property(self, target, &name)?;
            goals.push(TweenGoal {
                name,
                start,
                goal,
                generic: false,
            });
        }
        goals.extend(more);
        self.play_tween(id, goals);
        Ok(())
    }

    pub fn release_tween(&mut self, id: TweenId) {
        match self.tweens.tweens.get_mut(&id) {
            Some(tween) if tween.active => tween.release_when_done = true,
            _ => {
                self.tweens.tweens.remove(&id);
            }
        }
    }

    pub fn play_tween(&mut self, id: TweenId, goals: Vec<TweenGoal>) {
        let Some(tween) = self.tweens.tweens.get_mut(&id) else {
            return;
        };
        match tween.state {
            PlaybackState::Paused if tween.active => {
                tween.state = PlaybackState::Playing;
                return;
            }
            PlaybackState::Playing | PlaybackState::Delayed if tween.active => return,
            _ => {}
        }
        let delay = tween.info.delay.max(0.0);
        tween.goals = goals;
        tween.active = true;
        tween.delay_left = delay;
        tween.elapsed = 0.0;
        tween.reversing = false;
        tween.repeats_left = tween.info.repeat_count;
        tween.state = if delay > 0.0 {
            PlaybackState::Delayed
        } else {
            PlaybackState::Playing
        };
    }

    pub fn tween_is_active(&self, id: TweenId) -> bool {
        self.tweens
            .tweens
            .get(&id)
            .is_some_and(|tween| tween.active)
    }

    pub fn pause_tween(&mut self, id: TweenId) {
        if let Some(tween) = self.tweens.tweens.get_mut(&id)
            && matches!(tween.state, PlaybackState::Playing | PlaybackState::Delayed)
        {
            tween.state = PlaybackState::Paused;
        }
    }

    pub fn bind_tween_component(
        &mut self,
        id: TweenId,
        kind: crate::instance::object::ComponentKind,
        stamp: u64,
    ) {
        if let Some(tween) = self.tweens.tweens.get_mut(&id) {
            tween.component = Some((kind, stamp));
        }
    }

    pub fn cancel_tween(&mut self, id: TweenId) {
        if let Some(tween) = self.tweens.tweens.get_mut(&id) {
            tween.state = PlaybackState::Cancelled;
            tween.active = false;
            if tween.release_when_done {
                self.tweens.tweens.remove(&id);
            }
        }
    }

    pub fn tween_state(&self, id: TweenId) -> Option<PlaybackState> {
        self.tweens.tweens.get(&id).map(|tween| tween.state)
    }

    pub fn active_tween_count(&self) -> usize {
        self.tweens
            .tweens
            .values()
            .filter(|tween| tween.active)
            .count()
    }

    #[doc(hidden)]
    pub fn tween_release_queue(&self) -> Arc<Mutex<Vec<TweenId>>> {
        Arc::clone(&self.tweens.released)
    }

    pub fn start_tween(
        &mut self,
        target: InstanceId,
        info: TweenInfo,
        goals: Vec<(String, TweenValue)>,
    ) -> Result<TweenId, String> {
        let mut resolved = Vec::with_capacity(goals.len());
        for (name, goal) in goals {
            let start = read_tween_property(self, target, &name)?;
            if !start.same_kind(&goal) {
                return Err(format!("{name}'s goal is not the kind of value it holds"));
            }
            resolved.push(TweenGoal {
                name,
                start,
                goal,
                generic: false,
            });
        }
        let id = self.create_tween(target, info);
        if let Some(tween) = self.tweens.tweens.get_mut(&id) {
            tween.release_when_done = true;
        }
        self.play_tween(id, resolved);
        Ok(id)
    }

    pub fn tween_events(&self) -> &EventLog<TweenEvent> {
        &self.tweens.events
    }

    pub fn take_generic_tween_writes(&mut self) -> Vec<(InstanceId, String, TweenValue)> {
        std::mem::take(&mut self.tweens.generic_writes)
    }

    pub(crate) fn begin_frame_tweens(&mut self) {
        self.tweens.events.begin_frame();
    }

    pub fn step_tweens(&mut self, dt: f32) {
        let released: Vec<TweenId> = std::mem::take(
            &mut *self
                .tweens
                .released
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for id in released {
            match self.tweens.tweens.get_mut(&id) {
                Some(tween) if tween.active => tween.release_when_done = true,
                _ => {
                    self.tweens.tweens.remove(&id);
                }
            }
        }
        let gone: Vec<TweenId> = self
            .tweens
            .tweens
            .iter()
            .filter(|(_, tween)| tween.active)
            .filter(|(_, tween)| {
                tween.component.is_some_and(|(kind, stamp)| {
                    self.instances().builtin_stamp(tween.target, kind) != Some(stamp)
                })
            })
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.cancel_tween(id);
        }
        let mut writes: Vec<(InstanceId, String, TweenValue, bool)> = Vec::new();
        let mut finished = Vec::new();
        for (id, tween) in &mut self.tweens.tweens {
            if !tween.active || tween.state == PlaybackState::Paused {
                continue;
            }
            if tween.delay_left > 0.0 {
                tween.delay_left -= dt;
                if tween.delay_left > 0.0 {
                    tween.state = PlaybackState::Delayed;
                    continue;
                }
                tween.elapsed += -tween.delay_left;
                tween.delay_left = 0.0;
                for goal in &tween.goals {
                    writes.push((tween.target, goal.name.clone(), goal.start, goal.generic));
                }
            } else {
                tween.elapsed += dt;
            }
            tween.state = PlaybackState::Playing;
            if tween.elapsed < tween.info.time {
                let alpha = tween_alpha(
                    tween.info.style,
                    tween.info.direction,
                    tween.elapsed / tween.info.time,
                );
                for goal in &tween.goals {
                    let (from, to) = if tween.reversing {
                        (goal.goal, goal.start)
                    } else {
                        (goal.start, goal.goal)
                    };
                    writes.push((
                        tween.target,
                        goal.name.clone(),
                        TweenValue::lerp(from, to, alpha),
                        goal.generic,
                    ));
                }
                continue;
            }
            for goal in &tween.goals {
                let end = if tween.reversing {
                    goal.start
                } else {
                    goal.goal
                };
                writes.push((tween.target, goal.name.clone(), end, goal.generic));
            }
            let overflow = tween.elapsed - tween.info.time;
            if tween.info.reverses && !tween.reversing {
                tween.reversing = true;
                tween.elapsed = overflow;
                continue;
            }
            if tween.repeats_left != 0 {
                if tween.repeats_left > 0 {
                    tween.repeats_left -= 1;
                }
                tween.reversing = false;
                tween.elapsed = overflow;
                continue;
            }
            tween.state = PlaybackState::Completed;
            tween.active = false;
            finished.push((*id, tween.release_when_done));
        }
        for (target, name, value, generic) in writes {
            if generic {
                self.tweens.generic_writes.push((target, name, value));
            } else {
                write_tween_property(self, target, &name, value);
            }
        }
        for (id, release) in finished {
            self.tweens.events.push(TweenEvent {
                tween: id,
                state: PlaybackState::Completed,
            });
            if release {
                self.tweens.tweens.remove(&id);
            }
        }
    }
}

fn bounce_in(t: f32) -> f32 {
    1.0 - bounce_out(1.0 - t)
}

fn spring_alpha(t: f32, decay: f32, freq: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    1.0 - (-decay * t).exp() * (freq * t).cos()
}

pub fn tween_alpha(style: &str, direction: &str, t: f32) -> f32 {
    match style {
        "Linear" => t,
        "Sine" => match direction {
            "In" => 1.0 - (t * PI_HALF).cos(),
            "InOut" => -0.5 * ((std::f32::consts::PI * t).cos() - 1.0),
            _ => (t * PI_HALF).sin(),
        },
        "Back" => {
            let s = 1.70158_f32;
            match direction {
                "In" => t * t * ((s + 1.0) * t - s),
                "InOut" => {
                    let t2 = t / 0.5;
                    if t2 < 1.0 {
                        0.5 * t2 * t2 * (((s * 1.525) + 1.0) * t2 - s * 1.525)
                    } else {
                        let t2 = t2 - 2.0;
                        0.5 * (t2 * t2 * (((s * 1.525) + 1.0) * t2 + s * 0.1525) + 2.0)
                    }
                }
                _ => {
                    let t = t - 1.0;
                    t * t * ((s + 1.0) * t + s) + 1.0
                }
            }
        }
        "Quad" => match direction {
            "In" => t * t,
            "InOut" => {
                let t2 = t / 0.5;
                if t2 < 1.0 {
                    0.5 * t2 * t2
                } else {
                    -0.5 * ((t2 - 1.0) * (t2 - 3.0) - 1.0)
                }
            }
            _ => -t * (t - 2.0),
        },
        "Quart" => match direction {
            "In" => t.powi(4),
            "InOut" => {
                let t2 = t / 0.5;
                if t2 < 1.0 {
                    0.5 * t2.powi(4)
                } else {
                    -0.5 * ((t2 - 2.0).powi(4) - 2.0)
                }
            }
            _ => -((t - 1.0).powi(4) - 1.0),
        },
        "Quint" => match direction {
            "In" => t.powi(5),
            "InOut" => {
                let t2 = t / 0.5;
                if t2 < 1.0 {
                    0.5 * t2.powi(5)
                } else {
                    0.5 * ((t2 - 2.0).powi(5) + 2.0)
                }
            }
            _ => (t - 1.0).powi(5) + 1.0,
        },
        "Bounce" => match direction {
            "In" => bounce_in(t),
            "InOut" => {
                if t < 0.5 {
                    bounce_in(t * 2.0) * 0.5
                } else {
                    bounce_out(t * 2.0 - 1.0) * 0.5 + 0.5
                }
            }
            _ => bounce_out(t),
        },
        "Spring" => spring_alpha(t, 5.6, 6.3),
        "SpringBouncy" => spring_alpha(t, 4.5, 7.6),
        "Elastic" => {
            if t <= 0.0 {
                return 0.0;
            }
            if t >= 1.0 {
                return 1.0;
            }
            match direction {
                "In" => {
                    let p = 0.3_f32;
                    let s = p / 4.0;
                    let t = t - 1.0;
                    -(2.0_f32.powf(10.0 * t) * ((t - s) * PI_HALF / p).sin())
                }
                "InOut" => {
                    let p = 0.3 * 1.5_f32;
                    let s = p / 4.0;
                    let t2 = t / 0.5;
                    if t2 < 1.0 {
                        let t2 = t2 - 1.0;
                        -0.5 * 2.0_f32.powf(10.0 * t2) * ((t2 - s) * PI_HALF / p).sin()
                    } else {
                        let t2 = t2 - 1.0;
                        1.0 + 0.5 * 2.0_f32.powf(-10.0 * t2) * ((t2 - s) * PI_HALF / p).sin()
                    }
                }
                _ => {
                    let p = 0.3_f32;
                    let s = p / 4.0;
                    1.0 + 2.0_f32.powf(-10.0 * t) * ((t - s) * PI_HALF / p).sin()
                }
            }
        }
        _ => t,
    }
}

pub fn read_tween_property(
    world: &World,
    id: InstanceId,
    name: &str,
) -> Result<TweenValue, String> {
    let node = world
        .node(id)
        .ok_or_else(|| "Tween target is destroyed".to_owned())?;
    let needs = |what: &str| format!("{name} requires {what}");
    match (name, &node.component) {
        ("Position", InstanceComponent::Object(_)) => Ok(TweenValue::Vec3(
            world
                .world_pose(id)
                .ok_or_else(|| needs("an Object"))?
                .position,
        )),
        ("Transform", InstanceComponent::Object(_)) => {
            let pose = world.world_pose(id).ok_or_else(|| needs("an Object"))?;
            Ok(TweenValue::Transform(pose.position, pose.rotation))
        }
        ("Geometry.Size", InstanceComponent::Object(object)) => Ok(TweenValue::Vec3(
            object
                .geometry
                .as_ref()
                .ok_or_else(|| needs("a Geometry"))?
                .size,
        )),
        ("Renderable.Transparency", InstanceComponent::Object(object)) => Ok(TweenValue::Number(
            object
                .renderable
                .as_ref()
                .ok_or_else(|| needs("a Renderable"))?
                .transparency,
        )),
        ("Renderable.Color", InstanceComponent::Object(object)) => {
            let color = object
                .renderable
                .as_ref()
                .ok_or_else(|| needs("a Renderable"))?
                .color;
            Ok(TweenValue::Color([color[0], color[1], color[2]]))
        }
        ("Position", InstanceComponent::GuiObject(gui)) => Ok(TweenValue::UDim2(gui.position)),
        ("Size", InstanceComponent::GuiObject(gui)) => Ok(TweenValue::UDim2(gui.size)),
        ("BackgroundTransparency", InstanceComponent::GuiObject(gui)) => {
            Ok(TweenValue::Number(gui.background_transparency))
        }
        ("Opacity", InstanceComponent::GuiObject(gui)) => Ok(TweenValue::Number(gui.opacity)),
        ("TextTransparency", InstanceComponent::GuiObject(gui)) => Ok(TweenValue::Number(
            gui.text
                .as_ref()
                .ok_or_else(|| needs("text"))?
                .text_transparency,
        )),
        ("ImageTransparency", InstanceComponent::GuiObject(gui)) => Ok(TweenValue::Number(
            gui.image
                .as_ref()
                .ok_or_else(|| needs("an image"))?
                .image_transparency,
        )),
        ("TextStrokeTransparency", InstanceComponent::GuiObject(gui)) => Ok(TweenValue::Number(
            gui.text
                .as_ref()
                .ok_or_else(|| needs("text"))?
                .text_stroke_transparency,
        )),
        ("Rotation", InstanceComponent::GuiObject(gui)) => {
            Ok(TweenValue::Number(gui.rotation_degrees))
        }
        ("CornerRadius", InstanceComponent::GuiObject(gui)) => {
            Ok(TweenValue::Number(gui.corner_radius))
        }
        ("BackgroundColor", InstanceComponent::GuiObject(gui)) => {
            Ok(TweenValue::Color(gui.background_color))
        }
        ("BorderColor", InstanceComponent::GuiObject(gui)) => {
            Ok(TweenValue::Color(gui.border_color))
        }
        ("TextColor", InstanceComponent::GuiObject(gui)) => Ok(TweenValue::Color(
            gui.text.as_ref().ok_or_else(|| needs("text"))?.text_color,
        )),
        ("ImageColor", InstanceComponent::GuiObject(gui)) => Ok(TweenValue::Color(
            gui.image
                .as_ref()
                .ok_or_else(|| needs("an image"))?
                .image_color,
        )),
        ("TextStrokeColor", InstanceComponent::GuiObject(gui)) => Ok(TweenValue::Color(
            gui.text
                .as_ref()
                .ok_or_else(|| needs("text"))?
                .text_stroke_color,
        )),
        _ => Err(format!(
            "{name} is not a tweenable property on this Instance"
        )),
    }
}

pub fn write_tween_property(
    world: &mut World,
    id: InstanceId,
    name: &str,
    value: TweenValue,
) -> bool {
    let applied = match world.node(id).map(|node| &node.component) {
        Some(InstanceComponent::GuiObject(_)) => world
            .instances_mut()
            .edit_gui(id, |gui| write_gui_tween(gui, name, value))
            .unwrap_or(false),
        Some(InstanceComponent::Object(_)) => {
            use crate::instance::object::{ComponentKind, Pose};
            match value {
                TweenValue::Vec3(v) if name == "Position" => {
                    let rotation = world
                        .world_pose(id)
                        .map_or(Quat::IDENTITY, |pose| pose.rotation);
                    world.place(id, |arena| {
                        arena.set_world_frame(id, Pose::new(v, rotation))
                    })
                }
                TweenValue::Transform(position, rotation) if name == "Transform" => world
                    .place(id, |arena| {
                        arena.set_world_frame(id, Pose::new(position, rotation))
                    }),
                TweenValue::Vec3(v) if name == "Geometry.Size" => world
                    .instances_mut()
                    .edit_builtin(id, ComponentKind::Geometry, |object| {
                        if let Some(geometry) = object.geometry.as_mut() {
                            geometry.size = v.max(Vec3::splat(0.05));
                        }
                    })
                    .is_some(),
                TweenValue::Number(v) if name == "Renderable.Transparency" => world
                    .instances_mut()
                    .edit_builtin(id, ComponentKind::Renderable, |object| {
                        if let Some(renderable) = object.renderable.as_mut() {
                            renderable.transparency = v.clamp(0.0, 1.0);
                        }
                    })
                    .is_some(),
                TweenValue::Color([r, g, b]) if name == "Renderable.Color" => world
                    .instances_mut()
                    .edit_builtin(id, ComponentKind::Renderable, |object| {
                        if let Some(renderable) = object.renderable.as_mut() {
                            renderable.color = [r, g, b, renderable.color[3]];
                        }
                    })
                    .is_some(),
                _ => false,
            }
        }
        _ => false,
    };
    if applied {
        world.instances_mut().notify_changed(id, name.to_owned());
    }
    applied
}

fn write_gui_tween(
    gui: &mut crate::gui::GuiObjectComponent,
    name: &str,
    value: TweenValue,
) -> bool {
    let unit = |v: f32| v.clamp(0.0, 1.0);
    let colour = |v: [f32; 3]| v.map(|channel| channel.clamp(0.0, 1.0));
    match value {
        TweenValue::UDim2(v) if name == "Position" => {
            gui.position = v;
            true
        }
        TweenValue::UDim2(v) if name == "Size" => {
            gui.size = v;
            true
        }
        TweenValue::Number(v) if name == "BackgroundTransparency" => {
            gui.background_transparency = unit(v);
            true
        }
        TweenValue::Number(v) if name == "Opacity" => {
            gui.opacity = unit(v);
            true
        }
        TweenValue::Number(v) if name == "TextTransparency" && gui.text.is_some() => {
            gui.text.as_mut().expect("checked").text_transparency = unit(v);
            true
        }
        TweenValue::Number(v) if name == "ImageTransparency" && gui.image.is_some() => {
            gui.image.as_mut().expect("checked").image_transparency = unit(v);
            true
        }
        TweenValue::Number(v) if name == "TextStrokeTransparency" && gui.text.is_some() => {
            gui.text.as_mut().expect("checked").text_stroke_transparency = unit(v);
            true
        }
        TweenValue::Number(v) if name == "Rotation" => {
            gui.rotation_degrees = v;
            true
        }
        TweenValue::Number(v) if name == "CornerRadius" => {
            gui.corner_radius = v.max(0.0);
            true
        }
        TweenValue::Color(v) if name == "BackgroundColor" => {
            gui.background_color = colour(v);
            true
        }
        TweenValue::Color(v) if name == "BorderColor" => {
            gui.border_color = colour(v);
            true
        }
        TweenValue::Color(v) if name == "TextColor" && gui.text.is_some() => {
            gui.text.as_mut().expect("checked").text_color = colour(v);
            true
        }
        TweenValue::Color(v) if name == "ImageColor" && gui.image.is_some() => {
            gui.image.as_mut().expect("checked").image_color = colour(v);
            true
        }
        TweenValue::Color(v) if name == "TextStrokeColor" && gui.text.is_some() => {
            gui.text.as_mut().expect("checked").text_stroke_color = colour(v);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_easing_overshoots_and_settles() {
        assert_eq!(tween_alpha("Spring", "Out", 0.0), 0.0);
        assert_eq!(tween_alpha("Spring", "Out", 1.0), 1.0);
        for dir in ["In", "Out", "InOut"] {
            assert_eq!(
                tween_alpha("Spring", dir, 0.3),
                tween_alpha("Spring", "Out", 0.3)
            );
        }
        let peak = |style: &str| {
            (1..100)
                .map(|i| tween_alpha(style, "Out", i as f32 / 100.0))
                .fold(0.0_f32, f32::max)
        };
        let refined = peak("Spring");
        let bouncy = peak("SpringBouncy");
        assert!(refined > 1.0, "spring should overshoot, peak={refined}");
        assert!(
            bouncy > refined,
            "bouncy {bouncy} should exceed refined {refined}"
        );
        assert!((tween_alpha("Spring", "Out", 0.9) - 1.0).abs() < 0.03);
    }
}
