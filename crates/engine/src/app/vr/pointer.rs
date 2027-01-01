//! A drag belongs to the hand that pressed it; focus or mode changes must always release that capture.

pub(super) struct Pointer {
    hand: usize,
    was_down: [bool; 2],
    pressed_hand: Option<usize>,
}

impl Default for Pointer {
    fn default() -> Self {
        Self {
            hand: 1,
            was_down: [false; 2],
            pressed_hand: None,
        }
    }
}

pub(super) struct Change {
    pub hand: usize,
    pub press: bool,
    pub release: bool,
    pub cancel_capture: bool,
}

impl Pointer {
    pub fn update(
        &mut self,
        down: [bool; 2],
        on_gui: [bool; 2],
        dominant: usize,
        dual: bool,
        enabled: bool,
    ) -> Change {
        let old = self.pressed_hand;
        self.hand = if !dual {
            dominant
        } else if let Some(hand) = old.filter(|hand| down[*hand]) {
            hand
        } else {
            (0..2)
                .find(|hand| on_gui[*hand] && down[*hand] && !self.was_down[*hand])
                .or_else(|| on_gui[self.hand].then_some(self.hand))
                .or_else(|| on_gui[dominant].then_some(dominant))
                .or_else(|| (0..2).find(|hand| on_gui[*hand]))
                .unwrap_or(dominant)
        };
        let cancel_capture = old.is_some_and(|hand| hand != self.hand || !enabled);
        let release = old.is_some_and(|hand| cancel_capture || !down[hand]);
        if release {
            self.pressed_hand = None;
        }
        let press = enabled
            && self.pressed_hand.is_none()
            && on_gui[self.hand]
            && down[self.hand]
            && !self.was_down[self.hand];
        if press {
            self.pressed_hand = Some(self.hand);
        }
        self.was_down = down;
        Change {
            hand: self.hand,
            press,
            release,
            cancel_capture,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_hands_or_disabling_laser_releases_old_target() {
        let mut pointer = Pointer::default();
        assert!(
            pointer
                .update([false, true], [true; 2], 1, false, true)
                .press
        );
        let change = pointer.update([false, true], [true; 2], 0, false, true);
        assert!(change.release && change.cancel_capture && !change.press);
        assert!(
            !pointer
                .update([false; 2], [true; 2], 0, false, true)
                .release
        );
        assert!(
            pointer
                .update([true, false], [true; 2], 0, false, true)
                .press
        );
        let change = pointer.update([true, false], [false; 2], 0, false, false);
        assert!(change.release && change.cancel_capture);
    }

    #[test]
    fn drag_capture_ignores_second_hand_and_off_gui_press() {
        let mut pointer = Pointer::default();
        assert!(
            pointer
                .update([false, true], [true; 2], 1, true, true)
                .press
        );
        let change = pointer.update([true; 2], [true; 2], 1, true, true);
        assert_eq!(change.hand, 1);
        assert!(!change.press && !change.release);
        assert!(
            pointer
                .update([true, false], [false; 2], 1, true, true)
                .release
        );
        assert!(
            !pointer
                .update([true, false], [true, false], 1, true, true)
                .press
        );
        pointer.update([false; 2], [true, false], 1, true, true);
        let change = pointer.update([true, false], [true, false], 1, true, true);
        assert_eq!(change.hand, 0);
        assert!(change.press);
    }
}
