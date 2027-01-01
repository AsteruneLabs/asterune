use glam::{Quat, Vec3};
use mlua::{MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::enums;
use crate::scripting::context::Ctx;
use crate::scripting::services::vr::{
    expect_enum, queue_vibration, user_transform_item, vr_button_of,
};
use crate::scripting::signals::LuaSignal;
use crate::scripting::values::dimensions::LuaVec2;
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::spatial::LuaVec3;
use crate::scripting::values::transform::LuaTransform;
use crate::vr::{FINGER_COUNT, HAND_JOINT_COUNT, VrHandInput};

#[derive(Clone)]
pub(crate) struct LuaVrController {
    ctx: Ctx,
    hand: usize,
}

impl LuaVrController {
    pub(crate) fn new(ctx: &Ctx, hand: usize) -> Self {
        Self {
            ctx: ctx.clone(),
            hand: hand.min(1),
        }
    }

    fn read<T>(&self, read: impl FnOnce(&VrHandInput) -> T) -> T {
        let vr_world = self.ctx.world.borrow();
        let vr = vr_world.vr();
        read(&vr.frame.hands[self.hand])
    }

    fn world(&self, pose: Option<(Vec3, Quat)>) -> LuaTransform {
        let vr_world = self.ctx.world.borrow();
        let vr = vr_world.vr();
        let (position, rotation) =
            pose.map_or((Vec3::ZERO, Quat::IDENTITY), |pose| vr.to_world(pose));
        LuaTransform {
            position,
            rotation,
            ..LuaTransform::IDENTITY
        }
    }

    fn name(&self) -> &'static str {
        if self.hand == 0 {
            "LeftHand"
        } else {
            "RightHand"
        }
    }
}

const FINGER_NAMES: [&str; FINGER_COUNT] = ["Thumb", "Index", "Middle", "Ring", "Pinky"];

pub(crate) use crate::vr::estimated_fingers;

