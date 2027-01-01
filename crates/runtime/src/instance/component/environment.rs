use serde::{Deserialize, Serialize};

use super::lighting::{
    AtmosphereComponent, CloudsComponent, LightmapsComponent, PostEffectComponent, SkyComponent,
};
use crate::instance::object::ComponentKind;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Environment {
    Sky(SkyComponent),
    Atmosphere(AtmosphereComponent),
    Clouds(CloudsComponent),
    Lightmaps(LightmapsComponent),
    Post(PostEffectComponent),
}

impl Environment {
    pub fn kind(&self) -> ComponentKind {
        match self {
            Self::Sky(_) => ComponentKind::Sky,
            Self::Atmosphere(_) => ComponentKind::Atmosphere,
            Self::Clouds(_) => ComponentKind::Clouds,
            Self::Lightmaps(_) => ComponentKind::Lightmaps,
            Self::Post(effect) => effect.kind(),
        }
    }

    pub fn default_of(kind: ComponentKind) -> Option<Self> {
        Some(match kind {
            ComponentKind::Sky => Self::Sky(SkyComponent::default()),
            ComponentKind::Atmosphere => Self::Atmosphere(AtmosphereComponent::default()),
            ComponentKind::Clouds => Self::Clouds(CloudsComponent::default()),
            ComponentKind::Lightmaps => Self::Lightmaps(LightmapsComponent::default()),
            kind => Self::Post(PostEffectComponent::default_of(kind)?),
        })
    }

    pub fn enabled(&self) -> bool {
        match self {
            Self::Sky(_) | Self::Atmosphere(_) => true,
            Self::Clouds(clouds) => clouds.enabled,
            Self::Lightmaps(lightmaps) => lightmaps.enabled,
            Self::Post(effect) => effect.enabled(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnvironmentComponent {
    #[serde(skip)]
    pub stamp: u64,
    pub value: Environment,
}

impl EnvironmentComponent {
    pub fn new(value: Environment) -> Self {
        Self { stamp: 0, value }
    }

    pub fn kind(&self) -> ComponentKind {
        self.value.kind()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EnvironmentComponents(Vec<EnvironmentComponent>);

impl EnvironmentComponents {
    pub fn get(&self, kind: ComponentKind) -> Option<&EnvironmentComponent> {
        self.0.iter().find(|component| component.kind() == kind)
    }

    pub fn get_mut(&mut self, kind: ComponentKind) -> Option<&mut EnvironmentComponent> {
        self.0.iter_mut().find(|component| component.kind() == kind)
    }

    pub fn has(&self, kind: ComponentKind) -> bool {
        self.get(kind).is_some()
    }

    pub fn insert(&mut self, component: EnvironmentComponent) -> Option<EnvironmentComponent> {
        match self
            .0
            .binary_search_by_key(&component.kind(), EnvironmentComponent::kind)
        {
            Ok(at) => Some(std::mem::replace(&mut self.0[at], component)),
            Err(at) => {
                self.0.insert(at, component);
                None
            }
        }
    }

    pub fn remove(&mut self, kind: ComponentKind) -> Option<EnvironmentComponent> {
        let at = self
            .0
            .iter()
            .position(|component| component.kind() == kind)?;
        Some(self.0.remove(at))
    }

    pub fn iter(&self) -> impl Iterator<Item = &EnvironmentComponent> {
        self.0.iter()
    }

    pub fn kinds(&self) -> impl Iterator<Item = ComponentKind> + '_ {
        self.0.iter().map(EnvironmentComponent::kind)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn sky(&self) -> Option<&SkyComponent> {
        match &self.get(ComponentKind::Sky)?.value {
            Environment::Sky(sky) => Some(sky),
            _ => None,
        }
    }

    pub fn atmosphere(&self) -> Option<&AtmosphereComponent> {
        match &self.get(ComponentKind::Atmosphere)?.value {
            Environment::Atmosphere(atmosphere) => Some(atmosphere),
            _ => None,
        }
    }

    pub fn clouds(&self) -> Option<&CloudsComponent> {
        match &self.get(ComponentKind::Clouds)?.value {
            Environment::Clouds(clouds) => Some(clouds),
            _ => None,
        }
    }

    pub fn lightmaps(&self) -> Option<&LightmapsComponent> {
        match &self.get(ComponentKind::Lightmaps)?.value {
            Environment::Lightmaps(lightmaps) => Some(lightmaps),
            _ => None,
        }
    }

    pub fn post_effects(&self) -> impl Iterator<Item = &PostEffectComponent> {
        self.0
            .iter()
            .filter_map(|component| match &component.value {
                Environment::Post(effect) => Some(effect),
                _ => None,
            })
    }

    pub fn carry_stamps(&mut self, old: &Self) {
        for held in old.iter() {
            if let Some(component) = self.get_mut(held.kind()) {
                component.stamp = held.stamp;
            }
        }
    }
}
