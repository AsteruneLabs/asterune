use std::path::Path;

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).expect("model file");
    let scene = asterune_mesh_import::read_path(Path::new(&path))?;
    let world = scene.world_transforms();
    for (index, node) in scene.nodes.iter().enumerate() {
        let Some(mesh) = node.mesh.and_then(|mesh| scene.meshes.get(mesh)) else {
            continue;
        };
        let mut low = glam::Vec3::splat(f32::MAX);
        let mut high = glam::Vec3::splat(f32::MIN);
        for primitive in &mesh.primitives {
            for point in &primitive.positions {
                let placed = world[index].transform_point3(*point) * scene.unit_scale;
                low = low.min(placed);
                high = high.max(placed);
            }
        }
        println!(
            "{}\t{:.3} {:.3} {:.3}\t{:.3} {:.3} {:.3}",
            node.name, low.x, low.y, low.z, high.x, high.y, high.z
        );
    }
    Ok(())
}
