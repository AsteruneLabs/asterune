super::engine_enum::engine_enum! {
    GravityFieldShape = "GravityFieldShape", crate::instance::GRAVITY_FIELD_SHAPES {
        Ball = 0,
        Box = 1,
    }
}

super::engine_enum::engine_enum! {
    GravityFalloff = "GravityFalloff", crate::instance::GRAVITY_FALLOFFS {
        None = 0,
        Linear = 1,
        InverseSquare = 2,
    }
}
