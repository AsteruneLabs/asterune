#[cfg(feature = "physics")]
extern crate asterune_physics as _;

use asterune_runtime::*;
#[cfg(feature = "foliage")]
extern crate asterune_foliage as _;
#[cfg(feature = "navigation")]
extern crate asterune_navigation as _;

#[cfg(feature = "terrain")]
extern crate asterune_terrain as terrain;
#[cfg(feature = "ui")]
extern crate asterune_text as _;

pub mod scripting;
pub use scripting::*;

#[cfg(feature = "audio")]
inventory::submit! { asterune_runtime::modules::LinkedModule::Audio }

#[cfg(feature = "animation")]
inventory::submit! { asterune_runtime::modules::LinkedModule::Animation }

#[cfg(feature = "dev-tools")]
inventory::submit! { asterune_runtime::modules::LinkedModule::DevTools }
