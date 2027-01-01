use super::graph::{
    ConditionOp, GraphDef, LayerDef, MachineDef, Motion, ParameterDef, ParameterKind, Playback,
    Point1D, StateDef, TransitionDef,
};
use super::mask::MaskDef;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GraphTemplate {
    Blank,
    Locomotion,
}

impl GraphTemplate {
    pub const ALL: &'static [GraphTemplate] = &[Self::Blank, Self::Locomotion];

    pub fn key(self) -> &'static str {
        match self {
            Self::Blank => "blank",
            Self::Locomotion => "locomotion",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Blank => "Blank",
            Self::Locomotion => "Locomotion",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Blank => "one empty layer to build on",
            Self::Locomotion => {
                "idle, a walk–run blend by Speed, jump and fall, and a waving upper-body layer"
            }
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|template| template.key() == key)
    }

    pub fn build(self) -> (GraphDef, Vec<(&'static str, &'static str)>) {
        match self {
            Self::Blank => (GraphDef::default(), Vec::new()),
            Self::Locomotion => locomotion(),
        }
    }
}

fn state(name: &str, motion: Motion, x: f32, y: f32) -> StateDef {
    StateDef::new(name, motion).at(x, y)
}

fn locomotion() -> (GraphDef, Vec<(&'static str, &'static str)>) {
    let mut speed = ParameterDef::new("Speed", ParameterKind::Float);
    speed.min = Some(0.0);
    let mut grounded = ParameterDef::new("Grounded", ParameterKind::Bool);
    grounded.default = 1.0;
    let parameters = vec![
        speed,
        grounded,
        ParameterDef::new("Jump", ParameterKind::Trigger),
        ParameterDef::new("Wave", ParameterKind::Trigger),
    ];

    let mut moving = state(
        "Move",
        Motion::Blend1D {
            param: "Speed".to_owned(),
            points: vec![
                Point1D {
                    at: 0.0,
                    motion: Motion::clip("Idle"),
                    speed: 1.0,
                },
                Point1D {
                    at: 8.0,
                    motion: Motion::clip("Walk"),
                    speed: 1.0,
                },
                Point1D {
                    at: 16.0,
                    motion: Motion::clip("Run"),
                    speed: 1.0,
                },
            ],
        },
        360.0,
        0.0,
    );
    moving.sync = Some("Feet".to_owned());
    moving.color = Some("green".to_owned());
    moving.note = Some("Walks and runs: Idle, Walk and Run blended by Speed.".to_owned());
    let mut jump = state("Jump", Motion::clip("Jump"), -150.0, 190.0);
    jump.playback = Playback::Once;
    jump.color = Some("orange".to_owned());
    jump.note = Some("Plays once when Jump fires, from wherever the layer is.".to_owned());
    let mut fall = state("Fall", Motion::clip("Fall"), 180.0, 190.0);
    fall.color = Some("amber".to_owned());
    fall.note = Some("In the air until Grounded, then lands running or standing.".to_owned());
    let mut idle = state("Idle", Motion::clip("Idle"), 0.0, 0.0);
    idle.color = Some("blue".to_owned());
    idle.note = Some("Standing still. The layer starts here.".to_owned());

    let base = LayerDef {
        machine: MachineDef {
            states: vec![idle, moving, jump, fall],
            transitions: vec![
                TransitionDef::new(Some("Idle"), "Move")
                    .when("Speed", ConditionOp::Greater, 0.1)
                    .over(0.2),
                TransitionDef::new(Some("Move"), "Idle")
                    .when("Speed", ConditionOp::Less, 0.1)
                    .over(0.25),
                TransitionDef::new(None, "Jump")
                    .when("Jump", ConditionOp::IsTrue, 0.0)
                    .over(0.1),
                TransitionDef::new(Some("Jump"), "Fall")
                    .after(1.0)
                    .over(0.2),
                TransitionDef::new(Some("Idle"), "Fall")
                    .when("Grounded", ConditionOp::IsFalse, 0.0)
                    .over(0.2),
                TransitionDef::new(Some("Move"), "Fall")
                    .when("Grounded", ConditionOp::IsFalse, 0.0)
                    .over(0.2),
                TransitionDef::new(Some("Fall"), "Move")
                    .when("Grounded", ConditionOp::IsTrue, 0.0)
                    .when("Speed", ConditionOp::Greater, 0.1)
                    .over(0.15),
                TransitionDef::new(Some("Fall"), "Idle")
                    .when("Grounded", ConditionOp::IsTrue, 0.0)
                    .over(0.15),
            ],
            entry: Some("Idle".to_owned()),
            entry_at: [-400.0, 0.0],
            any_at: [-400.0, 190.0],
        },
        ..LayerDef::new("Base")
    };

    let mut none = state("None", Motion::Empty, 0.0, 0.0);
    none.note = Some("Plays nothing, so the base layer shows through.".to_owned());
    let mut wave = state("Wave", Motion::clip("Wave"), 360.0, 0.0);
    wave.note = Some("Waves over whatever the legs are doing.".to_owned());
    wave.playback = Playback::Once;
    wave.color = Some("pink".to_owned());
    let upper = LayerDef {
        mask: Some("Upper Body".to_owned()),
        machine: MachineDef {
            states: vec![none, wave],
            transitions: vec![
                TransitionDef::new(Some("None"), "Wave")
                    .when("Wave", ConditionOp::IsTrue, 0.0)
                    .over(0.2),
                TransitionDef::new(Some("Wave"), "None")
                    .after(1.0)
                    .over(0.3),
            ],
            entry: Some("None".to_owned()),
            entry_at: [-320.0, 0.0],
            any_at: [-320.0, 170.0],
        },
        ..LayerDef::new("UpperBody")
    };

    let mask = [
        "Head",
        "Left Arm",
        "Right Arm",
        "UpperTorso",
        "LeftUpperArm",
        "RightUpperArm",
    ]
    .into_iter()
    .fold(MaskDef::new("Upper Body"), |mask, joint| {
        mask.with(joint, 1.0, true)
    });

    let graph = GraphDef {
        parameters,
        masks: vec![mask],
        layers: vec![base, upper],
        ..GraphDef::default()
    };
    let clips = vec![
        ("Idle", "idle-1"),
        ("Walk", "walk"),
        ("Run", "run"),
        ("Jump", "jump"),
        ("Fall", "fall"),
        ("Wave", "wave"),
    ];
    (graph, clips)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_are_valid_graphs() {
        for template in GraphTemplate::ALL {
            let (graph, clips) = template.build();
            let names: Vec<&str> = clips.iter().map(|(name, _)| *name).collect();
            let issues = graph.validate(&|clip| names.contains(&clip));
            let errors: Vec<&str> = issues
                .iter()
                .filter(|issue| issue.error)
                .map(|issue| issue.message.as_str())
                .collect();
            assert!(errors.is_empty(), "{}: {errors:?}", template.name());
            for clip in graph.clips() {
                assert!(
                    names.contains(&clip.as_str()),
                    "{} plays {clip} but brings no such clip",
                    template.name()
                );
            }
        }
    }
}
