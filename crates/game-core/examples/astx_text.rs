use asterune_game_core::instance::{InstanceArena, InstanceComponent};
use asterune_game_core::serialize::load_astx;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: astx_text <file.astx>")?;
    let arena = load_astx(&std::fs::read(&path)?)?;
    let roots: Vec<_> = arena
        .iter()
        .filter(|node| node.parent.is_none())
        .map(|node| node.id)
        .collect();
    let mut scripts = Vec::new();
    fn walk(
        arena: &InstanceArena,
        id: u64,
        depth: usize,
        path: &str,
        scripts: &mut Vec<(String, String)>,
    ) {
        let Some(node) = arena.get(id) else { return };
        let here = if path.is_empty() {
            node.name.clone()
        } else {
            format!("{path}/{}", node.name)
        };
        println!(
            "{}{} ({})",
            "  ".repeat(depth),
            node.name,
            node.class.name()
        );
        if let InstanceComponent::Script(script) = &node.component {
            scripts.push((
                format!("{here} ({})", node.class.name()),
                script.source.clone(),
            ));
        }
        for child in arena.children(id) {
            walk(arena, child, depth + 1, &here, scripts);
        }
    }
    for root in roots {
        walk(&arena, root, 0, "", &mut scripts);
    }
    for (path, source) in scripts {
        println!("\n==== {path} ====");
        print!("{source}");
        if !source.ends_with('\n') {
            println!();
        }
    }
    Ok(())
}
