#!/usr/bin/env python3

CLASSES = {
    "BallSocketConstraint": ("BallSocket", [
        ("UpperAngle", "upper_angle", "f32"),
        ("TwistLowerAngle", "twist_lower_angle", "f32"),
        ("TwistUpperAngle", "twist_upper_angle", "f32"),
        ("Restitution", "restitution", "f32"),
        ("Radius", "radius", "f32"),
        ("LimitsEnabled", "limits_enabled", "bool"),
        ("TwistLimitsEnabled", "twist_limits_enabled", "bool"),
    ]),
    "UniversalConstraint": ("Universal", [
        ("MaxAngle", "max_angle", "f32"),
        ("Restitution", "restitution", "f32"),
        ("Radius", "radius", "f32"),
        ("LimitsEnabled", "limits_enabled", "bool"),
    ]),
    "HingeConstraint": ("Hinge", [
        ("LowerLimit", "limits.lower", "f32"),
        ("UpperLimit", "limits.upper", "f32"),
        ("Restitution", "limits.restitution", "f32"),
        ("Radius", "radius", "f32"),
        ("AngularVelocity", "actuator.velocity", "f32"),
        ("MotorMaxAcceleration", "actuator.max_acceleration", "f32"),
        ("MotorMaxTorque", "actuator.max_force", "f32"),
        ("TargetAngle", "actuator.target", "f32"),
        ("AngularSpeed", "actuator.speed", "f32"),
        ("ServoMaxTorque", "actuator.servo_max_force", "f32"),
        ("LimitsEnabled", "limits.enabled", "bool"),
    ]),
    "RodConstraint": ("Rod", [
        ("Length", "length", "f32"),
        ("Thickness", "thickness", "f32"),
        ("LimitAngle0", "limit_angle_0", "f32"),
        ("LimitAngle1", "limit_angle_1", "f32"),
        ("LimitsEnabled", "limits_enabled", "bool"),
    ]),
    "RopeConstraint": ("Rope", [
        ("Length", "length", "f32"),
        ("Thickness", "thickness", "f32"),
        ("Restitution", "restitution", "f32"),
        ("WinchTarget", "winch_target", "f32"),
        ("WinchSpeed", "winch_speed", "f32"),
        ("WinchForce", "winch_force", "f32"),
        ("WinchEnabled", "winch_enabled", "bool"),
    ]),
    "SpringConstraint": ("Spring", [
        ("FreeLength", "free_length", "f32"),
        ("Stiffness", "stiffness", "f32"),
        ("Damping", "damping", "f32"),
        ("MaxForce", "max_force", "f32"),
        ("MinLength", "min_length", "f32"),
        ("MaxLength", "max_length", "f32"),
        ("Coils", "coils", "f32"),
        ("Radius", "radius", "f32"),
        ("Thickness", "thickness", "f32"),
        ("LimitsEnabled", "limits_enabled", "bool"),
    ]),
    "PrismaticConstraint": ("Prismatic", [
        ("LowerLimit", "limits.lower", "f32"),
        ("UpperLimit", "limits.upper", "f32"),
        ("Restitution", "limits.restitution", "f32"),
        ("Size", "size", "f32"),
        ("Velocity", "actuator.velocity", "f32"),
        ("MotorMaxAcceleration", "actuator.max_acceleration", "f32"),
        ("MotorMaxForce", "actuator.max_force", "f32"),
        ("TargetPosition", "actuator.target", "f32"),
        ("Speed", "actuator.speed", "f32"),
        ("ServoMaxForce", "actuator.servo_max_force", "f32"),
        ("LinearResponsiveness", "actuator.linear_responsiveness", "f32"),
        ("LimitsEnabled", "limits.enabled", "bool"),
    ]),
    "CylindricalConstraint": ("Cylindrical", [
        ("LowerLimit", "slide_limits.lower", "f32"),
        ("UpperLimit", "slide_limits.upper", "f32"),
        ("Restitution", "slide_limits.restitution", "f32"),
        ("Size", "size", "f32"),
        ("Velocity", "slide_actuator.velocity", "f32"),
        ("MotorMaxAcceleration", "slide_actuator.max_acceleration", "f32"),
        ("MotorMaxForce", "slide_actuator.max_force", "f32"),
        ("TargetPosition", "slide_actuator.target", "f32"),
        ("Speed", "slide_actuator.speed", "f32"),
        ("ServoMaxForce", "slide_actuator.servo_max_force", "f32"),
        ("LinearResponsiveness", "slide_actuator.linear_responsiveness", "f32"),
        ("AngularLowerLimit", "angular_limits.lower", "f32"),
        ("AngularUpperLimit", "angular_limits.upper", "f32"),
        ("AngularRestitution", "angular_limits.restitution", "f32"),
        ("AngularVelocity", "angular_actuator.velocity", "f32"),
        ("MotorMaxAngularAcceleration", "angular_actuator.max_acceleration", "f32"),
        ("MotorMaxTorque", "angular_actuator.max_force", "f32"),
        ("TargetAngle", "angular_actuator.target", "f32"),
        ("AngularSpeed", "angular_actuator.speed", "f32"),
        ("ServoMaxTorque", "angular_actuator.servo_max_force", "f32"),
        ("InclinationAngle", "inclination_angle", "f32"),
        ("LimitsEnabled", "slide_limits.enabled", "bool"),
        ("AngularLimitsEnabled", "angular_limits.enabled", "bool"),
        ("WorldLimitsEnabled", "world_limits_enabled", "bool"),
    ]),
    "TorsionSpringConstraint": ("TorsionSpring", [
        ("Stiffness", "stiffness", "f32"),
        ("Damping", "damping", "f32"),
        ("MaxTorque", "max_torque", "f32"),
        ("MaxAngularAcceleration", "max_angular_acceleration", "f32"),
        ("Restitution", "restitution", "f32"),
        ("Coils", "coils", "f32"),
        ("Radius", "radius", "f32"),
    ]),
    "AlignPosition": ("AlignPosition", [
        ("MaxForce", "max_force", "f32"),
        ("MaxVelocity", "max_velocity", "f32"),
        ("Responsiveness", "responsiveness", "f32"),
        ("RigidityEnabled", "rigidity_enabled", "bool"),
        ("ApplyAtCenterOfMass", "apply_at_center_of_mass", "bool"),
        ("ReactionForceEnabled", "reaction_force_enabled", "bool"),
        ("Position", "position", "vec3"),
    ]),
    "AlignOrientation": ("AlignOrientation", [
        ("MaxTorque", "max_torque", "f32"),
        ("MaxAngularVelocity", "max_angular_velocity", "f32"),
        ("Responsiveness", "responsiveness", "f32"),
        ("RigidityEnabled", "rigidity_enabled", "bool"),
        ("PrimaryAxisOnly", "primary_axis_only", "bool"),
        ("ReactionTorqueEnabled", "reaction_torque_enabled", "bool"),
        ("Transform", "transform", "transform"),
    ]),
    "LinearVelocity": ("LinearVelocity", [
        ("MaxForce", "max_force", "f32"),
        ("LineVelocity", "line_velocity", "f32"),
        ("VectorVelocity", "vector", "vec3"),
        ("LineDirection", "line_direction", "vec3"),
        ("PlaneVelocity", "plane_velocity", "vec2"),
    ]),
    "AngularVelocity": ("AngularVelocity", [
        ("MaxTorque", "max_torque", "f32"),
        ("ReactionTorqueEnabled", "reaction_torque_enabled", "bool"),
        ("AngularVelocity", "vector", "vec3"),
    ]),
    "VectorForce": ("VectorForce", [
        ("ApplyAtCenterOfMass", "apply_at_center_of_mass", "bool"),
        ("Force", "force", "vec3"),
    ]),
    "Torque": ("Torque", [
        ("Torque", "torque", "vec3"),
    ]),
    "LineForce": ("LineForce", [
        ("Magnitude", "magnitude", "f32"),
        ("MaxForce", "max_force", "f32"),
        ("ApplyAtCenterOfMass", "apply_at_center_of_mass", "bool"),
        ("InverseSquareLaw", "inverse_square_law", "bool"),
    ]),
}

