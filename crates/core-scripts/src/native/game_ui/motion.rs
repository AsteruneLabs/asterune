use asterune_game_core::astrux::{Cx, El, provide};
use asterune_game_core::world_api::WorldRead;

use super::tokens::motion::{ENTER, EXIT};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pace {
    pub dt: f32,
    pub still: bool,
}

impl Pace {
    pub fn new(read: &WorldRead<'_>, dt: f32) -> Self {
        Self {
            dt,
            still: read.client_settings()["reduceMotion"].as_bool() == Some(true),
        }
    }

    pub fn over(self, tree: El) -> El {
        provide(self, [tree])
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Glide {
    from: f32,
    to: f32,
    elapsed: f32,
    seconds: f32,
}

impl Glide {
    pub fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            ..Self::default()
        }
    }

    pub fn value(&self) -> f32 {
        if self.settled() {
            return self.to;
        }
        let left = 1.0 - self.elapsed / self.seconds;
        self.to + (self.from - self.to) * left.powi(5)
    }

    pub fn settled(&self) -> bool {
        self.elapsed >= self.seconds
    }

    pub fn toward(&mut self, to: f32, seconds: f32, pace: Pace) -> f32 {
        if to != self.to {
            *self = Self {
                from: self.value(),
                to,
                elapsed: 0.0,
                seconds,
            };
        }
        self.elapsed = if pace.still {
            self.seconds
        } else {
            (self.elapsed + pace.dt).min(self.seconds)
        };
        self.value()
    }
}

pub fn glide(cx: &mut Cx, to: f32, seconds: f32) -> f32 {
    let pace = cx.use_context::<Pace>().unwrap_or(Pace {
        dt: 0.0,
        still: true,
    });
    let held = cx.use_ref(|| Glide::at(to));
    cx.with_ref(held, |glide| glide.toward(to, seconds, pace))
}

pub fn enter(cx: &mut Cx, arriving: bool) -> f32 {
    let pace = cx.use_context::<Pace>().unwrap_or_default();
    let held = cx.use_ref(|| Glide::at(if arriving { 0.0 } else { 1.0 }));
    cx.with_ref(held, |glide| glide.toward(1.0, ENTER, pace))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Reveal(Glide);

impl Reveal {
    pub fn snapped(shown: bool) -> Self {
        Self(Glide::at(if shown { 1.0 } else { 0.0 }))
    }

    pub fn step(&mut self, shown: bool, pace: Pace) -> Option<f32> {
        let (to, seconds) = if shown { (1.0, ENTER) } else { (0.0, EXIT) };
        let seen = self.0.toward(to, seconds, pace);
        (shown || !self.0.settled()).then_some(seen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Pace = Pace {
        dt: 0.05,
        still: false,
    };

    #[test]
    fn reveal_remains_visible_until_exit_completes() {
        let mut reveal = Reveal::default();
        assert_eq!(reveal.step(false, FRAME), None);
        for _ in 0..10 {
            reveal.step(true, FRAME);
        }
        assert_eq!(reveal.step(true, FRAME), Some(1.0));
        let leaving = reveal.step(false, FRAME).expect("fading");
        assert!(leaving > 0.0 && leaving < 1.0, "{leaving}");
        for _ in 0..10 {
            reveal.step(false, FRAME);
        }
        assert_eq!(reveal.step(false, FRAME), None);
    }

    #[test]
    fn reduced_motion_lands_at_once() {
        let mut glide = Glide::at(0.0);
        let still = Pace {
            still: true,
            ..FRAME
        };
        assert_eq!(glide.toward(8.0, 1.0, still), 8.0);
    }
}
