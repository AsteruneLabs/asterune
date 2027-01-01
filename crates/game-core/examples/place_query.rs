use asterune_game_core::instance::InstanceComponent;
use asterune_game_core::serialize::load_astx;
fn main() {
    let arena = load_astx(&std::fs::read(std::env::args().nth(1).unwrap()).unwrap()).unwrap();
    let path = |mut id: u64| {
        let mut parts = vec![];
        while let Some(n) = arena.get(id) {
            parts.push(n.name.clone());
            match n.parent {
                Some(p) => id = p,
                None => break,
            }
        }
        parts.reverse();
        parts.join("/")
    };
    println!("== spawn points ==");
    for n in arena.iter() {
        if let Some(object) = arena.object(n.id)
            && arena
                .orphan_components_of(n.id)
                .iter()
                .any(|name| name == "SpawnPoint")
        {
            println!(
                "  {} at {:?} size {:?}",
                path(n.id),
                arena.world_pose(n.id).unwrap_or_default().position,
                object.size(),
            );
        }
    }
    println!("\n== part bounds by region ==");
    let mut lo = glam::Vec3::splat(f32::MAX);
    let mut hi = glam::Vec3::splat(f32::MIN);
    let mut big: Vec<(f32, String, glam::Vec3)> = vec![];
    for n in arena.iter() {
        if let Some(o) = arena.object(n.id).filter(|o| o.geometry.is_some()) {
            let position = arena.world_pose(n.id).unwrap_or_default().position;
            lo = lo.min(position);
            hi = hi.max(position);
            let size = o.size();
            big.push((size.x * size.y * size.z, path(n.id), position));
        }
    }
    println!("  min {lo:?}\n  max {hi:?}");
    big.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("\n== largest parts (candidate ground) ==");
    for (volume, name, position) in big.iter().take(8) {
        println!("  {volume:>12.0}  {name} at {position:?}");
    }
    println!("\n== parts near the spawn (-4, 9.7, 183.5) ==");
    let spawn = glam::Vec3::new(-4.0, 9.7, 183.5);
    let mut near: Vec<(f32, String, glam::Vec3, glam::Vec3, bool, bool, f32)> = vec![];
    for n in arena.iter() {
        if let Some(o) = arena.object(n.id).filter(|o| o.geometry.is_some()) {
            let position = arena.world_pose(n.id).unwrap_or_default().position;
            let d = position.distance(spawn);
            if d < 120.0 {
                near.push((
                    d,
                    path(n.id),
                    position,
                    o.size(),
                    o.body.is_none(),
                    o.collider.as_ref().is_some_and(|c| c.enabled && !c.sensor),
                    o.renderable.as_ref().map_or(1.0, |r| r.transparency),
                ));
            }
        }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!("  {} parts within 120 m", near.len());
    for (d, name, position, size, anchored, collide, transparency) in near.iter().take(10) {
        println!(
            "  {d:>7.1}  {name} at {position:?} size {size:?} anchored={anchored} collide={collide} transparency={transparency}"
        );
    }
    println!("\n== Shared ==");
    for n in arena.iter() {
        let full = path(n.id);
        if full.starts_with("DataModel/Shared") && full.matches('/').count() <= 2 {
            println!("  {full} [{}]", n.class.name());
        }
    }
    println!("\n== GUI objects under PlayerTemplate.UI ==");
    for n in arena.iter() {
        if let InstanceComponent::GuiObject(g) = &n.component {
            let full = path(n.id);
            if full.contains("PlayerTemplate/UI") {
                println!(
                    "  {full}\n     visible={} pos=({:?},{:?}) size=({:?},{:?}) bg={:?} bgtrans={} text={:?}",
                    g.visible,
                    g.position[0],
                    g.position[1],
                    g.size[0],
                    g.size[1],
                    g.background_color,
                    g.background_transparency,
                    g.text
                        .as_ref()
                        .map(|t| (t.text.clone(), t.text_size, t.text_scaled))
                );
            }
        }
    }
    println!("\n== ScreenGuis ==");
    for n in arena.iter() {
        if let InstanceComponent::GuiLayer(gui) = &n.component {
            println!(
                "  {} enabled={} kind={:?}",
                path(n.id),
                gui.enabled,
                gui.kind
            );
        }
    }
}
