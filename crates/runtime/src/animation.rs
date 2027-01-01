pub mod blend;
pub mod build;
pub mod character;
pub mod clip;
pub mod controls;
pub mod easing;
pub mod graph;
pub mod graph_eval;
pub mod graph_ik;
pub mod ik;
pub mod mask;
pub(crate) mod mixer;
pub mod player;
pub mod pose;
pub mod replica;
pub mod retarget;
pub mod rig;
pub mod rig_runtime;
pub mod sample;
pub mod templates;

pub use blend::{Blend2DMode, weights_1d, weights_2d};
pub use build::{BuiltRig, RigOptions, build_rig};
pub use character::{HumanBone, Side};
pub use clip::{
    Clip, ClipEvent, ClipKey, ClipMarker, ClipTrack, DEFAULT_KEYFRAME_NAME, PoseSample,
    joint_transforms,
};
pub use controls::{
    ControlSpec, ControlState, Floor, FootSpec, GroundProbe, IkSolver, NoGround, apply_control,
    chain_between,
};
pub use easing::{
    MAX_POSE_EASING_DIRECTION, MAX_POSE_EASING_STYLE, POSE_EASING_DIRECTIONS, POSE_EASING_STYLES,
    pose_alpha, pose_easing_direction_name, pose_easing_direction_value, pose_easing_style_name,
    pose_easing_style_value,
};
pub use graph::{
    Condition, ConditionOp, GraphDef, GraphIssue, LayerBlend, LayerDef, MachineDef, Motion,
    ParameterDef, ParameterKind, Playback, Point1D, Point2D, RootMotion, StateDef, TransitionDef,
    TransitionEase,
};
pub use graph_eval::{ClipLibrary, ClipSet, GraphDebug, GraphEvent, GraphRuntime};
pub use ik::{DEFAULT_CHAIN as IK_DEFAULT_CHAIN, IkGoal, chain_to, solve as solve_ik};
pub use mask::{MaskDef, MaskJoint, MaskPreset};
pub use pose::{LayoutJoint, Pose, PoseMix, RigLayout, Transform, write_pose};
pub use retarget::{RetargetBinding, RetargetEntry, RetargetProfileDef, SourceSkeleton};
pub use rig::{ROOT_POSE_PARENT, RigJoint, RigPart, RigSkeleton};
pub use sample::{ClipBinding, SampleScratch, sample_clip};
pub use templates::GraphTemplate;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_graph;
