use crate::Effort;

pub fn encode(width: u32, height: u32, rgba: &[u8], opaque: bool, effort: Effort) -> Vec<u8> {
    use intel_tex_2::bc7;
    let settings = match (effort, opaque) {
        (Effort::Quick, true) => bc7::opaque_ultra_fast_settings(),
        (Effort::Quick, false) => bc7::alpha_ultra_fast_settings(),
        (Effort::Fine, true) => bc7::opaque_very_fast_settings(),
        (Effort::Fine, false) => bc7::alpha_very_fast_settings(),
        (Effort::Best, true) => bc7::opaque_basic_settings(),
        (Effort::Best, false) => bc7::alpha_basic_settings(),
    };
    let padded_width = width.next_multiple_of(4);
    let padded_height = height.next_multiple_of(4);
    let mut padded;
    let pixels: &[u8] = if (padded_width, padded_height) == (width, height) {
        rgba
    } else {
        padded = Vec::with_capacity((padded_width * padded_height * 4) as usize);
        for y in 0..padded_height {
            for x in 0..padded_width {
                let at = ((y.min(height - 1) * width + x.min(width - 1)) * 4) as usize;
                padded.extend_from_slice(&rgba[at..at + 4]);
            }
        }
        &padded
    };
    bc7::compress_blocks(
        &settings,
        &intel_tex_2::RgbaSurface {
            data: pixels,
            width: padded_width,
            height: padded_height,
            stride: padded_width * 4,
        },
    )
}
