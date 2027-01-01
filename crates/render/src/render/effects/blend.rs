#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendMode {
    Alpha,
    Additive,
    PremultipliedAlpha,
    Multiply,
}

impl BlendMode {
    #[cfg(feature = "particles")]
    pub(crate) const COUNT: usize = 4;

    #[cfg(feature = "particles")]
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Alpha => 0,
            Self::Additive => 1,
            Self::PremultipliedAlpha => 2,
            Self::Multiply => 3,
        }
    }

    pub(crate) fn is_order_dependent(self) -> bool {
        matches!(self, Self::Alpha | Self::PremultipliedAlpha)
    }
}
