use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NumberRangeComponent {
    pub min: f32,
    pub max: f32,
}

impl NumberRangeComponent {
    pub fn new(min: f32, max: f32) -> Self {
        Self { min, max }
    }
}

impl Default for NumberRangeComponent {
    fn default() -> Self {
        Self { min: 0.0, max: 0.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NumberSequenceKeypointComponent {
    pub time: f32,
    pub value: f32,
    pub envelope: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorSequenceKeypointComponent {
    pub time: f32,
    pub value: [f32; 3],
    pub envelope: f32,
}

pub type NumberSequenceComponent = Vec<NumberSequenceKeypointComponent>;

pub type ColorSequenceComponent = Vec<ColorSequenceKeypointComponent>;

pub fn constant_number_sequence(value: f32) -> NumberSequenceComponent {
    vec![
        NumberSequenceKeypointComponent {
            time: 0.0,
            value,
            envelope: 0.0,
        },
        NumberSequenceKeypointComponent {
            time: 1.0,
            value,
            envelope: 0.0,
        },
    ]
}

pub fn constant_color_sequence(value: [f32; 3]) -> ColorSequenceComponent {
    vec![
        ColorSequenceKeypointComponent {
            time: 0.0,
            value,
            envelope: 0.0,
        },
        ColorSequenceKeypointComponent {
            time: 1.0,
            value,
            envelope: 0.0,
        },
    ]
}