ENUMS = [
    ("HingeConstraint", "ActuatorType", "actuator.actuator_type", "ActuatorType", "ActuatorType"),
    ("PrismaticConstraint", "ActuatorType", "actuator.actuator_type", "ActuatorType", "ActuatorType"),
    ("CylindricalConstraint", "ActuatorType", "slide_actuator.actuator_type", "ActuatorType", "ActuatorType"),
    ("CylindricalConstraint", "AngularActuatorType", "angular_actuator.actuator_type", "ActuatorType", "ActuatorType"),
    ("AlignPosition", "Mode", "mode", "AlignMode", "PositionAlignmentMode"),
    ("AlignOrientation", "Mode", "mode", "AlignMode", "OrientationAlignmentMode"),
    ("AlignOrientation", "AlignType", "align_type", "OrientationAlignType", "AlignType"),
    ("LinearVelocity", "RelativeTo", "relative_to", "ConstraintFrame", "ActuatorRelativeTo"),
    ("LinearVelocity", "VelocityConstraintMode", "mode", "VelocityMode", "VelocityConstraintMode"),
    ("AngularVelocity", "RelativeTo", "relative_to", "ConstraintFrame", "ActuatorRelativeTo"),
    ("VectorForce", "RelativeTo", "relative_to", "ConstraintFrame", "ActuatorRelativeTo"),
    ("Torque", "RelativeTo", "relative_to", "ConstraintFrame", "ActuatorRelativeTo"),
]

