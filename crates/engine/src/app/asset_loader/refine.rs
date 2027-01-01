use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::sync::Mutex;

use crate::render::compressed::{CompressedTexture, Effort};
use crate::render::mip_chain::{MipContent, fresh_chain};
use crate::render::{self, BlockCache};

type Picture = (String, MipContent);

const THREADS: usize = 2;

#[derive(Default)]
struct Waiting {
    pictures: Vec<Picture>,
    working: bool,
}

static WAITING: Mutex<Waiting> = Mutex::new(Waiting {
    pictures: Vec::new(),
    working: false,
});

pub(super) fn later(source: &str, content: MipContent) {
    let Ok(mut waiting) = WAITING.lock() else {
        return;
    };
    let picture = (source.to_owned(), content);
    if !waiting.pictures.contains(&picture) {
        waiting.pictures.push(picture);
    }
    if !waiting.working {
        waiting.working = asterune_platform::thread::Builder::new()
            .name("texture-refine".into())
            .spawn(work)
            .is_ok();
    }
}

fn work() {
    render::lower_priority();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(THREADS)
        .thread_name(|index| format!("texture-refine-{index}"))
        .start_handler(|_| render::lower_priority())
        .build();
    while let Some((source, content)) = next() {
        let refine = || refine(&source, content);
        let result = match &pool {
            Ok(pool) => pool.install(refine),
            Err(_) => refine(),
        };
        if let Err(error) = result {
            tracing::debug!("{source} was not compressed again: {error:#}");
        }
    }
}

fn next() -> Option<Picture> {
    let mut waiting = WAITING.lock().ok()?;
    let order = BuildHasherDefault::<DefaultHasher>::default();
    let process = asterune_platform::process_id();
    let first = (0..waiting.pictures.len())
        .min_by_key(|at| order.hash_one((process, &waiting.pictures[*at])));
    match first {
        Some(at) => Some(waiting.pictures.swap_remove(at)),
        None => {
            waiting.working = false;
            None
        }
    }
}

fn refine(source: &str, content: MipContent) -> anyhow::Result<()> {
    let bytes = super::sources::read_image(source)?;
    let Some(cache) = BlockCache::of(&bytes, content).filter(|cache| !cache.is_kept()) else {
        return Ok(());
    };
    let image = crate::project_assets::decode_image(&bytes)?.to_rgba8();
    drop(bytes);
    let levels = fresh_chain(std::sync::Arc::new(image), content);
    if let Some(texture) = CompressedTexture::encode(&levels, Effort::Fine) {
        cache.write(&texture);
    }
    Ok(())
}
