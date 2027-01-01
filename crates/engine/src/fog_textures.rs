use std::collections::HashMap;

use asterune_game_core::world::World;

use crate::app::asset_loader::{AssetKind, AssetLoader, Decoded, Fetch};
use crate::render::{self, Gfx};

#[derive(Default)]
pub(crate) struct FogDensityTextures {
    uploaded: HashMap<u32, String>,
    named: Vec<String>,
}

impl FogDensityTextures {
    pub(crate) fn sync(&mut self, world: &World, gfx: &mut Gfx, loader: &mut AssetLoader) -> bool {
        let named = render::fog_density_sources(world);
        if named.is_empty() && self.uploaded.is_empty() {
            self.named.clear();
            return false;
        }
        if named != self.named {
            let keys: Vec<u32> = named
                .iter()
                .map(|source| render::density_texture_key(source))
                .collect();
            let gone: Vec<u32> = self
                .uploaded
                .keys()
                .copied()
                .filter(|key| !keys.contains(key))
                .collect();
            if !gone.is_empty() {
                gfx.forget_fog_density_textures(&gone);
                self.uploaded.retain(|key, _| !gone.contains(key));
            }
            self.named = named;
        }
        let mut waiting = false;
        for source in &self.named {
            let key = render::density_texture_key(source);
            if loader.changed(source)
                && let Some(held) = self.uploaded.get_mut(&key)
            {
                held.clear();
            }
            if self.uploaded.get(&key).is_some_and(|held| held == source) {
                continue;
            }
            match loader.request(AssetKind::FogDensity, source) {
                Fetch::Ready(Decoded::Volume(volume)) => {
                    gfx.set_fog_density_texture(key, volume);
                    self.uploaded.insert(key, source.clone());
                }
                Fetch::Pending => waiting = true,
                Fetch::Ready(_) | Fetch::Failed => {}
            }
        }
        waiting
    }

    pub(crate) fn forget(&mut self) {
        self.uploaded.clear();
        self.named.clear();
    }
}