READINGS = [
    ("HingeConstraint", "CurrentAngle", "reading.angle.to_degrees()"),
    ("CylindricalConstraint", "CurrentAngle", "reading.angle.to_degrees()"),
    ("TorsionSpringConstraint", "CurrentAngle", "reading.angle.to_degrees()"),
    ("RodConstraint", "CurrentDistance", "reading.distance"),
    ("RopeConstraint", "CurrentDistance", "reading.distance"),
    ("SpringConstraint", "CurrentLength", "reading.distance"),
    ("PrismaticConstraint", "CurrentPosition", "reading.distance"),
    ("CylindricalConstraint", "CurrentPosition", "reading.distance"),
]


SHARED_NAMES = {
    "Active", "AngularVelocity", "Attachment0", "Attachment1", "Transform", "Color",
    "Enabled", "Force", "MaxForce", "MaxTorque", "MaxVelocity", "MinLength",
    "Object0", "Object1", "Position", "Size", "Speed", "Velocity", "Visible",
    "Thickness",
}

SHARED_SETTER_ONLY = {"Force", "MaxForce", "MaxTorque", "MaxVelocity"}


HEADER = """// GENERATED FILE -- edit `tools/gen_constraint_bindings.py` and re-run:

fn require_constraint(
    ctx: &Ctx,
    id: InstanceId,
    member: &str,
    classes: &[crate::instance::ClassId],
) -> mlua::Result<ConstraintComponent> {
    let world = ctx.world.borrow();
    let node = world
        .data_model
        .instances
        .get(id)
        .ok_or_else(|| mlua::Error::RuntimeError("Instance is destroyed".into()))?;
    if !classes.contains(&node.class) {
        return Err(constraint_member_error(member, classes));
    }
    match &node.component {
        InstanceComponent::Constraint(component) => Ok(*component),
        _ => Err(constraint_member_error(member, classes)),
    }
}

/// Mutates then notify_changed; physics rebuilds when the definition moves.
fn edit_constraint(
    ctx: &Ctx,
    id: InstanceId,
    member: &str,
    classes: &[crate::instance::ClassId],
    edit: impl FnOnce(&mut ConstraintComponent) -> bool,
) -> mlua::Result<()> {
    let mut world = ctx.world.borrow_mut();
    let node = world
        .data_model
        .instances
        .get_mut(id)
        .ok_or_else(|| mlua::Error::RuntimeError("Instance is destroyed".into()))?;
    if !classes.contains(&node.class) {
        return Err(constraint_member_error(member, classes));
    }
    let InstanceComponent::Constraint(component) = &mut node.component else {
        return Err(constraint_member_error(member, classes));
    };
    if !edit(component) {
        return Err(constraint_member_error(member, classes));
    }
    world.data_model.instances.notify_changed(id, member.to_owned());
    Ok(())
}

fn constraint_member_error(member: &str, classes: &[crate::instance::ClassId]) -> mlua::Error {
    let names: Vec<&str> = classes.iter().map(|class| class.name()).collect();
    mlua::Error::RuntimeError(format!("{member} is only valid on {}", names.join(", ")))
}

fn constraint_reading(ctx: &Ctx, id: InstanceId) -> crate::physics::ConstraintReading {
    ctx.world.borrow().constraint_reading(id).unwrap_or_default()
}
"""


