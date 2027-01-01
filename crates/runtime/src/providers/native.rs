use std::path::PathBuf;

#[cfg(feature = "native-modules")]
pub use asterune_luau_native as astra_native;
#[cfg(feature = "native-modules")]
pub use asterune_luau_native::Value as NativeValue;
#[cfg(feature = "native-modules")]
pub use asterune_luau_native::host::{Function as NativeFunction, NativeModule};

#[derive(Clone, Debug, Default)]
pub struct NativeModules {
    #[cfg(feature = "native-modules")]
    modules: std::collections::BTreeMap<String, std::sync::Arc<NativeModule>>,
}

impl NativeModules {
    pub fn load(libraries: &[(String, PathBuf, Option<String>)]) -> (Self, Vec<String>) {
        #[cfg(feature = "native-modules")]
        {
            let mut modules = std::collections::BTreeMap::new();
            let mut errors = Vec::new();
            for (name, path, sha256) in libraries {
                match NativeModule::load_checked(name, path, sha256.as_deref()) {
                    Ok(module) => {
                        modules.insert(name.clone(), std::sync::Arc::new(module));
                    }
                    Err(error) => errors.push(format!("native module '{name}': {error}")),
                }
            }
            (Self { modules }, errors)
        }
        #[cfg(not(feature = "native-modules"))]
        {
            let errors = libraries
                .iter()
                .map(|(name, _, _)| {
                    format!("native module '{name}': this build has no Astra to load it into")
                })
                .collect();
            (Self::default(), errors)
        }
    }

    #[cfg(feature = "native-modules")]
    pub fn with(mut self, module: NativeModule) -> Self {
        self.modules
            .insert(module.name().to_owned(), std::sync::Arc::new(module));
        self
    }

    #[cfg(feature = "native-modules")]
    pub fn get(&self, name: &str) -> Option<std::sync::Arc<NativeModule>> {
        self.modules.get(name).cloned()
    }

    pub fn names(&self) -> Vec<&str> {
        #[cfg(feature = "native-modules")]
        {
            self.modules.keys().map(String::as_str).collect()
        }
        #[cfg(not(feature = "native-modules"))]
        {
            Vec::new()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.names().is_empty()
    }
}
