pub trait EngineEnum: Copy + 'static {
    const ENUM: &'static str;

    fn items() -> &'static [(&'static str, u32)];

    fn from_value(value: u32) -> Option<Self>;

    fn value(self) -> u32;

    fn name(self) -> &'static str {
        let value = self.value();
        Self::items()
            .iter()
            .find(|(_, candidate)| *candidate == value)
            .map_or("", |(name, _)| name)
    }
}

macro_rules! engine_enum {
    (
        $(#[$doc:meta])*
        $name:ident = $enum_name:literal, $items:path {
            $($(#[$variant_doc:meta])* $variant:ident = $value:literal),* $(,)?
        }
    ) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        pub enum $name {
            $($(#[$variant_doc])* $variant),*
        }

        impl $crate::world_api::EngineEnum for $name {
            const ENUM: &'static str = $enum_name;

            fn items() -> &'static [(&'static str, u32)] {
                $items
            }

            fn from_value(value: u32) -> Option<Self> {
                match value {
                    $($value => Some(Self::$variant),)*
                    _ => None,
                }
            }

            fn value(self) -> u32 {
                match self {
                    $(Self::$variant => $value),*
                }
            }
        }
    };
}

pub(crate) use engine_enum;

#[cfg(test)]
mod tests {
    use super::EngineEnum;
    use crate::world_api::{BubbleColor, CameraProjection, MouseBehavior};

    fn agrees<E: EngineEnum + std::fmt::Debug + PartialEq>(all: &[E]) {
        assert_eq!(all.len(), E::items().len(), "{}", E::ENUM);
        for (item, (name, value)) in all.iter().zip(E::items()) {
            assert_eq!(item.value(), *value, "{}", E::ENUM);
            assert_eq!(item.name(), *name);
            assert_eq!(E::from_value(*value), Some(*item));
        }
    }

    #[test]
    fn engine_enums_are_tables() {
        use CameraProjection as P;
        agrees(&[P::Perspective, P::Orthographic]);
        let colors: Vec<BubbleColor> = BubbleColor::items()
            .iter()
            .filter_map(|(_, v)| BubbleColor::from_value(*v))
            .collect();
        agrees(&colors);
        let behaviors: Vec<MouseBehavior> = MouseBehavior::items()
            .iter()
            .filter_map(|(_, v)| MouseBehavior::from_value(*v))
            .collect();
        agrees(&behaviors);
    }
}
