use std::fmt;

#[derive(Debug, Default, Clone, Copy, PartialEq, PartialOrd)]
pub struct Vector(pub(crate) [f32; 4]);

impl fmt::Display for Vector {
    #[rustfmt::skip]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "vector({}, {}, {})", self.x(), self.y(), self.z())
    }
}

impl Vector {
    pub(crate) const SIZE: usize = 3;

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self([x, y, z, 0.0])
    }

    #[doc(hidden)]
    pub const fn zero() -> Self {
        Self([0.0; 4])
    }

    pub const fn x(&self) -> f32 {
        self.0[0]
    }

    pub const fn y(&self) -> f32 {
        self.0[1]
    }

    pub const fn z(&self) -> f32 {
        self.0[2]
    }
}

impl PartialEq<[f32; Self::SIZE]> for Vector {
    #[inline]
    fn eq(&self, other: &[f32; Self::SIZE]) -> bool {
        self.0[..Self::SIZE] == *other
    }
}

impl crate::types::LuaType for Vector {
    const TYPE_ID: std::os::raw::c_int = ffi::LUA_TVECTOR;
}
