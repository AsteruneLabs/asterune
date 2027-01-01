use std::fmt;

use asterune_game_core::instance::InstanceId;

pub(crate) const GENERATED: &str = "generated://";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Subject {
    Instance(InstanceId),
    Component(InstanceId, String),
    Asset {
        path: String,
        fragment: Option<String>,
    },
    Generated(String),
    Other {
        scheme: String,
        rest: String,
    },
    Scene(String),
}

const SCHEMES: [&str; 13] = [
    "bake",
    "problem",
    "task",
    "code",
    "package",
    "setting",
    "foliage",
    "point",
    "key",
    "comment",
    "participant",
    "version",
    "change",
];

impl Subject {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        if let Some(key) = text.strip_prefix("scene:") {
            return Some(Self::Scene(key.to_owned()));
        }
        if let Some(rest) = text.strip_prefix("instance:") {
            return match rest.split_once('/') {
                Some((id, component))
                    if !component.is_empty()
                        && component.chars().all(|c| c.is_alphanumeric() || c == '_') =>
                {
                    Some(Self::Component(id.parse().ok()?, component.to_owned()))
                }
                Some(_) => None,
                None => Some(Self::Instance(rest.parse().ok()?)),
            };
        }
        if let Some(key) = text.strip_prefix(GENERATED) {
            return (!key.is_empty()).then(|| Self::Generated(key.to_owned()));
        }
        if let Some(rest) = text.strip_prefix("asset://") {
            let (path, fragment) = match rest.split_once('#') {
                Some((path, fragment)) => (path, Some(fragment.to_owned())),
                None => (rest.split('?').next().unwrap_or(rest), None),
            };
            return Some(Self::Asset {
                path: format!("asset://{path}"),
                fragment,
            });
        }
        let (scheme, rest) = text.split_once(':')?;
        (SCHEMES.contains(&scheme) && !rest.is_empty()).then(|| Self::Other {
            scheme: scheme.to_owned(),
            rest: rest.to_owned(),
        })
    }

    pub(crate) fn kind(&self) -> &str {
        match self {
            Self::Instance(_) => "instance",
            Self::Component(..) => "component",
            Self::Asset { fragment: None, .. } => "asset",
            Self::Asset {
                fragment: Some(fragment),
                ..
            } if fragment.starts_with("node=") => "node",
            Self::Asset { .. } => "output",
            Self::Generated(_) => "generated",
            Self::Other { scheme, .. } => scheme,
            Self::Scene(_) => "scene",
        }
    }
}

impl fmt::Display for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Instance(id) => write!(f, "instance:{id}"),
            Self::Component(id, component) => write!(f, "instance:{id}/{component}"),
            Self::Asset {
                path,
                fragment: None,
            } => f.write_str(path),
            Self::Asset {
                path,
                fragment: Some(fragment),
            } => write!(f, "{path}#{fragment}"),
            Self::Generated(key) => write!(f, "{GENERATED}{key}"),
            Self::Other { scheme, rest } => write!(f, "{scheme}:{rest}"),
            Self::Scene(key) => write!(f, "scene:{key}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Subject;

    #[test]
    fn subjects_round_trip() {
        for text in [
            "instance:4812",
            "instance:4812/Renderable",
            "asset://Materials/Rust",
            "asset://T/Bricks.texgraph#node=12",
            "asset://T/Bricks.texgraph#Color",
            "generated://lightmaps/2",
            "bake:Bakes/Crate.bake",
            "setting:camera.fov",
            "scene:",
            "scene:props/crate",
        ] {
            assert_eq!(
                Subject::parse(text)
                    .map(|subject| subject.to_string())
                    .as_deref(),
                Some(text)
            );
        }
    }

    #[test]
    fn subject_kinds_match_studio() {
        let kind = |text: &str| Subject::parse(text).map(|subject| subject.kind().to_owned());
        assert_eq!(
            kind("asset://T/Bricks.texgraph#node=12").as_deref(),
            Some("node")
        );
        assert_eq!(
            kind("asset://T/Bricks.texgraph#Color").as_deref(),
            Some("output")
        );
        assert_eq!(kind("instance:3/Renderable").as_deref(), Some("component"));
        assert_eq!(kind("problem:a.astra:3:unused").as_deref(), Some("problem"));
    }

    #[test]
    fn non_subjects_are_rejected() {
        for text in [
            "",
            "instance:",
            "instance:x",
            "instance:3/",
            "generated://",
            "weird:thing",
            "Workspace",
        ] {
            assert_eq!(Subject::parse(text), None, "{text}");
        }
    }

    #[test]
    fn asset_identity_ignores_variation_parameters() {
        assert_eq!(
            Subject::parse("asset://T/Bricks.texgraph?Seed=3"),
            Some(Subject::Asset {
                path: "asset://T/Bricks.texgraph".to_owned(),
                fragment: None
            })
        );
    }
}
