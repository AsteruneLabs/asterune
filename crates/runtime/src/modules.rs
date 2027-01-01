#[derive(Clone, Copy, Eq, PartialEq)]
#[doc(hidden)]
pub enum LinkedModule {
    Audio,
    Animation,
    DevTools,
}

inventory::collect!(LinkedModule);

pub(crate) fn has(module: LinkedModule) -> bool {
    inventory::iter::<LinkedModule>
        .into_iter()
        .any(|registered| *registered == module)
}

#[cfg(test)]
inventory::submit! { LinkedModule::Audio }
#[cfg(test)]
inventory::submit! { LinkedModule::Animation }
