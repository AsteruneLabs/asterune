use std::collections::VecDeque;

use asterune_core_types::assets;

use crate::nodes::{Shading, Unmade};
use crate::picture::Picture;

const KEPT: usize = 16;

#[derive(Default)]
pub struct ShadingQueue {
    asked: VecDeque<Shading>,
    making: Option<u64>,
    made: VecDeque<(u64, Result<Picture, String>)>,
}

impl ShadingQueue {
    pub fn ask(&mut self, shading: Shading) -> Result<Picture, Unmade> {
        if let Some(at) = self.made.iter().position(|(key, _)| *key == shading.key)
            && let Some((_, made)) = self.made.remove(at)
        {
            return made.map_err(Unmade::Failed);
        }
        let known = self.making == Some(shading.key)
            || self.asked.iter().any(|asked| asked.key == shading.key);
        if !known {
            self.asked.push_back(shading);
        }
        Err(Unmade::Later)
    }

    pub fn start(&mut self) -> Option<Shading> {
        let next = self.asked.pop_front()?;
        self.making = Some(next.key);
        Some(next)
    }

    pub fn finish(&mut self, made: Result<Picture, String>) {
        if let Some(key) = self.making.take() {
            self.made.push_back((key, made));
            if self.made.len() > KEPT {
                self.made.pop_front();
            }
            assets::note_made();
        }
    }
}