impl UserData for LuaVrController {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "VRController");
        fields.add_field_method_get("ClassName", |_, _| Ok("VRController"));
        fields.add_field_method_get("Name", |_, this| Ok(this.name()));
        fields.add_field_method_get("Hand", |_, this| Ok(user_transform_item(this.hand + 1)));
        fields.add_field_method_get("Connected", |_, this| Ok(this.read(|hand| hand.connected)));
        fields.add_field_method_get("Tracked", |_, this| {
            Ok(this.read(|hand| hand.grip.is_some()))
        });
        fields.add_field_method_get("HandTracked", |_, this| {
            Ok(this.read(|hand| hand.joints.is_some()))
        });
        fields.add_field_method_get("Profile", |_, this| {
            Ok(this.read(|hand| hand.profile.clone()))
        });
        fields.add_field_method_get("Transform", |_, this| {
            Ok(this.world(this.read(|hand| hand.grip)))
        });
        fields.add_field_method_get("AimTransform", |_, this| {
            Ok(this.world(this.read(|hand| hand.aim.or(hand.grip))))
        });
        fields.add_field_method_get("UserTransform", |_, this| {
            let (position, rotation) = this
                .read(|hand| hand.grip)
                .unwrap_or((Vec3::ZERO, Quat::IDENTITY));
            Ok(LuaTransform {
                position,
                rotation,
                ..LuaTransform::IDENTITY
            })
        });
        fields.add_field_method_get("Velocity", |_, this| {
            let velocity = this.read(|hand| hand.velocity);
            Ok(LuaVec3(
                this.ctx.world.borrow().vr().direction_to_world(velocity),
            ))
        });
        fields.add_field_method_get("AngularVelocity", |_, this| {
            let velocity = this.read(|hand| hand.angular_velocity);
            Ok(LuaVec3(
                this.ctx.world.borrow().vr().direction_to_world(velocity),
            ))
        });
        fields.add_field_method_get("Trigger", |_, this| Ok(this.read(|hand| hand.trigger)));
        fields.add_field_method_get("Grip", |_, this| Ok(this.read(|hand| hand.grip_value)));
        fields.add_field_method_get("GripForce", |_, this| Ok(this.read(|hand| hand.grip_force)));
        fields.add_field_method_get("Thumbstick", |_, this| {
            Ok(LuaVec2(this.read(|hand| hand.thumbstick)))
        });
        fields.add_field_method_get("Trackpad", |_, this| {
            Ok(LuaVec2(this.read(|hand| hand.trackpad)))
        });
        fields.add_field_method_get("TrackpadForce", |_, this| {
            Ok(this.read(|hand| hand.trackpad_force))
        });
        fields.add_field_method_get("PointerOnGui", |_, this| {
            Ok(this.read(|hand| hand.pointer_on_gui))
        });
        fields.add_field_method_get("PointerDistance", |_, this| {
            Ok(this.read(|hand| hand.pointer_distance))
        });
        fields.add_field_method_get("Fingers", |lua, this| {
            let curls = this.read(|hand| hand.fingers.unwrap_or_else(|| estimated_fingers(hand)));
            let table = lua.create_table_with_capacity(0, FINGER_COUNT)?;
            for (name, curl) in FINGER_NAMES.iter().zip(curls) {
                table.set(*name, curl)?;
            }
            table.set_readonly(true);
            Ok(table)
        });
        fields.add_field_method_get("ButtonDown", |_, this| {
            Ok(LuaSignal {
                hub: this.ctx.vr_hands.borrow()[this.hand].button_down.clone(),
            })
        });
        fields.add_field_method_get("ButtonUp", |_, this| {
            Ok(LuaSignal {
                hub: this.ctx.vr_hands.borrow()[this.hand].button_up.clone(),
            })
        });
        fields.add_field_method_get("TrackingChanged", |_, this| {
            Ok(LuaSignal {
                hub: this.ctx.vr_hands.borrow()[this.hand]
                    .tracking_changed
                    .clone(),
            })
        });
        fields.add_field_method_get("ConnectionChanged", |_, this| {
            Ok(LuaSignal {
                hub: this.ctx.vr_hands.borrow()[this.hand]
                    .connection_changed
                    .clone(),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("IsDown", |_, this, button: LuaEnumItem| {
            let button = vr_button_of(&button, "IsDown")?;
            Ok(this.read(|hand| hand.pressed & button.bit() != 0))
        });
        methods.add_method("IsTouched", |_, this, button: LuaEnumItem| {
            let button = vr_button_of(&button, "IsTouched")?;
            Ok(this.read(|hand| hand.touched & button.bit() != 0))
        });
        methods.add_method("GetFingerCurl", |_, this, finger: LuaEnumItem| {
            let finger = expect_enum(&finger, "VRFinger", enums::VR_FINGERS, "GetFingerCurl")?;
            Ok(this.read(|hand| {
                hand.fingers.unwrap_or_else(|| estimated_fingers(hand))[finger as usize]
            }))
        });
        methods.add_method("GetJoint", |_, this, joint: LuaEnumItem| {
            let joint = expect_enum(&joint, "VRHandJoint", enums::VR_HAND_JOINTS, "GetJoint")?;
            let pose = this.read(|hand| {
                hand.joints
                    .as_ref()
                    .and_then(|joints| joints.get(joint as usize))
                    .map(|joint| (joint.position, joint.rotation))
            });
            Ok(pose.map(|pose| this.world(Some(pose))))
        });
        methods.add_method("GetJointRadius", |_, this, joint: LuaEnumItem| {
            let joint = expect_enum(
                &joint,
                "VRHandJoint",
                enums::VR_HAND_JOINTS,
                "GetJointRadius",
            )?;
            let radius = this.read(|hand| {
                hand.joints
                    .as_ref()
                    .and_then(|joints| joints.get(joint as usize))
                    .map(|joint| joint.radius)
            });
            let scale = this.ctx.world.borrow().vr().frame.world_scale;
            Ok(radius.map(|radius| radius * scale))
        });
        methods.add_method("GetJoints", |lua, this, ()| {
            let joints = this.read(|hand| hand.joints.clone()).unwrap_or_default();
            let table = lua.create_table_with_capacity(HAND_JOINT_COUNT, 0)?;
            for joint in joints {
                table.push(this.world(Some((joint.position, joint.rotation))))?;
            }
            Ok(table)
        });
        methods.add_method(
            "Vibrate",
            |_, this, (amplitude, seconds, frequency): (f32, Option<f32>, Option<f32>)| {
                queue_vibration(&this.ctx, this.hand, amplitude, seconds, frequency)
            },
        );
        methods.add_method("StopVibration", |_, this, ()| {
            queue_vibration(&this.ctx, this.hand, 0.0, None, None)
        });
        methods.add_method("IsA", |_, _, class: String| Ok(class == "VRController"));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("VRController({})", this.name()))
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Value| {
            Ok(match other {
                Value::UserData(other) => other
                    .borrow::<LuaVrController>()
                    .is_ok_and(|other| other.hand == this.hand),
                _ => false,
            })
        });
    }
}
