use std::collections::BTreeMap;

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

pub const TRACE_HZ: u32 = 240;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TraceExpectation {
    FinalAxisRange {
        part: String,
        field: TraceVectorField,
        axis: TraceAxis,
        min: f32,
        max: f32,
    },
    FinalAxisGreaterThan {
        left: String,
        right: String,
        field: TraceVectorField,
        axis: TraceAxis,
        margin: f32,
    },
    PeakAxisGreaterThan {
        left: String,
        right: String,
        axis: TraceAxis,
        after_tick: u32,
        margin: f32,
    },
    ContactObserved {
        part: String,
        other: String,
    },
    SleepsBy {
        part: String,
        tick: u32,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceVectorField {
    Position,
    LinearVelocity,
    AngularVelocity,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TraceAxis {
    X,
    Y,
    Z,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SimulationTrace {
    pub version: u32,
    pub scene: String,
    pub hz: u32,
    pub frames: Vec<TraceFrame>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TraceFrame {
    pub tick: u32,
    pub parts: Vec<TracePart>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TracePart {
    pub id: u64,
    pub name: String,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub linear_velocity: [f32; 3],
    pub angular_velocity: [f32; 3],
    pub contacts: Vec<u64>,
    pub sleeping: bool,
    pub network_owner: Option<i64>,
}

impl SimulationTrace {
    pub fn first_divergence_beyond(&self, other: &Self, tolerance: f32) -> Option<String> {
        if self.scene != other.scene || self.hz != other.hz || self.version != other.version {
            return Some("trace headers differ".to_owned());
        }
        for (left, right) in self.frames.iter().zip(&other.frames) {
            if let Some(reason) = frame_divergence(left, right, tolerance) {
                return Some(format!(
                    "first divergent physics sample is tick {}: {reason}",
                    left.tick
                ));
            }
        }
        (self.frames.len() != other.frames.len()).then(|| {
            format!(
                "trace lengths differ: {} frames versus {}",
                self.frames.len(),
                other.frames.len()
            )
        })
    }

    pub fn validate(&self, expectations: &[TraceExpectation]) -> Result<()> {
        for expectation in expectations {
            self.validate_one(expectation)?;
        }
        Ok(())
    }

    fn validate_one(&self, expectation: &TraceExpectation) -> Result<()> {
        match expectation {
            TraceExpectation::FinalAxisRange {
                part,
                field,
                axis,
                min,
                max,
            } => {
                let value = component(vector(self.final_part(part)?, *field), *axis);
                if (*min..=*max).contains(&value) {
                    Ok(())
                } else {
                    Err(anyhow!(
                        "{part} final {field:?}.{axis:?} was {value}, expected {min}..={max}"
                    ))
                }
            }
            TraceExpectation::FinalAxisGreaterThan {
                left,
                right,
                field,
                axis,
                margin,
            } => {
                let left_value = component(vector(self.final_part(left)?, *field), *axis);
                let right_value = component(vector(self.final_part(right)?, *field), *axis);
                if left_value > right_value + margin {
                    Ok(())
                } else {
                    Err(anyhow!(
                        "{left} {field:?}.{axis:?} ({left_value}) was not more than {margin} above {right} ({right_value})"
                    ))
                }
            }
            TraceExpectation::PeakAxisGreaterThan {
                left,
                right,
                axis,
                after_tick,
                margin,
            } => {
                let peak = |name: &str| -> Result<f32> {
                    self.frames
                        .iter()
                        .filter(|frame| frame.tick >= *after_tick)
                        .filter_map(|frame| frame.parts.iter().find(|part| part.name == name))
                        .map(|part| component(part.position, *axis))
                        .reduce(f32::max)
                        .ok_or_else(|| {
                            anyhow!("trace has no samples for {name} after tick {after_tick}")
                        })
                };
                let left_peak = peak(left)?;
                let right_peak = peak(right)?;
                if left_peak > right_peak + margin {
                    Ok(())
                } else {
                    Err(anyhow!(
                        "{left} peak {axis:?} ({left_peak}) was not more than {margin} above {right} ({right_peak})"
                    ))
                }
            }
            TraceExpectation::ContactObserved { part, other } => {
                let ids = self.name_to_id();
                let other_id = *ids
                    .get(other.as_str())
                    .ok_or_else(|| anyhow!("unknown part {other}"))?;
                if self.frames.iter().any(|frame| {
                    frame
                        .parts
                        .iter()
                        .any(|entry| entry.name == *part && entry.contacts.contains(&other_id))
                }) {
                    Ok(())
                } else {
                    Err(anyhow!("{part} never contacted {other}"))
                }
            }
            TraceExpectation::SleepsBy { part, tick } => {
                if self.frames.iter().any(|frame| {
                    frame.tick <= *tick
                        && frame
                            .parts
                            .iter()
                            .any(|entry| entry.name == *part && entry.sleeping)
                }) {
                    Ok(())
                } else {
                    Err(anyhow!("{part} was not sleeping by tick {tick}"))
                }
            }
        }
    }

    fn final_part(&self, name: &str) -> Result<&TracePart> {
        self.frames
            .last()
            .and_then(|frame| frame.parts.iter().find(|part| part.name == name))
            .ok_or_else(|| anyhow!("final trace has no part named {name}"))
    }

    fn name_to_id(&self) -> BTreeMap<&str, u64> {
        self.frames
            .iter()
            .flat_map(|frame| &frame.parts)
            .map(|part| (part.name.as_str(), part.id))
            .collect()
    }
}

fn vector(part: &TracePart, field: TraceVectorField) -> [f32; 3] {
    match field {
        TraceVectorField::Position => part.position,
        TraceVectorField::LinearVelocity => part.linear_velocity,
        TraceVectorField::AngularVelocity => part.angular_velocity,
    }
}

fn component(vector: [f32; 3], axis: TraceAxis) -> f32 {
    vector[match axis {
        TraceAxis::X => 0,
        TraceAxis::Y => 1,
        TraceAxis::Z => 2,
    }]
}

fn frame_divergence(left: &TraceFrame, right: &TraceFrame, tolerance: f32) -> Option<String> {
    if left.tick != right.tick || left.parts.len() != right.parts.len() {
        return Some("trace frames do not line up".to_owned());
    }
    for (left, right) in left.parts.iter().zip(&right.parts) {
        if left.id != right.id
            || left.name != right.name
            || left.network_owner != right.network_owner
        {
            return Some(format!("{} changed identity", left.name));
        }
        if tolerance == 0.0 && (left.contacts != right.contacts || left.sleeping != right.sleeping)
        {
            return Some(format!("{} changed contact state", left.name));
        }
        let rate = tolerance * TRACE_HZ as f32;
        for (field, budget, left, right) in [
            (
                "position",
                tolerance,
                &left.position[..],
                &right.position[..],
            ),
            (
                "rotation",
                tolerance,
                &left.rotation[..],
                &right.rotation[..],
            ),
            (
                "linear velocity",
                rate,
                &left.linear_velocity[..],
                &right.linear_velocity[..],
            ),
            (
                "angular velocity",
                rate,
                &left.angular_velocity[..],
                &right.angular_velocity[..],
            ),
        ] {
            if let Some(drift) = worst_drift(left, right).filter(|drift| *drift > budget) {
                return Some(format!("{field} drifted by {drift}"));
            }
        }
    }
    None
}

fn worst_drift(left: &[f32], right: &[f32]) -> Option<f32> {
    left.iter()
        .zip(right)
        .map(|(left, right)| (left - right).abs())
        .reduce(f32::max)
}
