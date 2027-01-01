use std::collections::BTreeMap;

use super::WorldError;
use super::component_view::component_view;
use crate::instance::TranslationTableComponent;

component_view!(
    TranslationTableRef,
    TranslationTableMut,
    TranslationTableComponent,
    "TranslationTable",
    translation_table,
    translation_table_mut
);

#[derive(Clone, Debug, PartialEq)]
pub enum TranslationRow {
    Locale(String),
    Row(BTreeMap<String, String>),
}

fn locale(locale: &str, member: &'static str) -> Result<String, WorldError> {
    let locale = locale.trim().to_ascii_lowercase();
    if locale.is_empty() {
        return Err(WorldError::Invalid {
            property: member,
            reason: "takes a locale that is not empty".into(),
        });
    }
    Ok(locale)
}

impl TranslationTableMut<'_> {
    fn edit(
        &mut self,
        edit: impl FnOnce(&mut BTreeMap<String, BTreeMap<String, String>>),
    ) -> Result<(), WorldError> {
        let id = self.id;
        let Some(table) = self
            .world
            .instances_mut()
            .component_mut::<TranslationTableComponent>(id)
        else {
            return Err(super::component_view::wrong(
                self.world,
                id,
                "TranslationTable",
            ));
        };
        edit(&mut table.entries);
        self.world.instances_mut().notify_changed(id, "Entries");
        Ok(())
    }
}

#[asterune_macros::api(class = "TranslationTable", family = "translation_table.entries", read = TranslationTableRef)]
impl TranslationTableMut<'_> {
    /// Sets `key`'s text: `(key, locale, text)` for one locale, or
    /// `(key, { locale = text })` for several.
    #[api(
        method = "Set", args = "key, locale, text", arg_types = "string, string, string",
        parallel = "SerialOnly", reflect = method("Set")
    )]
    pub fn set_entry(
        &mut self,
        key: String,
        row: crate::world_api::TranslationRow,
        text: Option<String>,
    ) -> Result<(), WorldError> {
        if key.is_empty() {
            return Err(WorldError::Invalid {
                property: "Set",
                reason: "takes a key that is not empty".into(),
            });
        }
        let mut entries = BTreeMap::new();
        match (row, text) {
            (crate::world_api::TranslationRow::Locale(name), Some(text)) => {
                entries.insert(locale(&name, "Set")?, text);
            }
            (crate::world_api::TranslationRow::Row(row), None) => {
                for (name, text) in row {
                    entries.insert(locale(&name, "Set")?, text);
                }
            }
            _ => {
                return Err(WorldError::Invalid {
                    property: "Set",
                    reason: "takes (key, locale, text) or (key, { locale = text })".into(),
                });
            }
        }
        self.edit(|table| table.entry(key).or_default().extend(entries))
    }

    /// Forgets `key` in every locale.
    #[api(
        method = "Remove", args = "key", arg_types = "string", parallel = "SerialOnly",
        reflect = method("Remove")
    )]
    pub fn remove(&mut self, key: String) -> Result<(), WorldError> {
        self.edit(|table| {
            table.remove(&key);
        })
    }

    /// Forgets every key.
    #[api(method = "RemoveAll", parallel = "SerialOnly", reflect = method("RemoveAll"))]
    pub fn remove_all(&mut self) -> Result<(), WorldError> {
        self.edit(BTreeMap::clear)
    }
}

#[asterune_macros::api(class = "TranslationTable", family = "translation_table.lookup", read = TranslationTableRef)]
impl TranslationTableRef<'_> {
    /// `key`'s text in `locale` (or its language), if it has one.
    #[api(
        method = "Get", args = "key, locale", arg_types = "string, string",
        returns = "string?", parallel = "ReadParallel", reflect = method("Get")
    )]
    pub fn get(&self, key: String, locale: String) -> Result<Option<String>, WorldError> {
        let locale = self::locale(&locale, "Get")?;
        Ok(self.component.lookup(&key, &locale).map(str::to_owned))
    }

    /// Every key, in order.
    #[api(method = "Keys", returns = "{ string }", parallel = "ReadParallel", reflect = method("Keys"))]
    pub fn keys(&self) -> Result<Vec<String>, WorldError> {
        Ok(self.component.entries.keys().cloned().collect())
    }

    /// Every locale any key has text in, in order.
    #[api(method = "Locales", returns = "{ string }", parallel = "ReadParallel", reflect = method("Locales"))]
    pub fn locales(&self) -> Result<Vec<String>, WorldError> {
        let locales: std::collections::BTreeSet<&String> = self
            .component
            .entries
            .values()
            .flat_map(BTreeMap::keys)
            .collect();
        Ok(locales.into_iter().cloned().collect())
    }
}
