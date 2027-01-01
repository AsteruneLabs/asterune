use anyhow::{Context, Result};

pub use crate::assets::icons::VECTOR_SOURCES;

pub fn vector_index(name: &str) -> Option<u16> {
    VECTOR_SOURCES
        .iter()
        .position(|(candidate, _)| *candidate == name)
        .and_then(|index| u16::try_from(index).ok())
}

pub fn vector_index_for_content(content: &str) -> Option<u16> {
    vector_index(content.strip_prefix("asterune://icon/")?)
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct VectorKey {
    pub icon: u16,
    pub width: u16,
    pub height: u16,
}

pub const MAX_VECTOR_SIZE: u16 = 512;

pub fn parse_vector_sources() -> Result<Vec<resvg::usvg::Tree>> {
    let options = resvg::usvg::Options::default();
    let resolvers = resvg::usvg::Resolvers::default();
    VECTOR_SOURCES
        .iter()
        .map(|(name, source)| {
            resvg::usvg::Tree::from_str(source, &options, &resolvers)
                .with_context(|| format!("failed to parse bundled vector icon '{name}'"))
        })
        .collect()
}

pub fn rasterize_vector(tree: &resvg::usvg::Tree, width: u16, height: u16) -> Option<Vec<u8>> {
    let (width, height) = (width.max(1) as u32, height.max(1) as u32);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    let size = tree.size();
    let transform = resvg::tiny_skia::Transform::from_scale(
        width as f32 / size.width().max(f32::EPSILON),
        height as f32 / size.height().max(f32::EPSILON),
    );
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Some(pixmap.pixels().iter().map(|pixel| pixel.alpha()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_vector_icons_parse() {
        let trees = parse_vector_sources().expect("bundled icons parse");
        assert_eq!(trees.len(), VECTOR_SOURCES.len());
    }

    #[test]
    fn vector_names_are_unique() {
        let mut names: Vec<&str> = VECTOR_SOURCES.iter().map(|(name, _)| *name).collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count, "a duplicate name shadows an icon");
    }

    #[test]
    fn vector_raster_is_antialiased() {
        let trees = parse_vector_sources().expect("bundled icons parse");
        let icon = vector_index("chat").expect("chat is bundled") as usize;
        let mask = rasterize_vector(&trees[icon], 20, 20).expect("a 20px raster");
        assert_eq!(mask.len(), 20 * 20);
        assert!(mask.iter().any(|&value| value > 200), "the icon has ink");
        assert!(mask.contains(&0), "and it has ground");
        assert!(
            mask.iter().any(|&value| (16..240).contains(&value)),
            "an edge rasterized at its own size is antialiased, not binary"
        );
    }

    #[test]
    fn content_ids_resolve_to_vector_icons() {
        assert!(vector_index_for_content("asterune://icon/chat").is_some());
        assert!(vector_index_for_content("asterune://icon/nothing-here").is_none());
        assert!(vector_index_for_content("example://12345").is_none());
    }
}
