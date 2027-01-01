#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ApiVersion(pub u16);

impl ApiVersion {
    pub const V1: Self = Self(1);
    pub const V2: Self = Self(2);
    pub const CURRENT: Self = Self::V2;
}

impl std::fmt::Display for ApiVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "v{}", self.0)
    }
}
