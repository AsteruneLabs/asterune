use crate::app::asset_loader::{AssetKind, AssetLoader, Decoded, Fetch};
use crate::render::Gfx;

#[derive(Default)]
pub(crate) struct SkyState {
    sources: Option<[String; 6]>,
    environment: Option<String>,
    high_clouds: bool,
    high_awaited: bool,
    seen: asterune_game_core::assets::AssetWatch,
    environment_epoch: u64,
    pub(crate) loaded: bool,
    pub(crate) pending: bool,
}

impl SkyState {
    pub(crate) fn shader_kind(&self) -> f32 {
        match (self.loaded, self.environment.is_some()) {
            (false, _) => 0.0,
            (true, true) if self.high_clouds => -1.0,
            (true, false) => 1.0,
            (true, true) => 2.0,
        }
    }

    pub(crate) fn high_cover(&self, cover: f32) -> f32 {
        if self.high_awaited { 0.0 } else { cover }
    }

    pub(crate) fn sync(
        &mut self,
        gfx: &mut Gfx,
        loader: &mut AssetLoader,
        snapshot: Option<asterune_game_protocol::SkySnapshot>,
    ) -> (u16, bool) {
        self.pending = false;
        self.high_awaited = false;
        let change = self.seen.poll();
        if self
            .sources
            .iter()
            .flatten()
            .any(|source| !source.trim().is_empty() && change.reaches(source))
        {
            self.sources = None;
        }
        if snapshot.as_ref().is_some_and(|sky| {
            [&sky.skybox_hdr, &sky.high_clouds]
                .iter()
                .any(|source| !source.trim().is_empty() && change.reaches(source))
        }) {
            self.environment_epoch += 1;
        }
        let environment = snapshot.as_ref().and_then(|sky| {
            let faces = [
                &sky.skybox_rt,
                &sky.skybox_lf,
                &sky.skybox_up,
                &sky.skybox_dn,
                &sky.skybox_bk,
                &sky.skybox_ft,
            ];
            let (map, high) = (sky.skybox_hdr.trim(), sky.high_clouds.trim());
            if !map.is_empty() {
                let (brightness, turned) = (sky.skybox_brightness, sky.skybox_rotation);
                Some((AssetKind::Environment, map.to_owned(), brightness, turned))
            } else if !high.is_empty() && faces.iter().any(|face| face.is_empty()) {
                Some((AssetKind::HighClouds, high.to_owned(), 1.0, 0.0))
            } else {
                None
            }
        });
        let celestial_shown = snapshot
            .as_ref()
            .is_none_or(|sky| sky.celestial_bodies_shown);
        let star_count = snapshot.as_ref().map_or(3000, |sky| sky.star_count);
        if let Some((kind, source, brightness, rotation)) = environment
            && self.sync_environment(gfx, loader, kind, &source, brightness, rotation)
        {
            self.high_awaited =
                self.pending && kind == AssetKind::HighClouds && !(self.loaded && self.high_clouds);
            return (star_count.min(5000), celestial_shown);
        }
        if self.environment.take().is_some() {
            self.sources = Some(Default::default());
            self.loaded = false;
            gfx.set_skybox(None);
        }
        let (sources, stars, celestial) = snapshot.map_or((None, 3000, true), |sky| {
            (
                Some([
                    sky.skybox_rt,
                    sky.skybox_lf,
                    sky.skybox_up,
                    sky.skybox_dn,
                    sky.skybox_bk,
                    sky.skybox_ft,
                ]),
                sky.star_count,
                sky.celestial_bodies_shown,
            )
        });
        if sources != self.sources {
            self.sources = sources.clone();
            match sources {
                None => {
                    gfx.set_skybox(None);
                    self.loaded = false;
                }
                Some(values) if values.iter().all(String::is_empty) => {
                    gfx.set_skybox(None);
                    self.loaded = false;
                }
                Some(values) if values.iter().all(|value| !value.is_empty()) => {
                    let mut failed = false;
                    for source in &values {
                        match loader.request(AssetKind::SkyFace, source) {
                            Fetch::Ready(Decoded::Pixels { .. }) => {}
                            Fetch::Pending => self.pending = true,
                            Fetch::Failed => {
                                if loader.settled(AssetKind::SkyFace, source) {
                                    failed = true;
                                } else {
                                    self.pending = true;
                                }
                            }
                            Fetch::Ready(_) => failed = true,
                        }
                    }
                    if self.pending {
                        self.sources = None;
                        return (stars.min(5000), celestial);
                    }
                    if failed {
                        gfx.set_skybox(None);
                        self.loaded = false;
                        return (stars.min(5000), celestial);
                    }
                    let faces: Vec<(Vec<u8>, u32)> = values
                        .iter()
                        .filter_map(|source| match loader.peek(AssetKind::SkyFace, source) {
                            Some(Decoded::Pixels { rgba, size }) => Some((rgba.clone(), *size)),
                            _ => None,
                        })
                        .collect();
                    let side = faces.iter().map(|(_, size)| *size).min().unwrap_or(1);
                    let faces: Vec<Vec<u8>> = faces
                        .into_iter()
                        .map(|(rgba, size)| {
                            if size == side {
                                return rgba;
                            }
                            image::RgbaImage::from_raw(size, size, rgba).map_or_else(
                                || vec![0; (side * side * 4) as usize],
                                |face| {
                                    image::imageops::resize(
                                        &face,
                                        side,
                                        side,
                                        image::imageops::FilterType::Triangle,
                                    )
                                    .into_raw()
                                },
                            )
                        })
                        .collect();
                    match <[Vec<u8>; 6]>::try_from(faces) {
                        Ok(faces) => {
                            gfx.set_skybox(Some(&faces));
                            self.loaded = true;
                        }
                        _ => self.sources = None,
                    }
                }
                Some(_) => {
                    gfx.set_skybox(None);
                    self.loaded = false;
                }
            }
        }
        (stars.min(5000), celestial)
    }

