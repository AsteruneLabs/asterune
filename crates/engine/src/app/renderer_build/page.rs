use std::cell::{Cell, RefCell};

use anyhow::Result;

use crate::render::page_pipelines;
use crate::render::{FullRenderer, Gfx, ParticleBatcher};
use crate::settings::{self, ClientSettings};

const FRAMES_FIRST: u32 = 3;

pub(crate) struct Building {
    renderer: RefCell<Option<FullRenderer>>,
    built: RefCell<Option<Result<(Gfx, ParticleBatcher)>>>,
    frames: Cell<u32>,
    pipelines: Cell<u32>,
    settings: ClientSettings,
}

impl Building {
    pub(crate) fn start(
        renderer: FullRenderer,
        _wake: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        Ok(Self {
            renderer: RefCell::new(Some(renderer)),
            built: RefCell::new(None),
            frames: Cell::new(0),
            pipelines: Cell::new(0),
            settings: settings::current(),
        })
    }

    pub(crate) fn finished(&self) -> bool {
        self.frames.set(self.frames.get().saturating_add(1));
        if self.frames.get() <= FRAMES_FIRST {
            return false;
        }
        if let Some(renderer) = self.renderer.take() {
            let built = renderer.build().map(|gfx| {
                let particles = crate::app::particle_batcher(&gfx);
                (gfx, particles)
            });
            *self.built.borrow_mut() = Some(built);
            self.pipelines.set(page_pipelines::asked());
        }
        page_pipelines::ready(self.pipelines.get())
    }

    pub(crate) fn finish(self) -> Result<(Gfx, ParticleBatcher)> {
        let (mut gfx, particles) = self.built.take().expect("a finished build")?;
        let settings = settings::current();
        if settings.profile() != self.settings.profile()
            || settings.anti_aliasing() != self.settings.anti_aliasing()
        {
            gfx.apply_quality(settings.profile());
        }
        Ok((gfx, particles))
    }
}
