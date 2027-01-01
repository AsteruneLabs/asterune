super::engine_enum::engine_enum! {
    ApplyStrokeMode = "ApplyStrokeMode", crate::enums::APPLY_STROKE_MODES {
        Contextual = 0,
        Border = 1,
    }
}

super::engine_enum::engine_enum! {
    StrokeAlign = "StrokeAlign", crate::enums::STROKE_ALIGNS {
        Inside = 0,
        Center = 1,
        Outside = 2,
    }
}

super::engine_enum::engine_enum! {
    Flow = "Flow", crate::enums::FLOWS {
        Row = 0,
        Column = 1,
        RowReverse = 2,
        ColumnReverse = 3,
        Grid = 4,
        Pages = 5,
    }
}

super::engine_enum::engine_enum! {
    Align = "Align", crate::enums::ALIGNS {
        Start = 0,
        Center = 1,
        End = 2,
        Stretch = 3,
    }
}

super::engine_enum::engine_enum! {
    Justify = "Justify", crate::enums::JUSTIFIES {
        Start = 0,
        Center = 1,
        End = 2,
        SpaceBetween = 3,
        SpaceAround = 4,
        SpaceEvenly = 5,
    }
}

super::engine_enum::engine_enum! {
    AspectType = "AspectType", crate::enums::ASPECT_TYPES {
        FitWithinMaxSize = 0,
        ScaleWithParentSize = 1,
    }
}

super::engine_enum::engine_enum! {
    EffectTarget = "EffectTarget", crate::enums::EFFECT_TARGETS {
        Fill = 0,
        Text = 1,
        Image = 2,
        Layer = 3,
    }
}

super::engine_enum::engine_enum! {
    DominantAxis = "DominantAxis", crate::enums::DOMINANT_AXES {
        Width = 0,
        Height = 1,
    }
}
