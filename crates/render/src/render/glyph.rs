mod atlas;
#[cfg(test)]
mod tests;
pub(super) mod vector;

#[cfg(test)]
pub(crate) use self::atlas::GlyphKey;
pub(crate) use self::atlas::{GlyphAtlas, WHITE_UV_RECT, quantize_position};
pub(crate) use self::vector::{MAX_VECTOR_SIZE, VectorKey, vector_index_for_content};
