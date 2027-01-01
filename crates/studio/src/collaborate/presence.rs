use asterune_platform::time::{Duration, Instant};
use std::collections::BTreeMap;

use asterune_collaborate_protocol::presence::{Presence, PresenceField};

const EVERY: Duration = Duration::from_millis(50);
const GIZMO_EVERY: Duration = Duration::from_millis(33);
const GIZMO: u8 = 6;

#[derive(Default)]
pub(crate) struct Outbound {
    wanted: Presence,
    sent: Presence,
    last: Option<Instant>,
}

impl Outbound {
    pub(crate) fn want(&mut self, fields: &[PresenceField]) {
        self.wanted.merge(fields);
    }

    pub(crate) fn due(&mut self, now: Instant) -> Vec<PresenceField> {
        let changed: Vec<PresenceField> = self
            .wanted
            .fields
            .iter()
            .filter(|field| self.sent.get(field.slot()) != Some(*field))
            .cloned()
            .collect();
        if changed.is_empty() {
            return changed;
        }
        let only_gizmo = changed.iter().all(|field| field.slot() == GIZMO);
        let wait = if only_gizmo { GIZMO_EVERY } else { EVERY };
        if self
            .last
            .is_some_and(|last| now.duration_since(last) < wait)
        {
            return Vec::new();
        }
        self.last = Some(now);
        self.sent.merge(&changed);
        changed
    }

    pub(crate) fn reset(&mut self) {
        self.sent = Presence::default();
        self.last = None;
    }
}

#[derive(Default)]
pub(crate) struct Others {
    people: BTreeMap<u64, (Presence, Instant)>,
    pub revision: u64,
}

impl Others {
    pub(crate) fn welcome(&mut self, presence: &[(u64, Vec<PresenceField>)], now: Instant) {
        self.people.clear();
        self.merge(presence, now);
    }

    pub(crate) fn merge(&mut self, presence: &[(u64, Vec<PresenceField>)], now: Instant) {
        for (person, fields) in presence {
            let entry = self
                .people
                .entry(*person)
                .or_insert_with(|| (Presence::default(), now));
            entry.0.merge(fields);
            entry.1 = now;
        }
        if !presence.is_empty() {
            self.revision += 1;
        }
    }

    pub(crate) fn left(&mut self, person: u64) {
        if self.people.remove(&person).is_some() {
            self.revision += 1;
        }
    }

    pub(crate) fn get(&self, person: u64) -> Option<&(Presence, Instant)> {
        self.people.get(&person)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_collaborate_protocol::presence::Pointer;

    fn pointer(x: f32) -> PresenceField {
        PresenceField::Pointer(Some(Pointer {
            point: [x, 0.0, 0.0],
            normal: [0.0, 1.0, 0.0],
            over: None,
        }))
    }

    #[test]
    fn presence_sends_changes_at_most_20hz() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut out = Outbound::default();
        out.want(&[PresenceField::Tool(Some("move".into())), pointer(1.0)]);
        assert_eq!(out.due(at(0)).len(), 2);
        out.want(&[pointer(2.0)]);
        assert!(out.due(at(20)).is_empty(), "too soon after the last");
        out.want(&[pointer(3.0)]);
        assert_eq!(
            out.due(at(60)),
            vec![pointer(3.0)],
            "the newest only, the tool unchanged"
        );
        assert!(out.due(at(200)).is_empty(), "nothing while idle");
    }

    #[test]
    fn gizmo_only_updates_run_at_30hz() {
        let start = Instant::now();
        let mut out = Outbound::default();
        let gizmo = |x: f32| {
            PresenceField::Gizmo(Some(asterune_collaborate_protocol::presence::Gizmo {
                ids: vec![1],
                transforms: vec![[x; 12]],
            }))
        };
        out.want(&[gizmo(1.0)]);
        assert_eq!(out.due(start).len(), 1);
        out.want(&[gizmo(2.0)]);
        assert_eq!(out.due(start + Duration::from_millis(40)), vec![gizmo(2.0)]);
        out.want(&[gizmo(3.0), pointer(1.0)]);
        assert!(
            out.due(start + Duration::from_millis(80)).is_empty(),
            "with a pointer: 20 a second"
        );
    }

    #[test]
    fn reset_resends_full_state() {
        let start = Instant::now();
        let mut out = Outbound::default();
        out.want(&[PresenceField::Away(false)]);
        assert_eq!(out.due(start).len(), 1);
        out.reset();
        assert_eq!(out.due(start), vec![PresenceField::Away(false)]);
    }

    #[test]
    fn remote_updates_keep_latest_value_per_field() {
        let now = Instant::now();
        let mut others = Others::default();
        others.welcome(&[(7, vec![pointer(1.0), PresenceField::Away(false)])], now);
        others.merge(&[(7, vec![pointer(2.0)])], now);
        let (presence, _) = others.get(7).unwrap();
        assert_eq!(presence.get(2), Some(&pointer(2.0)));
        assert_eq!(presence.get(10), Some(&PresenceField::Away(false)));
        others.left(7);
        assert!(others.get(7).is_none());
        assert_eq!(others.revision, 3);
    }
}