    fn sync_environment(
        &mut self,
        gfx: &mut Gfx,
        loader: &mut AssetLoader,
        kind: AssetKind,
        source: &str,
        brightness: f32,
        rotation: f32,
    ) -> bool {
        let key = format!(
            "{kind:?}|{source}|{}|{}|{}",
            brightness.to_bits(),
            rotation.to_bits(),
            self.environment_epoch
        );
        if self.environment.as_deref() == Some(key.as_str()) {
            return true;
        }
        let map = match loader.request(kind, source) {
            Fetch::Ready(Decoded::Environment(map)) => std::sync::Arc::clone(map),
            Fetch::Pending => {
                self.pending = true;
                return true;
            }
            Fetch::Failed => {
                self.pending = !loader.settled(kind, source);
                return self.pending;
            }
            Fetch::Ready(_) => return false,
        };
        let name = format!("sky-environment:{key}");
        match loader.derive(&name, move || {
            Box::new(move || {
                let (side, faces) = crate::render::environment_cube(&map, brightness, rotation);
                Ok(Decoded::CubeFaces { side, faces })
            })
        }) {
            Fetch::Pending => {
                self.pending = true;
                return true;
            }
            Fetch::Failed => return false,
            Fetch::Ready(_) => {
                if let Some(Decoded::CubeFaces { side, faces }) = loader.take_derived(&name) {
                    let high_clouds = kind == AssetKind::HighClouds;
                    gfx.set_skybox_environment(side, &faces, !high_clouds);
                    self.high_clouds = high_clouds;
                    self.loaded = true;
                    self.environment = Some(key);
                    self.sources = None;
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clouds_of(image: &std::path::Path) -> asterune_game_protocol::SkySnapshot {
        use asterune_game_core::datamodel::{DataModel, RuntimeContext};
        use asterune_game_core::instance::object::BuiltinComponent;
        use asterune_game_core::instance::{
            ClassId, CloudsComponent, Environment, EnvironmentComponent, InstanceComponent,
        };
        let clouds = EnvironmentComponent::new(Environment::Clouds(CloudsComponent {
            high_cover: 0.0,
            high_image: image.to_string_lossy().into_owned(),
            ..Default::default()
        }));
        let mut model = DataModel::new(RuntimeContext::Studio);
        let root = model.find_service("World").unwrap();
        let environment = model.instances.allocate(
            ClassId::Environment,
            "Environment",
            InstanceComponent::Environment(Default::default()),
        );
        model.instances.set_parent(environment, Some(root)).unwrap();
        model
            .instances
            .add_builtin(environment, BuiltinComponent::Environment(Box::new(clouds)))
            .unwrap();
        let world =
            asterune_game_core::World::from_instance_arena(RuntimeContext::Studio, model.instances)
                .unwrap();
        world.sky_snapshot().expect("a picture to load")
    }

    #[test]
    fn high_cover_waits_for_texture() {
        let Ok(mut gfx) = Gfx::new_offscreen(16, 16) else {
            eprintln!("skipping high cloud test: no compatible GPU adapter");
            return;
        };
        let path = asterune_testkit::scratch_path("high-clouds").with_extension("png");
        image::GrayImage::from_pixel(16, 8, image::Luma([255]))
            .save(&path)
            .unwrap();
        for (image, kind) in [(path.clone(), -1.0), (path.with_extension("none"), 0.0)] {
            let snapshot = clouds_of(&image);
            let mut loader = AssetLoader::new();
            let mut sky = SkyState::default();
            sky.sync(&mut gfx, &mut loader, Some(snapshot.clone()));
            assert!(sky.pending, "{image:?} was here at once");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while sky.pending {
                assert_eq!(sky.high_cover(0.6), 0.0, "streaks stand in for {image:?}");
                assert!(
                    std::time::Instant::now() < deadline,
                    "{image:?} never settled"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
                loader.poll();
                sky.sync(&mut gfx, &mut loader, Some(snapshot.clone()));
            }
            assert_eq!((sky.high_cover(0.6), sky.shader_kind()), (0.6, kind));
        }
        std::fs::remove_file(path).unwrap();
    }
}
