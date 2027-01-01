use asterune_core_types::materials::BlockFormat;
use asterune_core_types::materials::encode::{
    Rgba, encode_height_chain, encode_mip_chain, encode_surface_chain,
};
use asterune_core_types::materials::mips::MipContent;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [image, kind, levels, out, bumps @ ..] = arguments.as_slice() else {
        return Err(
            "usage: encode_material_map <image.png> <normal|color|surface|height> <levels> <out.bin> \
             [<normal.png> <normal strength> <roughness>]"
                .into(),
        );
    };
    let picture = image::open(image)?.to_rgba8();
    let (width, height) = picture.dimensions();
    if let [normal, strength, roughness] = bumps {
        let normal = image::open(normal)?.to_rgba8();
        if kind != "surface" || width != height || normal.dimensions() != (width, height) {
            return Err("a surface map and its normal map must be one square size".into());
        }
        let surface = Rgba::new(width, height, picture.into_raw()).ok_or("an empty image")?;
        let normal = Rgba::new(width, height, normal.into_raw()).ok_or("an empty image")?;
        let chain = encode_surface_chain(
            &surface,
            &normal,
            strength.parse()?,
            roughness.parse()?,
            levels.parse()?,
        );
        std::fs::write(out, chain)?;
        return Ok(());
    }
    if kind == "height" {
        let heights: Vec<f32> = picture
            .pixels()
            .map(|pixel| f32::from(pixel[0]) / 255.0)
            .collect();
        if width != height {
            return Err("a height map must be square".into());
        }
        std::fs::write(out, encode_height_chain(&heights, width))?;
        return Ok(());
    }
    let (format, content) = match kind.as_str() {
        "normal" => (BlockFormat::Bc3, MipContent::PackedNormal),
        "color" => (BlockFormat::Bc1, MipContent::Color),
        "surface" => (BlockFormat::Bc1, MipContent::Linear),
        other => return Err(format!("unknown map kind {other:?}").into()),
    };
    let rgba = Rgba::new(width, height, picture.into_raw()).ok_or("an empty image")?;
    let chain = encode_mip_chain(&rgba, format, levels.parse()?, content);
    std::fs::write(out, chain)?;
    Ok(())
}
