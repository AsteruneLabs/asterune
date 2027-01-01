pub(crate) mod camera;
pub(crate) mod gizmo;
pub(crate) mod gui_gizmo;
pub(crate) mod gui_overlay;
pub(crate) mod markers;
pub(crate) mod mesh_edit;
pub(crate) mod overlay;
mod scene;

use anyhow::{Context, Result};
use asterune_game_core::instance::InstanceId;
pub use camera::{EditorViewPreset, FlyDirection};
pub use gizmo::rest_on_surface;
pub use scene::look::EditorLook;
pub use scene::{Course, EditorAxis, GuiDrop, PersonMark};
pub(crate) use scene::{EditorScene, GizmoShow, composition_guides, rig_preview_layer};

use crate::render::{Gfx, GuiRenderData, ParticleBatcher};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditorFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

const PICTURES_WAIT: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_secs(10);

const RENDER_STEP: f32 = 1.0 / 30.0;

const SETTLE_FRAMES: usize = 16;
const SETTLED_CHANGE: f32 = 0.1;

const STEADY_PICTURES: usize = 4;
const SETTLE_CELL: usize = 16;

fn change_between(before: &EditorFrame, now: &EditorFrame) -> f32 {
    let width = now.width as usize;
    let columns = width.div_ceil(SETTLE_CELL);
    let mut cells = vec![[0i32; 4]; columns * (now.height as usize).div_ceil(SETTLE_CELL)];
    for (index, (before, now)) in before
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(now.rgba.as_chunks::<4>().0)
        .enumerate()
    {
        let (x, y) = (index % width, index / width);
        let cell = &mut cells[y / SETTLE_CELL * columns + x / SETTLE_CELL];
        for channel in 0..3 {
            cell[channel] += i32::from(now[channel]) - i32::from(before[channel]);
        }
    }
    let total: f32 = cells
        .iter()
        .flat_map(|cell| &cell[..3])
        .map(|sum| sum.unsigned_abs() as f32)
        .sum();
    total / (now.rgba.len() / 4 * 3).max(1) as f32
}

pub struct EditorViewport {
    gfx: Gfx,
    scene: EditorScene,
    particles: ParticleBatcher,
}

// SAFETY: edit-mode viewports exclusively own their WGPU context, world, and
// every `Rc` alias (geometry, the pictures parts wear) held by their private
// mesh list and picture store. Moving the whole viewport transfers all of
// those aliases together; no handle can remain on the source thread (the
// picture loader's threads hold none). WGPU's owned handles are Send, and Studio serializes
// access by moving the viewport into one render task at a time.
unsafe impl Send for EditorViewport {}

