use crate::instance::InstanceId;
use crate::world::World;

#[derive(Debug, Default)]
pub(crate) struct TimedDestroys {
    items: Vec<(InstanceId, f64)>,
}

impl World {
    pub fn destroy_after(&mut self, item: InstanceId, seconds: f64) {
        let at = self.clock()
            + if seconds.is_finite() {
                seconds.max(0.0)
            } else {
                0.0
            };
        self.timed_destroys.items.push((item, at));
    }

    pub fn has_timed_destroys(&self) -> bool {
        !self.timed_destroys.items.is_empty()
    }

    pub fn expire_timed_destroys(&mut self) -> Vec<InstanceId> {
        let now = self.clock();
        let mut expired = Vec::new();
        self.timed_destroys.items.retain(|(item, at)| {
            if *at <= now {
                expired.push(*item);
                false
            } else {
                true
            }
        });
        for item in &expired {
            let _ = self.instances_mut().destroy(*item);
        }
        expired
    }
}