def place(path):
    return path if "." in path else "*" + path


def root(path):
    return path.split(".")[0]


def deref(path):
    return path if "." in path else "*" + path


def collect():
    props = {}
    for class_name, (variant, entries) in CLASSES.items():
        for name, path, kind in entries:
            props.setdefault((name, kind), []).append((class_name, variant, path))
    for class_name, name, path, rust_enum, lua_enum in ENUMS:
        variant = CLASSES[class_name][0]
        props.setdefault((name, "enum:" + rust_enum + ":" + lua_enum), []).append(
            (class_name, variant, path)
        )
    return props


KIND_RUST = {"f32": "f32", "bool": "bool", "vec3": "LuaVec3", "vec2": "LuaVec2", "transform": "LuaTransform"}


def emit_dispatchers(out, props):
    groups = {}
    for (name, kind), owners in props.items():
        base = kind.split(":")[0]
        groups.setdefault(base, []).append((name, kind, owners))

    specs = [
        ("f32", "constraint_number", "f32", "%s", "%s = value"),
        ("bool", "constraint_flag", "bool", "%s", "%s = value"),
        ("vec3", "constraint_vector3", "Vec3", "%s", "%s = value"),
        ("vec2", "constraint_vector2", "[f32; 2]", "%s", "%s = value"),
        ("transform", "constraint_transform", "(Vec3, Quat)", "%s", "%s = value"),
        ("enum", "constraint_enum_wire", "u8", "ENUMWIRE", None),
    ]
    for base, fname, rust_type, read_fmt, _ in specs:
        entries = sorted(groups.get(base, []))
        out.append("fn %s(component: &ConstraintComponent, member: &str) -> Option<%s> {"
            % (fname, rust_type)
        )
        out.append("    Some(match (&component.body, member) {")
        for name, kind, owners in entries:
            for class_name, variant, path in owners:
                expr = (
                    "%s.wire_id()" % path
                    if read_fmt == "ENUMWIRE"
                    else read_fmt % deref(path)
                )
                out.append(
                    '        (ConstraintBody::%s { %s, .. }, "%s") => %s,'
                    % (variant, root(path), name, expr)
                )
        out.append("        _ => return None,")
        out.append("    })")
        out.append("}")
        out.append("")

        if base == "enum":
            out.append(
                "fn set_constraint_enum_wire("
                "component: &mut ConstraintComponent, member: &str, value: u8) -> bool {"
            )
            out.append("    match (&mut component.body, member) {")
            for name, kind, owners in entries:
                rust_enum = kind.split(":")[1]
                for class_name, variant, path in owners:
                    out.append(
                        '        (ConstraintBody::%s { %s, .. }, "%s") => '
                        "%s = crate::instance::%s::from_wire_id(value),"
                        % (variant, root(path), name, place(path), rust_enum)
                    )
            out.append("        _ => return false,")
            out.append("    }")
            out.append("    true")
            out.append("}")
            out.append("")
            continue

        out.append(
            "fn set_%s(component: &mut ConstraintComponent, member: &str, value: %s) -> bool {"
            % (fname, rust_type)
        )
        out.append("    match (&mut component.body, member) {")
        for name, kind, owners in entries:
            for class_name, variant, path in owners:
                out.append(
                    '        (ConstraintBody::%s { %s, .. }, "%s") => %s = value,'
                    % (variant, root(path), name, place(path))
                )
        out.append("        _ => return false,")
        out.append("    }")
        out.append("    true")
        out.append("}")
        out.append("")


def class_list(classes):
    return ", ".join("crate::instance::ClassId::%s" % c for c in classes)


