use glam::Mat4;

pub(super) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

pub(crate) const DEPTH_CLEAR: f32 = 0.0;

pub(crate) const DEPTH_NEARER: wgpu::CompareFunction = wgpu::CompareFunction::Greater;

pub(crate) const DEPTH_NEARER_OR_EQUAL: wgpu::CompareFunction = wgpu::CompareFunction::GreaterEqual;

pub fn perspective_reverse_z(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    glam::camera::rh::proj::directx::perspective(fov_y, aspect, far, near)
}

pub fn perspective_infinite_reverse_z(fov_y: f32, aspect: f32, near: f32) -> Mat4 {
    glam::camera::rh::proj::directx::perspective_infinite_reverse(fov_y, aspect, near)
}

pub fn unproject_ray(inverse_view_proj: Mat4, ndc: glam::Vec2) -> glam::Vec3 {
    let near = inverse_view_proj * glam::Vec4::new(ndc.x, ndc.y, 1.0, 1.0);
    let far = inverse_view_proj * glam::Vec4::new(ndc.x, ndc.y, 0.0, 1.0);
    far.truncate() * near.w - near.truncate() * far.w
}

pub fn orthographic_reverse_z(
    left: f32,
    right: f32,
    bottom: f32,
    top: f32,
    near: f32,
    far: f32,
) -> Mat4 {
    glam::camera::rh::proj::directx::orthographic(left, right, bottom, top, far, near)
}
