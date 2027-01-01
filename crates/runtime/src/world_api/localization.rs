use super::{PlayerId, WorldError};
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::World;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Translator {
    locale: String,
}

impl Translator {
    pub fn new(locale: &str) -> Self {
        Self {
            locale: locale.trim().to_ascii_lowercase(),
        }
    }

    pub fn locale(&self) -> &str {
        &self.locale
    }

    pub fn find(&self, scene: &super::WorldRead<'_>, key: &str) -> Option<String> {
        scene.world.translate(&self.locale, key)
    }

    pub fn text(&self, scene: &super::WorldRead<'_>, key: &str) -> String {
        self.find(scene, key).unwrap_or_else(|| key.to_owned())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranslationSubject {
    Locale(String),
    Player(PlayerId),
}

#[derive(Clone, Copy)]
pub struct LocalizationRef<'w> {
    world: &'w World,
}

impl<'w> LocalizationRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id) {
            Some(node) if node.class == ClassId::Localization => Ok(Self { world }),
            _ => Err(super::component_view::wrong(world, id, "Localization")),
        }
    }
}

pub type LocalizationMut<'w> = LocalizationRef<'w>;

#[asterune_macros::api(class = "Localization", family = "localization_service.locale", read = LocalizationRef)]
impl LocalizationRef<'_> {
    /// The locale the game is played in (`en-us`).
    #[api(property = "LocaleId", read_only)]
    pub fn locale_id(&self) -> String {
        self.world.locale().to_owned()
    }

    /// The machine's locale.
    #[api(property = "SystemLocaleId", read_only)]
    pub fn system_locale_id(&self) -> String {
        self.world.locale().to_owned()
    }

    /// A translator for the session's locale.
    #[api(
        property = "Translator", read_only, ty = "Translator",
        reflect = property("Translator", Variant::Nil).read_only()
    )]
    pub fn translator(&self) -> crate::world_api::Translator {
        crate::world_api::Translator::new(self.world.locale())
    }

    /// A translator for a locale, or for a player.
    #[api(
        method = "TranslatorFor", args = "subject", arg_types = "Player | string",
        returns = "Translator", parallel = "ReadParallel", reflect = method("TranslatorFor")
    )]
    pub fn translator_for(
        &self,
        subject: crate::world_api::TranslationSubject,
    ) -> Result<crate::world_api::Translator, WorldError> {
        let locale = match subject {
            crate::world_api::TranslationSubject::Locale(locale) => locale,
            crate::world_api::TranslationSubject::Player(_) => self.world.locale().to_owned(),
        };
        if locale.trim().is_empty() {
            return Err(WorldError::Invalid {
                property: "TranslatorFor",
                reason: "takes a locale that is not empty".into(),
            });
        }
        Ok(crate::world_api::Translator::new(&locale))
    }
}

impl World {
    pub fn locale(&self) -> &str {
        &self.locale
    }

    pub fn set_locale(&mut self, locale: &str) {
        let locale = locale.split('.').next().unwrap_or(locale);
        let locale = locale.trim().replace('_', "-").to_ascii_lowercase();
        if !locale.is_empty() && locale != "c" && locale != "posix" {
            self.locale = locale;
        }
    }

    #[doc(hidden)]
    pub fn translate(&self, locale: &str, key: &str) -> Option<String> {
        let service = self.data_model.get_service(ClassId::Localization)?;
        self.instances()
            .children(service)
            .into_iter()
            .find_map(|id| match self.node(id).map(|node| &node.component) {
                Some(InstanceComponent::TranslationTable(table)) => {
                    table.lookup(key, locale).map(str::to_owned)
                }
                _ => None,
            })
    }
}

impl<'w> super::WorldRead<'w> {
    pub fn translator(&self) -> Translator {
        Translator::new(self.world.locale())
    }
}