impl EditorViewport {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let width = width.max(1);
        let height = height.max(1);
        let gfx = Gfx::new_offscreen(width, height)?;
        let particles = crate::app::particle_batcher(&gfx);
        let mut scene = EditorScene::new();
        scene.set_size(width, height);
        Ok(Self {
            gfx,
            scene,
            particles,
        })
    }

    pub fn set_astx(&mut self, bytes: &[u8]) -> Result<()> {
        self.scene.set_astx(&self.gfx, bytes, &[])
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        self.scene.set_size(width, height);
        self.gfx.resize(width, height);
    }

    pub fn orbit(&mut self, delta_x: f32, delta_y: f32) {
        self.scene.orbit(delta_x, delta_y);
    }

    pub fn pan(&mut self, delta_x: f32, delta_y: f32) {
        self.scene.pan(delta_x, delta_y);
    }

    pub fn zoom(&mut self, wheel_delta: f32) {
        self.scene.zoom(wheel_delta);
    }

    pub fn frame_selected(&mut self) -> bool {
        self.scene.frame_selected()
    }

    pub fn look_at(&mut self, eye: glam::Vec3, focus: glam::Vec3) {
        self.scene.look_at(eye, focus);
    }

    pub fn set_grid_visible(&mut self, visible: bool) {
        self.scene.set_grid_visible(visible);
    }

    pub fn set_view_preset(&mut self, preset: EditorViewPreset) {
        self.scene.set_view_preset(preset);
    }

    pub fn reload_materials(&mut self) {
        self.gfx.reload_materials();
    }

    pub fn set_editor_look(&mut self, look: EditorLook) {
        self.scene.set_editor_look(look);
    }

    pub fn set_shown(&mut self, name: &str, on: bool) -> bool {
        self.scene.set_shown(name, on)
    }

    pub fn eye(&self) -> glam::Vec3 {
        self.scene.camera_ref().eye()
    }

    pub fn focus(&self) -> glam::Vec3 {
        self.scene.camera_ref().focus()
    }

    pub fn orthographic(&self) -> bool {
        self.scene.camera_ref().orthographic()
    }

    pub fn set_orthographic(&mut self, orthographic: bool) {
        self.scene.camera_mut().set_orthographic(orthographic);
    }

    pub fn settle_camera(&mut self) {
        for _ in 0..128 {
            if !self.scene.advance(0.1) {
                break;
            }
        }
    }

    pub fn set_selected(&mut self, selected: impl IntoIterator<Item = InstanceId>) {
        self.scene.set_selected(selected);
    }

    pub fn selected(&self) -> &[InstanceId] {
        self.scene.selected()
    }

    pub fn primary(&self) -> Option<InstanceId> {
        self.scene.primary()
    }

    pub fn selected_screen_position(&self) -> Option<[f32; 2]> {
        self.scene.selected_screen_position()
    }

    pub fn selected_screen_bounds(&self) -> Option<[[f32; 2]; 2]> {
        self.scene.selected_screen_bounds()
    }

    pub fn selected_axis_handle(
        &self,
        axis: EditorAxis,
        local_orientation: bool,
        distance_pixels: f32,
    ) -> Option<[f32; 2]> {
        self.scene
            .selected_axis_handle(axis, local_orientation, distance_pixels)
    }

    pub fn axis_world_direction(
        &self,
        axis: EditorAxis,
        local_orientation: bool,
    ) -> Option<[f32; 3]> {
        self.scene.axis_world_direction(axis, local_orientation)
    }

    pub fn axis_drag_amount(
        &self,
        axis: EditorAxis,
        local_orientation: bool,
        delta_x: f32,
        delta_y: f32,
    ) -> Option<f32> {
        self.scene
            .axis_drag_amount(axis, local_orientation, delta_x, delta_y)
    }

    pub fn projected_axis_drag_amount(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        delta_x: f32,
        delta_y: f32,
    ) -> Option<f32> {
        self.scene
            .projected_axis_drag_amount(origin, direction, delta_x, delta_y)
    }

    pub fn rotation_drag_degrees(
        &self,
        axis: EditorAxis,
        local_orientation: bool,
        delta_x: f32,
        delta_y: f32,
    ) -> Option<f32> {
        self.scene
            .rotation_drag_degrees(axis, local_orientation, delta_x, delta_y)
    }

    pub fn projected_rotation_drag_degrees(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        delta_x: f32,
        delta_y: f32,
    ) -> Option<f32> {
        self.scene
            .projected_rotation_drag_degrees(origin, direction, delta_x, delta_y)
    }

    pub fn pick(&self, x: f32, y: f32) -> Option<InstanceId> {
        self.scene.pick(x, y)
    }

    pub fn render(&mut self) -> Result<EditorFrame> {
        Ok(self.render_frame(PICTURES_WAIT)?.0)
    }

    pub fn render_loaded(&mut self) -> Result<(EditorFrame, bool)> {
        let frame = self
            .render_frame(asterune_platform::time::Duration::ZERO)?
            .0;
        let pending = self.scene.sync_pictures(&self.gfx)
            || self.scene.sync_sky(&mut self.gfx)
            || self.scene.sync_fog_textures(&mut self.gfx)
            || self.scene.terrain_meshing()
            || self.scene.sync_light_textures(&self.gfx);
        Ok((frame, pending))
    }

    pub fn warm_particles(&mut self, seconds: f32) -> Result<()> {
        let mut left = seconds;
        while left > 0.0 {
            if !self.render_frame(PICTURES_WAIT)?.1 {
                break;
            }
            left -= RENDER_STEP;
        }
        Ok(())
    }

    /// The place as a player sees it standing still: frames until nothing is
    /// loading and the picture has stopped changing (the eye's exposure,
    /// light gathered over frames, reflections, anti-aliasing) or changes no
    /// less than it did, as clouds and water always will; `limit` at most.
    pub fn render_settled(
        &mut self,
        limit: asterune_platform::time::Duration,
    ) -> Result<EditorFrame> {
        let started = asterune_platform::time::Instant::now();
        let mut before = self.render()?;
        let mut least = f32::INFINITY;
        let mut steady = 0;
        loop {
            let mut pending = false;
            for _ in 1..SETTLE_FRAMES {
                pending |= self.render_loaded()?.1;
            }
            let (now, loading) = self.render_loaded()?;
            let change = change_between(&before, &now);
            if pending || loading {
                (least, steady) = (f32::INFINITY, 0);
            } else if change < SETTLED_CHANGE {
                return Ok(now);
            } else if change < least * 0.9 {
                (least, steady) = (change, 0);
            } else {
                steady += 1;
            }
            if steady == STEADY_PICTURES || started.elapsed() >= limit {
                return Ok(now);
            }
            before = now;
        }
    }

    fn render_frame(
        &mut self,
        wait: asterune_platform::time::Duration,
    ) -> Result<(EditorFrame, bool)> {
        let deadline = asterune_platform::time::Instant::now() + wait;
        loop {
            let pictures = self.scene.sync_pictures(&self.gfx);
            let sky =
                self.scene.sync_sky(&mut self.gfx) | self.scene.sync_fog_textures(&mut self.gfx);
            let terrain = self.scene.sync_terrain(&self.gfx, 0.0) || self.scene.terrain_meshing();
            let lights = self.scene.sync_light_textures(&self.gfx);
            if !(pictures || sky || terrain || lights)
                || asterune_platform::time::Instant::now() >= deadline
            {
                break;
            }
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(2));
        }
        self.scene.sync_entities(&mut self.gfx);
        let (eye, view_projection) = self.scene.prepare(&self.gfx);
        #[cfg(feature = "particles")]
        let animating = self.scene.sync_particles(
            &mut self.gfx,
            &mut self.particles,
            RENDER_STEP,
            eye,
            view_projection,
        );
        #[cfg(not(feature = "particles"))]
        let animating = false;
        let post = self
            .scene
            .prepare_effects(&mut self.gfx, eye, view_projection);
        self.gfx
            .prepare_world_surfaces(self.scene.world_surfaces())?;
        let (width, height) = self.scene.size();
        let rgba = self
            .gfx
            .render_with_terrain(
                self.scene.meshes(),
                None,
                self.scene.terrain(),
                &self.particles,
                &GuiRenderData::default(),
                eye,
                view_projection,
                post,
                None,
            )?
            .context("offscreen renderer did not return a frame")?;
        Ok((
            EditorFrame {
                width,
                height,
                rgba,
            },
            animating,
        ))
    }
}

