use std::num::NonZeroU32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlaceDelivery(NonZeroU32);

impl PlaceDelivery {
    pub const FIRST: Self = Self(NonZeroU32::MIN);

    pub fn from_wire(value: u32) -> Option<Self> {
        NonZeroU32::new(value).map(Self)
    }

    pub fn to_wire(self) -> u32 {
        self.0.get()
    }

    pub fn next(self) -> Self {
        Self(NonZeroU32::new(self.to_wire().wrapping_add(1)).unwrap_or(NonZeroU32::MIN))
    }

    pub fn is_after(self, other: Self) -> bool {
        let distance = self.to_wire().wrapping_sub(other.to_wire());
        distance != 0 && distance < 0x8000_0000
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_deliveries_never_use_unscoped_wire_value() {
        assert!(PlaceDelivery::from_wire(0).is_none());
        assert_eq!(PlaceDelivery::FIRST.to_wire(), 1);
        assert_eq!(PlaceDelivery::FIRST.next().to_wire(), 2);
        assert_eq!(
            PlaceDelivery::from_wire(u32::MAX).unwrap().next(),
            PlaceDelivery::FIRST
        );
    }

    #[test]
    fn delivery_order_survives_wraparound() {
        let last = PlaceDelivery::from_wire(u32::MAX).unwrap();
        let first = last.next();
        assert!(first.is_after(last));
        assert!(!last.is_after(first));
        assert!(!first.is_after(first));
        assert!(first.next().is_after(first));
        let opposite = PlaceDelivery::from_wire(0x8000_0001).unwrap();
        assert!(!opposite.is_after(first));
        assert!(!first.is_after(opposite));
    }
}
