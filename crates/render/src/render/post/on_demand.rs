#![cfg_attr(not(feature = "render-full"), allow(dead_code))]

use std::cell::OnceCell;

pub(crate) struct OnDemand<T> {
    size: [u32; 2],
    made: OnceCell<T>,
}

impl<T> OnDemand<T> {
    pub(crate) fn new(width: u32, height: u32) -> Self {
        Self {
            size: [width, height],
            made: OnceCell::new(),
        }
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        *self = Self::new(width, height);
    }

    pub(crate) fn get_or_make(&self, make: impl FnOnce(u32, u32) -> T) -> &T {
        let [width, height] = self.size;
        self.made.get_or_init(|| make(width, height))
    }

    pub(crate) fn drawn(&self) -> &T {
        self.made.get().expect("read before it was drawn")
    }

    pub(crate) fn made(&self) -> Option<&T> {
        self.made.get()
    }
}

#[cfg(test)]
mod tests {
    use super::OnDemand;

    #[test]
    fn targets_allocate_once_per_size() {
        let mut targets = OnDemand::new(640, 360);
        assert!(targets.made().is_none());
        assert_eq!(targets.get_or_make(|w, h| (w, h)), &(640, 360));
        targets.get_or_make(|_, _| panic!("made twice"));

        targets.resize(1280, 720);
        assert!(targets.made().is_none());
        targets.get_or_make(|w, h| (w, h));
        assert_eq!(targets.drawn(), &(1280, 720));
    }
}