#[cfg(test)]
mod tests {
    use asterune_game_core::World;
    use asterune_game_core::datamodel::RuntimeContext;
    use glam::Vec3;

    use super::*;

    #[test]
    fn editor_hdr_sky_loads_and_failed_replacement_falls_back() {
        use asterune_game_core::datamodel::DataModel;
        use asterune_game_core::instance::object::BuiltinComponent;
        use asterune_game_core::instance::{Environment, EnvironmentComponent, SkyComponent};
        let path = asterune_testkit::scratch_path("editor-sky.hdr");
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::Rgb32FImage::from_pixel(16, 8, image::Rgb([0.1, 1.0, 0.1]))
            .write_to(&mut bytes, image::ImageFormat::Hdr)
            .unwrap();
        asterune_platform::fs::write(&path, bytes.into_inner()).unwrap();
        let mut model = DataModel::new(RuntimeContext::Studio);
        let world = model.find_service("World").unwrap();
        let lighting = model.instances.allocate(
            asterune_game_core::instance::ClassId::Environment,
            "Environment",
            asterune_game_core::instance::InstanceComponent::Environment(Default::default()),
        );
        model.instances.set_parent(lighting, Some(world)).unwrap();
        let with_hdr = |hdr: String| {
            BuiltinComponent::Environment(Box::new(EnvironmentComponent::new(Environment::Sky(
                SkyComponent {
                    skybox_hdr: hdr,
                    ..Default::default()
                },
            ))))
        };
        model
            .instances
            .add_builtin(lighting, with_hdr(path.to_string_lossy().into_owned()))
            .unwrap();
        let mut viewport = EditorViewport::new(64, 64).expect("GPU");
        viewport
            .set_astx(&asterune_game_core::serialize::save_astx(&model.instances).unwrap())
            .unwrap();
        let sky = viewport.render().unwrap();
        assert!(viewport.scene.sky_loaded());
        assert!(
            sky.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| u16::from(p[1]) > u16::from(p[0]) + 40)
        );
        model.instances.replace_builtin(
            lighting,
            with_hdr(
                path.with_extension("missing")
                    .to_string_lossy()
                    .into_owned(),
            ),
        );
        viewport
            .set_astx(&asterune_game_core::serialize::save_astx(&model.instances).unwrap())
            .unwrap();
        viewport.render().unwrap();
        assert!(!viewport.scene.sky_loaded());
        asterune_platform::fs::remove_file(path).unwrap();
    }

    #[cfg(feature = "foliage")]
    #[test]
    fn far_foliage_draws_as_impostors() {
        use asterune_game_core::instance::{
            ClassId, FoliageComponent, FoliagePlacement, FoliageType, InstanceComponent,
        };
        let picture = |impostor_distance: f32| -> Option<(EditorFrame, usize)> {
            let instances =
                asterune_game_core::datamodel::DataModel::new(RuntimeContext::Studio).instances;
            let mut world = World::from_instance_arena(RuntimeContext::Studio, instances).unwrap();
            let mut tree = FoliageType::tree("Oak", 12.0);
            tree.impostor_distance = impostor_distance;
            tree.scale_min = 1.0;
            tree.scale_max = 1.0;
            let mut foliage = FoliageComponent {
                types: vec![tree],
                ..Default::default()
            };
            foliage.add((0..400).map(|i| FoliagePlacement {
                kind: 0,
                position: Vec3::new(
                    -150.0 + (i % 40) as f32 * 7.5,
                    0.0,
                    -150.0 - (i / 40) as f32 * 10.0,
                ),
                rotation: glam::Quat::from_rotation_y(i as f32 * 0.7),
                scale: 0,
            }));
            let root = world.world_root_id();
            let arena = world.instances_mut();
            let id = arena.allocate(
                ClassId::Foliage,
                "Forest",
                InstanceComponent::Foliage(Box::new(foliage)),
            );
            arena.set_parent(id, Some(root)).unwrap();
            let astx = asterune_game_core::serialize::save_astx(world.instances()).unwrap();
            let Ok(mut viewport) = EditorViewport::new(320, 180) else {
                return None;
            };
            viewport.set_grid_visible(false);
            viewport.set_astx(&astx).unwrap();
            viewport.look_at(Vec3::new(0.0, 6.0, 0.0), Vec3::new(0.0, 6.0, -100.0));
            viewport.settle_camera();
            let frame = viewport.render().unwrap();
            let _ = viewport
                .gfx
                .device
                .poll(wgpu::PollType::wait_indefinitely());
            let errors = viewport.gfx.gpu_error_count();
            Some((frame, errors))
        };
        let Some((cards, errors)) = picture(60.0) else {
            eprintln!("skipping the impostor picture: no compatible GPU adapter");
            return;
        };
        assert_eq!(errors, 0, "GPU validation errors drawing cards");
        let (parts, _) = picture(0.0).unwrap();
        let leafy = |frame: &EditorFrame| {
            frame
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[1] > p[2] && p[1] >= p[0])
                .count()
        };
        if let Some(dir) = asterune_env::IMPOSTOR_PICTURES.path() {
            for (name, frame) in [("cards", &cards), ("parts", &parts)] {
                let path = std::path::Path::new(&dir).join(format!("{name}.png"));
                image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba.clone())
                    .unwrap()
                    .save(path)
                    .unwrap();
            }
        }
        let differing = cards
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(parts.rgba.as_chunks::<4>().0)
            .filter(|(a, b)| (0..3).map(|i| a[i].abs_diff(b[i]) as u32).sum::<u32>() > 30)
            .count();
        assert!(
            differing > 100,
            "the far trees are drawn as cards: {differing} pixels differ"
        );
        let (with_cards, with_parts) = (leafy(&cards), leafy(&parts));
        assert!(
            with_parts > 500,
            "the trees as parts cover the view: {with_parts}"
        );
        assert!(
            with_cards * 10 >= with_parts * 7 && with_cards * 10 <= with_parts * 13,
            "the cards cover about what the parts do: {with_cards} against {with_parts}"
        );
    }

    #[test]
    #[ignore]
    fn forest_capture() {
        let Some(dir) = asterune_env::CAPTURE.path() else {
            eprintln!("set ASTERUNE_CAPTURE=<dir> to write the forest capture");
            return;
        };
        let place = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../engine/dev/places/foliage/forest.astx"
        );
        let Ok(bytes) = asterune_platform::fs::read(place) else {
            eprintln!("build the forest first (build_foliage_forest)");
            return;
        };
        let mut viewport = EditorViewport::new(1280, 720).expect("GPU");
        viewport.set_grid_visible(false);
        viewport.set_astx(&bytes).unwrap();
        for (name, eye, focus) in [
            (
                "forest-wide",
                Vec3::new(0.0, 60.0, 300.0),
                Vec3::new(0.0, 0.0, -300.0),
            ),
            (
                "forest-low",
                Vec3::new(0.0, 25.0, 0.0),
                Vec3::new(0.0, 15.0, -400.0),
            ),
        ] {
            viewport.look_at(eye, focus);
            viewport.settle_camera();
            let frame = viewport.render().unwrap();
            image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba)
                .unwrap()
                .save(std::path::Path::new(&dir).join(format!("{name}.png")))
                .unwrap();
        }
        assert_eq!(viewport.gfx.gpu_error_count(), 0);
    }

    #[test]
    fn offscreen_view_renders_selected_part() {
        let instances =
            asterune_game_core::datamodel::DataModel::new(RuntimeContext::Studio).instances;
        let mut world = World::from_instance_arena(RuntimeContext::Studio, instances).unwrap();
        let part = world.spawn(asterune_game_core::world_api::Object::block());
        assert!(world.set_instance_parent(part, Some(world.world_root_id())));
        let authored_rotation = glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        {
            let mut at = world.world_pose(part).unwrap();
            at.rotation = authored_rotation;
            world.set_object_world_frame(part, "Transform", at).unwrap();
        }
        let astx = asterune_game_core::serialize::save_astx(world.instances()).unwrap();

        let Ok(mut viewport) = EditorViewport::new(320, 180) else {
            eprintln!("skipping edit viewport integration: no compatible GPU adapter");
            return;
        };
        viewport.set_astx(&astx).unwrap();
        viewport.set_selected([part]);
        let [x, y] = viewport.selected_screen_position().unwrap();
        assert!((x - 160.0).abs() < 1.0);
        assert!((y - 90.0).abs() < 1.0);
        assert!(
            viewport
                .axis_drag_amount(EditorAxis::X, false, 10.0, 0.0)
                .is_some()
        );
        assert!(
            viewport
                .selected_axis_handle(EditorAxis::Y, true, 42.0)
                .is_some()
        );
        let local_x = Vec3::from_array(viewport.axis_world_direction(EditorAxis::X, true).unwrap());
        assert!(local_x.dot(authored_rotation * Vec3::X) > 0.9999);
        assert!(
            viewport
                .rotation_drag_degrees(EditorAxis::Y, true, 10.0, 0.0)
                .is_some()
        );
        let frame = viewport.render().unwrap();
        assert_eq!(frame.rgba.len(), 320 * 180 * 4);
    }

    #[test]
    fn settled_frame_reaches_final_brightness() {
        let instances = asterune_game_core::project::new_place_arena(RuntimeContext::Studio);
        let mut world = World::from_instance_arena(RuntimeContext::Studio, instances).unwrap();
        let floor = asterune_game_core::world_api::Object::block().size(Vec3::new(40.0, 1.0, 40.0));
        let floor = world.spawn(floor);
        assert!(world.set_instance_parent(floor, Some(world.world_root_id())));
        let astx = asterune_game_core::serialize::save_astx(world.instances()).unwrap();
        let Ok(mut viewport) = EditorViewport::new(320, 180) else {
            eprintln!("skipping settled picture: no compatible GPU adapter");
            return;
        };
        viewport.set_astx(&astx).unwrap();
        viewport.set_grid_visible(false);
        viewport.look_at(Vec3::new(0.0, 6.0, 12.0), Vec3::ZERO);
        let mean = |frame: &EditorFrame| {
            let sum: u64 = frame.rgba.iter().map(|code| u64::from(*code)).sum();
            sum as f32 / frame.rgba.len() as f32
        };
        let first = mean(&viewport.render().unwrap());
        let limit = asterune_platform::time::Duration::from_secs(20);
        let settled = mean(&viewport.render_settled(limit).unwrap());
        for _ in 0..240 {
            viewport.render().unwrap();
        }
        let at_last = mean(&viewport.render().unwrap());
        assert!((first - at_last).abs() > 8.0, "{first}, then {at_last}");
        assert!((settled - at_last).abs() < 2.0, "{settled}, then {at_last}");
    }

    #[test]
    fn editor_renders_spawned_entities() {
        use asterune_game_core::instance::object::EntitySpawner;
        let astx = |enabled: bool| {
            let instances =
                asterune_game_core::datamodel::DataModel::new(RuntimeContext::Studio).instances;
            let mut world = World::from_instance_arena(RuntimeContext::Studio, instances).unwrap();
            world.spawn(
                asterune_game_core::world_api::Object::empty()
                    .size(Vec3::splat(30.0))
                    .with(EntitySpawner {
                        enabled,
                        count: 4000,
                        color: [1.0, 0.0, 0.0],
                        entity_size: Vec3::splat(1.0),
                        ..Default::default()
                    }),
            );
            asterune_game_core::serialize::save_astx(world.instances()).unwrap()
        };
        let Ok(mut viewport) = EditorViewport::new(160, 90) else {
            eprintln!("skipping edit viewport integration: no compatible GPU adapter");
            return;
        };
        let red = |frame: &EditorFrame| {
            frame
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| {
                    p[0] > 120 && p[0] > p[1].saturating_mul(2) && p[0] > p[2].saturating_mul(2)
                })
                .count()
        };
        viewport.set_astx(&astx(true)).unwrap();
        viewport
            .scene
            .look_at(Vec3::new(0.0, 10.0, 60.0), Vec3::ZERO);
        let drawn = red(&viewport.render().unwrap());
        eprintln!("edit view entity pixels: {drawn}");
        assert!(
            drawn > 160 * 90 / 10,
            "the spawner's cubes cover the view: {drawn} red pixels"
        );
        viewport.set_astx(&astx(false)).unwrap();
        viewport
            .scene
            .look_at(Vec3::new(0.0, 10.0, 60.0), Vec3::ZERO);
        let gone = red(&viewport.render().unwrap());
        assert!(
            gone < drawn / 20,
            "a disabled spawner draws nothing: {gone} red pixels"
        );
    }

    #[test]
    fn subtracted_part_shaded_evenly() {
        use asterune_game_core::instance::BooleanOp;

        let instances =
            asterune_game_core::datamodel::DataModel::new(RuntimeContext::Studio).instances;
        let mut world = World::from_instance_arena(RuntimeContext::Studio, instances).unwrap();
        let subject = world.spawn(asterune_game_core::world_api::Object::block());
        world.set_instance_parent(subject, Some(world.world_root_id()));
        {
            {
                let pose = asterune_game_core::instance::object::Pose::new(
                    Vec3::new(0.0, 1.5, 0.0),
                    world.world_pose(subject).unwrap().rotation,
                );
                world.instances_mut().set_world_frame(subject, pose);
            }
            world
                .object_mut(subject)
                .unwrap()
                .geometry
                .as_mut()
                .unwrap()
                .size = Vec3::new(8.0, 3.0, 4.0);
            world.object_mut(subject).unwrap().body = None;
        }
        let cutter = world.spawn(asterune_game_core::world_api::Object::block());
        world.set_instance_parent(cutter, Some(world.world_root_id()));
        {
            {
                let pose = asterune_game_core::instance::object::Pose::new(
                    Vec3::new(2.0, 1.0, 1.0),
                    world.world_pose(cutter).unwrap().rotation,
                );
                world.instances_mut().set_world_frame(cutter, pose);
            }
            world
                .object_mut(cutter)
                .unwrap()
                .geometry
                .as_mut()
                .unwrap()
                .size = Vec3::new(3.0, 2.0, 2.0);
        }
        let result = world
            .combine_objects(subject, BooleanOp::Difference, &[cutter])
            .expect("the cut");
        let astx = asterune_game_core::serialize::save_astx(world.instances()).unwrap();

        let Ok(mut viewport) = EditorViewport::new(320, 180) else {
            eprintln!("skipping subtracted-part shading: no compatible GPU adapter");
            return;
        };
        viewport.set_astx(&astx).unwrap();
        viewport.set_selected([result]);
        viewport.frame_selected();
        viewport.set_view_preset(EditorViewPreset::Top);
        for _ in 0..200 {
            if !viewport.scene.advance(0.1) {
                break;
            }
        }
        viewport.set_selected([]);
        let frame = viewport.render().unwrap();
        if let Some(path) = asterune_env::SHADING_PNG.string() {
            image::save_buffer(&path, &frame.rgba, 320, 180, image::ColorType::Rgba8).unwrap();
        }

        let luminance = |pixel: &[u8]| {
            0.2126 * f32::from(pixel[0])
                + 0.7152 * f32::from(pixel[1])
                + 0.0722 * f32::from(pixel[2])
        };
        let mut samples: Vec<f32> = Vec::new();
        for y in 72..108 {
            for x in 128..192 {
                let offset = (y * 320 + x) * 4;
                samples.push(luminance(&frame.rgba[offset..offset + 4]));
            }
        }
        samples.sort_by(|first, second| first.partial_cmp(second).unwrap());
        let low = samples[samples.len() / 20];
        let high = samples[samples.len() - samples.len() / 200 - 1];
        assert!(
            high <= low * 1.12,
            "one face came out in two shades: {low} to {high} — the outline pass is \
             darkening everything but the cell where the UV lands inside the unit square"
        );
    }

    #[test]
    fn huge_block_editor_geometry_stable() {
        let instances =
            asterune_game_core::datamodel::DataModel::new(RuntimeContext::Studio).instances;
        let mut world = World::from_instance_arena(RuntimeContext::Studio, instances).unwrap();
        let floor = world.spawn(asterune_game_core::world_api::Object::block());
        assert!(world.set_instance_parent(floor, Some(world.world_root_id())));
        {
            let pose = asterune_game_core::instance::object::Pose::new(
                Vec3::new(-104.457_47, -70.025_01, -40.318_882),
                world.world_pose(floor).unwrap().rotation,
            );
            world.instances_mut().set_world_frame(floor, pose);
        }
        world
            .object_mut(floor)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .size = Vec3::new(24_000.0, 158.25, 24_000.0);
        world.object_mut(floor).unwrap().body = None;

        let subject = world.spawn(asterune_game_core::world_api::Object::block());
        assert!(world.set_instance_parent(subject, Some(world.world_root_id())));
        {
            let mut at = world.world_pose(subject).unwrap();
            at.position = Vec3::new(0.0, 12.0, 0.0);
            world
                .set_object_world_frame(subject, "Transform", at)
                .unwrap();
        }
        let astx = asterune_game_core::serialize::save_astx(world.instances()).unwrap();

        let Ok(mut viewport) = EditorViewport::new(320, 180) else {
            eprintln!("skipping large-block viewport integration: no compatible GPU adapter");
            return;
        };
        viewport.set_astx(&astx).unwrap();
        assert!(
            viewport
                .scene
                .meshes()
                .any(|mesh| mesh.geometry.vertex_count > 24),
            "the 24k floor was left as one six-quad cube"
        );
        viewport.set_selected([subject]);
        assert!(viewport.frame_selected());
        let frame = viewport.render().unwrap();
        assert_eq!(frame.rgba.len(), 320 * 180 * 4);
        assert!(
            frame
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] != 0)
        );
    }

    #[cfg(feature = "astra")]
    #[test]
    fn classic_lamps_light_editor_view() {
        let world = asterune_game_core::WorldRef::new(World::new());
        let host = crate::ScriptHost::new(world.clone(), "classic-lamp").unwrap();
        host.run(
            r#"
            local lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
            lighting.ClockTime = 0
            lighting.Ambient = Color.new(0, 0, 0)
            lighting.OutdoorAmbient = Color.new(0, 0, 0)
            lighting.Brightness = 0
            local floor = Object.block()
            floor:RemoveComponent(RigidBody)
            floor:GetComponent(Geometry).Size = Vector3.new(80, 1, 40)
            floor.Position = Vector3.new(0, 0, 0)
            floor:GetComponent(Renderable).Color = Color.new(1, 1, 1)
            floor.Parent = world
            local lamp = Object.block()
            lamp:RemoveComponent(RigidBody)
            lamp:GetComponent(Renderable).Transparency = 1
            lamp:GetComponent(Collider).Sensor = true
            lamp:GetComponent(Geometry).Size = Vector3.new(1, 1, 1)
            lamp.Position = Vector3.new(-20, 4, 0)
            lamp.Parent = world
            local light = Instance.new("PointLight")
            light.Range = 14
            light.Brightness = 6
            light.Parent = lamp
            "#,
            "classic-lamp",
        )
        .unwrap();
        assert!(
            world.borrow().drawables().count() >= 2,
            "the script built the scene"
        );
        assert!(!world.borrow().lighting.is_realistic(), "the classic look");
        let astx = asterune_game_core::serialize::save_astx(world.borrow().instances()).unwrap();
        let Ok(mut viewport) = EditorViewport::new(320, 160) else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        viewport.set_grid_visible(false);
        viewport.set_astx(&astx).unwrap();
        viewport.look_at(Vec3::new(0.0, 60.0, 0.01), Vec3::ZERO);
        viewport.settle_camera();
        let mut frame = viewport.render().unwrap();
        for _ in 0..30 {
            frame = viewport.render().unwrap();
        }
        let luminance = |x: u32, y: u32| -> f32 {
            let mut sum = 0.0;
            for dy in 0..5 {
                for dx in 0..5 {
                    let at = (((y + dy) * frame.width + x + dx) * 4) as usize;
                    sum += f32::from(frame.rgba[at])
                        + f32::from(frame.rgba[at + 1])
                        + f32::from(frame.rgba[at + 2]);
                }
            }
            sum / 25.0
        };
        let (width, height) = (frame.width, frame.height);
        let lit = luminance(width / 2 - width / 6 - 2, height / 2 - 2);
        let dark = luminance(width / 2 + width / 6 - 2, height / 2 - 2);
        if let Some(dir) = asterune_env::CAPTURE.os() {
            image::RgbaImage::from_raw(width, height, frame.rgba.clone())
                .unwrap()
                .save(std::path::Path::new(&dir).join("classic-lamp-editor.png"))
                .unwrap();
        }
        assert!(
            lit > dark + 30.0,
            "under the lamp {lit}, far from it {dark}"
        );
        assert_eq!(viewport.gfx.gpu_error_count(), 0);
    }
    #[cfg(all(feature = "astra", feature = "particles"))]
    #[test]
    fn emitters_run_in_editor_view() {
        let render = |enabled: bool| -> Option<(EditorFrame, EditorFrame)> {
            let world = asterune_game_core::WorldRef::new(World::new());
            let host = crate::ScriptHost::new(world.clone(), "editor-fire").unwrap();
            host.run(
                &format!(
                    r#"
                    local lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
                    lighting.ClockTime = 0
                    lighting.Brightness = 0
                    lighting.Ambient = Color.new(0, 0, 0)
                    lighting.OutdoorAmbient = Color.new(0, 0, 0)
                    local base = Object.block()
                    base:RemoveComponent(RigidBody)
                    base:GetComponent(Geometry).Size = Vector3.new(4, 1, 4)
                    base:GetComponent(Renderable).Color = Color.new(0.1, 0.1, 0.1)
                    base.Parent = world
                    local emitter = Instance.new("ParticleEmitter")
                    emitter.Rate = 80
                    emitter.Speed = 5
                    emitter.Lifetime = 1.5
                    emitter.Size = 1.5
                    emitter.LightEmission = 1
                    emitter.Color = Color.new(1, 0.6, 0.2)
                    emitter.EmissionDirection = Enum.NormalId.Top
                    emitter.Enabled = {enabled}
                    emitter.Parent = base
                    "#
                ),
                "editor-fire",
            )
            .unwrap();
            let errors: Vec<String> = host
                .drain_logs()
                .into_iter()
                .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
                .map(|log| log.message)
                .collect();
            assert!(errors.is_empty(), "the scene script failed: {errors:?}");
            let astx =
                asterune_game_core::serialize::save_astx(world.borrow().instances()).unwrap();
            let Ok(mut viewport) = EditorViewport::new(240, 240) else {
                return None;
            };
            viewport.set_grid_visible(false);
            viewport.set_astx(&astx).unwrap();
            viewport.look_at(Vec3::new(0.0, 4.0, 18.0), Vec3::new(0.0, 4.0, 0.0));
            viewport.settle_camera();
            viewport.warm_particles(1.5).unwrap();
            let first = viewport.render().unwrap();
            for _ in 0..6 {
                viewport.render().unwrap();
            }
            let later = viewport.render().unwrap();
            assert_eq!(viewport.gfx.gpu_error_count(), 0);
            Some((first, later))
        };
        let Some((burning, burning_later)) = render(true) else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        let (out, _) = render(false).unwrap();
        let brightness = |frame: &EditorFrame| -> f64 {
            let rows = frame.height / 2;
            frame.rgba[..(rows * frame.width * 4) as usize]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| f64::from(pixel[0]) + f64::from(pixel[1]))
                .sum::<f64>()
                / f64::from(rows * frame.width)
        };
        let changed = |a: &EditorFrame, b: &EditorFrame| -> usize {
            a.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .zip(b.rgba.as_chunks::<4>().0)
                .filter(|(a, b)| a.iter().zip(b.iter()).any(|(a, b)| a.abs_diff(*b) > 24))
                .count()
        };
        if let Some(dir) = asterune_env::CAPTURE.os() {
            for (name, frame) in [
                ("editor-particles.png", &burning),
                ("editor-particles-off.png", &out),
            ] {
                image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba.clone())
                    .unwrap()
                    .save(std::path::Path::new(&dir).join(name))
                    .unwrap();
            }
        }
        let (lit, dark) = (brightness(&burning), brightness(&out));
        assert!(
            lit > dark + 4.0,
            "over the emitter {lit}, over the emitter turned off {dark}"
        );
        let moving = changed(&burning, &burning_later);
        assert!(
            moving > 50,
            "the particles move between frames ({moving} pixels changed)"
        );
    }
    #[cfg(feature = "astra")]
    #[test]
    fn light_cookies_show_in_editor_view() {
        let render = |texture: &str| -> Option<EditorFrame> {
            let world = asterune_game_core::WorldRef::new(World::new());
            let host = crate::ScriptHost::new(world.clone(), "editor-cookie").unwrap();
            host.run(
                &format!(
                    r#"
                    local lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
                    lighting.Style = Enum.LightingStyle.Realistic
                    lighting.ClockTime = 0
                    lighting.Brightness = 0
                    lighting.Ambient = Color.new(0, 0, 0)
                    lighting.OutdoorAmbient = Color.new(0, 0, 0)
                    local floor = Object.block()
                    floor:RemoveComponent(RigidBody)
                    floor:GetComponent(Geometry).Size = Vector3.new(40, 1, 40)
                    floor:GetComponent(Renderable).Color = Color.new(1, 1, 1)
                    floor.Parent = world
                    local lamp = Object.block()
                    lamp:RemoveComponent(RigidBody)
                    lamp:GetComponent(Renderable).Transparency = 1
                    lamp:GetComponent(Geometry).Size = Vector3.new(1, 1, 1)
                    lamp.Transform = Transform.new(0, 10, 0) * Transform.Angles(-math.pi / 2, 0, 0)
                    lamp.Parent = world
                    local light = Instance.new("SpotLight")
                    light.Range = 30
                    light.Angle = 90
                    light.Brightness = 8
                    light.Face = Enum.NormalId.Front
                    light.Texture = "{texture}"
                    light.Parent = lamp
                    "#
                ),
                "editor-cookie",
            )
            .unwrap();
            let errors: Vec<String> = host
                .drain_logs()
                .into_iter()
                .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
                .map(|log| log.message)
                .collect();
            assert!(errors.is_empty(), "the scene script failed: {errors:?}");
            let astx =
                asterune_game_core::serialize::save_astx(world.borrow().instances()).unwrap();
            let Ok(mut viewport) = EditorViewport::new(200, 200) else {
                return None;
            };
            viewport.set_grid_visible(false);
            viewport.set_astx(&astx).unwrap();
            viewport.look_at(Vec3::new(0.0, 30.0, 0.01), Vec3::ZERO);
            viewport.settle_camera();
            let mut frame = viewport.render().unwrap();
            for _ in 0..8 {
                frame = viewport.render().unwrap();
            }
            assert_eq!(viewport.gfx.gpu_error_count(), 0);
            Some(frame)
        };
        let Some(bare) = render("") else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        let striped = render("astasset://cookies/blinds").unwrap();
        if let Some(dir) = asterune_env::CAPTURE.os() {
            for (name, frame) in [
                ("editor-light-bare.png", &bare),
                ("editor-light-cookie.png", &striped),
            ] {
                image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba.clone())
                    .unwrap()
                    .save(std::path::Path::new(&dir).join(name))
                    .unwrap();
            }
        }
        let lit = |frame: &EditorFrame| -> f64 {
            frame
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| f64::from(pixel[0]) + f64::from(pixel[1]) + f64::from(pixel[2]))
                .sum::<f64>()
        };
        assert!(lit(&bare) > 0.0, "the bare light lights the floor");
        let changed = bare
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(striped.rgba.as_chunks::<4>().0)
            .filter(|(a, b)| a.iter().zip(b.iter()).any(|(a, b)| a.abs_diff(*b) > 24))
            .count();
        assert!(
            changed > 400,
            "the cookie changes the light on the floor ({changed} pixels)"
        );
    }
}