def emit_registrations(out, props):
    """One loop per (kind, owning-class-set) so each property's classes are named in its registration."""
    out.append("fn add_constraint_class_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {")

    groups = {}
    for (name, kind), owners in sorted(props.items()):
        if name in SHARED_NAMES and name not in SHARED_SETTER_ONLY:
            continue
        classes = tuple(sorted(c for c, _, _ in owners))
        getter_only = name in SHARED_SETTER_ONLY
        groups.setdefault((kind, classes, getter_only), []).append(name)

    for (kind, classes, getter_only), names in sorted(groups.items()):
        base = kind.split(":")[0]
        out.append("    for name in [%s] {" % ", ".join('"%s"' % n for n in sorted(names)))
        out.append("        let classes = &[%s];" % class_list(classes))
        if base == "enum":
            lua_enum = kind.split(":")[2]
            out.append("        fields.add_field_method_get(name, move |_, this| {")
            out.append("            let component = require_constraint(&this.ctx, this.id, name, classes)?;")
            out.append("            constraint_enum_wire(&component, name)")
            out.append('                .map(|wire| constraint_enum_item("%s", wire))' % lua_enum)
            out.append("                .ok_or_else(|| constraint_member_error(name, classes))")
            out.append("        });")
            if getter_only:
                out.append("    }")
                continue
            out.append("        fields.add_field_method_set(name, move |_, this, value: LuaEnumItem| {")
            out.append('            let wire = constraint_enum_value("%s", &value)?;' % lua_enum)
            out.append("            edit_constraint(&this.ctx, this.id, name, classes, |component| {")
            out.append("                set_constraint_enum_wire(component, name, wire)")
            out.append("            })")
            out.append("        });")
            out.append("    }")
            continue

        reader = {
            "f32": ("constraint_number", "value", "f32"),
            "bool": ("constraint_flag", "value", "bool"),
            "vec3": ("constraint_vector3", "LuaVec3(value)", "LuaVec3"),
            "vec2": ("constraint_vector2", "LuaVec2(Vec2::new(value[0], value[1]))", "LuaVec2"),
            "transform": (
                "constraint_transform",
                "LuaTransform { position: value.0, rotation: value.1 }",
                "LuaTransform",
            ),
        }[base]
        fname, wrap, lua_type = reader
        out.append("        fields.add_field_method_get(name, move |_, this| {")
        out.append("            let component = require_constraint(&this.ctx, this.id, name, classes)?;")
        out.append("            %s(&component, name)" % fname)
        out.append("                .map(|value| %s)" % wrap)
        out.append("                .ok_or_else(|| constraint_member_error(name, classes))")
        out.append("        });")
        if getter_only:
            out.append("    }")
            continue
        out.append("        fields.add_field_method_set(name, move |_, this, value: %s| {" % lua_type)
        unwrap = {
            "f32": "value",
            "bool": "value",
            "vec3": "value.0",
            "vec2": "[value.0.x, value.0.y]",
            "transform": "(value.position, value.rotation)",
        }[base]
        out.append("            edit_constraint(&this.ctx, this.id, name, classes, |component| {")
        out.append("                set_%s(component, name, %s)" % (fname, unwrap))
        out.append("            })")
        out.append("        });")
        out.append("    }")

    readings = {}
    for class_name, name, expr in READINGS:
        readings.setdefault((name, expr), []).append(class_name)
    for (name, expr), classes in sorted(readings.items()):
        out.append('    {')
        out.append("        let classes = &[%s];" % class_list(sorted(classes)))
        out.append('        fields.add_field_method_get("%s", move |_, this| {' % name)
        out.append("            // Read-only: solver value, not last-known part transforms.")
        out.append('            require_constraint(&this.ctx, this.id, "%s", classes)?;' % name)
        out.append("            let reading = constraint_reading(&this.ctx, this.id);")
        out.append("            Ok(%s)" % expr)
        out.append("        });")
        out.append('        fields.add_field_method_set("%s", |_, _, _: f32| {' % name)
        out.append(
            '            Err::<(), _>(mlua::Error::RuntimeError("%s is read-only".into()))' % name
        )
        out.append("        });")
        out.append("    }")

    out.append("}")


out = [HEADER]
props = collect()
emit_dispatchers(out, props)
emit_registrations(out, props)
print("\n".join(out))
