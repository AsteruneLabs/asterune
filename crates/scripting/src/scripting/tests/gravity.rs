use super::{host, run_checked};

#[test]
fn each_gravity_field_samples_own_settings() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local function volume()
            local part = Object.block({ Parent = world })
            part:RemoveComponent(RigidBody)
            part:GetComponent(Geometry).Size = Vector3.new(20, 20, 20)
            return part
        end
        local first = volume():AddComponent(GravityField)
        first.Shape = Enum.GravityFieldShape.Box
        first.Direction = Vector3.new(1, 0, 0)
        first.Strength = 10
        local second = volume():AddComponent(GravityField)
        second.Shape = Enum.GravityFieldShape.Box
        second.Direction = Vector3.new(0, 0, 1)
        second.Strength = 30
        assert(first:GetPullAt(Vector3.zero) == Vector3.new(10, 0, 0))
        assert(second:GetPullAt(Vector3.zero) == Vector3.new(0, 0, 30))
        first.Enabled = false
        assert(first:GetPullAt(Vector3.zero) == Vector3.zero)
        assert(second:GetPullAt(Vector3.zero) == Vector3.new(0, 0, 30))
    "#,
        "individual-fields",
    );
}
