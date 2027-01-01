use glam::{DMat4, DQuat, DVec3};

use super::document::Properties;

pub(crate) struct Local {
    pub matrix: DMat4,
    pub rotation: DQuat,
    pub scale: DVec3,
    pub inherit: i64,
}

#[derive(Clone, Copy)]
pub(crate) struct World {
    pub matrix: DMat4,
    pub rotation: DQuat,
}

impl Local {
    pub fn world(&self, parent: World, parent_scale: DVec3) -> World {
        let rotation = parent.rotation * self.rotation;
        let mut parent_rs = parent.matrix;
        parent_rs.w_axis = glam::DVec4::W;
        let parent_s = DMat4::from_quat(parent.rotation.conjugate()) * parent_rs;
        let local_r = DMat4::from_quat(self.rotation);
        let local_s = DMat4::from_scale(self.scale);
        let mut matrix = match self.inherit {
            1 => parent_rs * local_r * local_s,
            2 => {
                DMat4::from_quat(rotation)
                    * parent_s
                    * DMat4::from_scale(parent_scale.recip())
                    * local_s
            }
            _ => DMat4::from_quat(rotation) * parent_s * local_s,
        };
        matrix.w_axis = parent
            .matrix
            .transform_point3(self.matrix.w_axis.truncate())
            .extend(1.0);
        World { matrix, rotation }
    }
}

pub(crate) fn euler(degrees: DVec3, order: i64) -> DQuat {
    let (x, y, z) = (
        degrees.x.to_radians(),
        degrees.y.to_radians(),
        degrees.z.to_radians(),
    );
    let (rx, ry, rz) = (
        DQuat::from_rotation_x(x),
        DQuat::from_rotation_y(y),
        DQuat::from_rotation_z(z),
    );
    match order {
        1 => ry * rz * rx,
        2 => rx * rz * ry,
        3 => rz * rx * ry,
        4 => ry * rx * rz,
        5 => rx * ry * rz,
        _ => rz * ry * rx,
    }
}

pub(crate) fn local(
    props: &Properties<'_, '_, '_>,
    animated: &std::collections::HashMap<&str, DVec3>,
) -> Local {
    let zero = DVec3::ZERO;
    let property = |name: &str, default: DVec3| {
        animated
            .get(name)
            .copied()
            .unwrap_or_else(|| props.vec3_or(name, default))
    };
    let translation = property("Lcl Translation", zero);
    let rotation = property("Lcl Rotation", zero);
    let scaling = property("Lcl Scaling", DVec3::ONE);
    let rotation_offset = props.vec3_or("RotationOffset", zero);
    let rotation_pivot = props.vec3_or("RotationPivot", zero);
    let scaling_offset = props.vec3_or("ScalingOffset", zero);
    let scaling_pivot = props.vec3_or("ScalingPivot", zero);
    let active = props.int("RotationActive").unwrap_or(0) != 0;
    let (order, pre, post) = if active {
        (
            props.int("RotationOrder").unwrap_or(0),
            props.vec3_or("PreRotation", zero),
            props.vec3_or("PostRotation", zero),
        )
    } else {
        (0, zero, zero)
    };
    let rotate = |quat: DQuat| DMat4::from_quat(quat);
    let matrix = DMat4::from_translation(translation)
        * DMat4::from_translation(rotation_offset)
        * DMat4::from_translation(rotation_pivot)
        * rotate(euler(pre, 0))
        * rotate(euler(rotation, order))
        * rotate(euler(post, 0)).inverse()
        * DMat4::from_translation(-rotation_pivot)
        * DMat4::from_translation(scaling_offset)
        * DMat4::from_translation(scaling_pivot)
        * DMat4::from_scale(scaling)
        * DMat4::from_translation(-scaling_pivot);
    Local {
        matrix,
        rotation: euler(pre, 0) * euler(rotation, order) * euler(post, 0).conjugate(),
        scale: scaling,
        inherit: props.int("InheritType").unwrap_or(0),
    }
}

pub(crate) fn geometric(props: &Properties<'_, '_, '_>) -> DMat4 {
    let translation = props.vec3_or("GeometricTranslation", DVec3::ZERO);
    let rotation = props.vec3_or("GeometricRotation", DVec3::ZERO);
    let scaling = props.vec3_or("GeometricScaling", DVec3::ONE);
    DMat4::from_translation(translation)
        * DMat4::from_quat(euler(rotation, 0))
        * DMat4::from_scale(scaling)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_inheritance_keeps_rotation_and_translation_separate() {
        let parent = World {
            matrix: DMat4::from_scale(DVec3::new(2.0, 3.0, 4.0)),
            rotation: DQuat::IDENTITY,
        };
        let mut child = Local {
            matrix: DMat4::from_translation(DVec3::X),
            rotation: DQuat::from_rotation_z(std::f64::consts::FRAC_PI_2),
            scale: DVec3::ONE,
            inherit: 0,
        };
        for (inherit, expected_x) in [(0, DVec3::Y * 2.0), (1, DVec3::Y * 3.0), (2, DVec3::Y)] {
            child.inherit = inherit;
            let world = child.world(parent, DVec3::new(2.0, 3.0, 4.0));
            assert!((world.matrix.transform_vector3(DVec3::X) - expected_x).length() < 1e-9);
            assert_eq!(world.matrix.w_axis.truncate(), DVec3::X * 2.0);
        }
        child.inherit = 2;
        let world = child.world(parent, DVec3::splat(2.0));
        assert!((world.matrix.transform_vector3(DVec3::X) - DVec3::Y).length() < 1e-9);
        assert!((world.matrix.transform_vector3(DVec3::Y) + DVec3::X * 1.5).length() < 1e-9);
    }

    #[test]
    fn xyz_order_turns_about_x_first() {
        let quat = euler(DVec3::new(90.0, 90.0, 0.0), 0);
        let turned = quat * DVec3::Y;
        assert!((turned - DVec3::X).length() < 1e-9, "{turned}");
    }
}
