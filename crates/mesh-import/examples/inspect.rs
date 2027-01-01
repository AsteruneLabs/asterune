use std::path::Path;
use std::time::Instant;

use asterune_mesh_import::plan;
use asterune_mesh_import::plan::PlanNode;

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .expect("model file or export directory");
    let started = Instant::now();
    let scene = asterune_mesh_import::read_path(Path::new(&path))?;
    let read = started.elapsed();
    let plan = plan::plan(
        &scene,
        &plan::ImportOptions {
            max_triangles: usize::MAX,
            ..Default::default()
        },
    )?;
    let report = &plan.report;
    println!("{}", report.summary());
    println!(
        "{} materials, {} textures, {:.1} MiB compressed; read {:.3}s, plan {:.3}s",
        report.materials,
        report.textures,
        report.texture_bytes as f64 / 1048576.0,
        read.as_secs_f64(),
        started.elapsed().as_secs_f64() - read.as_secs_f64()
    );
    fn blobs(node: &PlanNode, out: &mut Vec<Vec<u8>>) {
        if let Some(part) = &node.part {
            out.push(asterune_geometry::encode_mesh(&part.mesh));
        }
        for child in &node.children {
            blobs(child, out);
        }
    }
    let mut geometry = Vec::new();
    blobs(&plan.root, &mut geometry);
    let total: usize = geometry.iter().map(Vec::len).sum();
    let unique: std::collections::HashSet<_> = geometry.iter().collect();
    let stored: usize = unique.iter().map(|b| b.len()).sum();
    println!(
        "geometry: {} unique meshes, {:.1} MiB / {:.1} MiB expanded",
        unique.len(),
        stored as f64 / 1048576.,
        total as f64 / 1048576.
    );
    for warning in &report.warnings {
        println!("note: {warning}");
    }
    println!(
        "{} light(s), {} camera(s), environment {:?}",
        scene.lights.len(),
        scene.cameras.len(),
        scene
            .environment
            .as_ref()
            .map(|e| (&e.path, e.intensity, e.explicit, e.sky_level, e.sun))
    );
    let world = scene.world_transforms();
    for light in &scene.lights {
        let direction = world[light.node]
            .transform_vector3(light.direction)
            .normalize();
        let position = world[light.node].w_axis.truncate() * scene.unit_scale;
        println!(
            "  light {:?}\n    world direction {direction:?}, position {position:?} m",
            light
        );
    }
    for camera in &scene.cameras {
        println!("  camera {:?}", camera);
    }
    if std::env::args().any(|arg| arg == "--materials") {
        for material in &scene.materials {
            let name = |t: &Option<asterune_mesh_import::texture::ImportedTexture>| {
                t.as_ref().map(|t| t.name.clone()).unwrap_or_default()
            };
            println!(
                "  {:<52} alpha {} ds {} tr {:.1} rough {:.2} metal {:.2} col {:?} | {} | {} | {} | {} | emit {:?}",
                material.name,
                material.alpha_mode,
                u8::from(material.double_sided),
                material.transmission,
                material.roughness,
                material.metallic,
                material.base_color,
                name(&material.color_texture),
                name(&material.normal_texture),
                name(&material.metallic_roughness_texture),
                name(&material.emissive_texture),
                material.emissive_average,
            );
        }
    }
    Ok(())
}
