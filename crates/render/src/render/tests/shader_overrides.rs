use std::sync::Arc;

use glam::Mat4;

use crate::render::builtin_shaders::{self, ShaderOverride, ShaderSet};
use crate::render::{
    Geometry, Gfx, GuiRenderData, ParticleBatcher, effects, perspective_reverse_z,
};

fn magenta_tonemap() -> String {
    let builtin = builtin_shaders::builtin("post/tonemap").unwrap();
    let at = builtin
        .find("@fragment\nfn fs_main")
        .expect("the tonemap's fragment stage");
    format!(
        "{}@fragment\nfn fs_main(in: FullscreenOut) -> @location(0) vec4<f32> {{\n    \
         _ = textureLoad(t_scene, vec2<i32>(in.position.xy), 0);\n    \
         return vec4<f32>(1.0, 0.0, 1.0, 1.0);\n}}\n",
        &builtin[..at]
    )
}

fn frame(overrides: Vec<ShaderOverride>) -> Option<(Vec<u8>, Arc<ShaderSet>)> {
    let set = Arc::new(ShaderSet::new(overrides));
    builtin_shaders::install(set.clone());
    let Ok(mut gfx) = Gfx::new_offscreen(16, 16) else {
        eprintln!("skipping shader overrides: no compatible GPU adapter");
        return None;
    };
    gfx.set_offscreen_readback(true);
    gfx.set_temporal_accumulation(false);
    let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
    let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    let pixels = gfx
        .render(
            std::iter::empty(),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            perspective_reverse_z(1.0, 1.0, 0.1, 100.0) * Mat4::IDENTITY,
            effects::PostProcess::default(),
            None,
        )
        .expect("an offscreen frame")
        .expect("its pixels");
    Some((pixels, set))
}

#[test]
fn invalid_custom_tonemap_falls_back() {
    let Some((pixels, set)) = frame(vec![ShaderOverride {
        id: "builtin://post/tonemap".into(),
        source: magenta_tonemap(),
        file: Some("shaders/tonemap.wgsl".into()),
    }]) else {
        return;
    };
    assert!(set.problems().is_empty(), "{:?}", set.problems());
    assert!(
        set.uses()
            .iter()
            .any(|(id, uses)| id == "builtin://post/tonemap" && *uses > 0),
        "{:?}",
        set.uses()
    );
    let centre = &pixels[(8 * 16 + 8) * 4..][..4];
    assert_eq!(&centre[..3], [255, 0, 255], "the override drew the frame");

    let Some((pixels, set)) = frame(vec![ShaderOverride {
        id: "builtin://post/tonemap".into(),
        source: format!(
            "{}\nfn broken() -> f32 {{ return nope; }}\n",
            magenta_tonemap()
        ),
        file: Some("shaders/tonemap.wgsl".into()),
    }]) else {
        return;
    };
    let centre = &pixels[(8 * 16 + 8) * 4..][..4];
    assert_ne!(&centre[..3], [255, 0, 255], "the built-in drew instead");
    let problems = set.problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].to_string().starts_with("shaders/tonemap.wgsl:"),
        "{}",
        problems[0]
    );
    builtin_shaders::install(Arc::new(ShaderSet::default()));
}
