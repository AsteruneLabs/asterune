mod scheme;

pub use scheme::{Channel, Os, ParseError, Pre, Sdk, Version};

#[derive(Clone, Copy, Debug)]
pub struct Build {
    pub version: Version,
    pub channel: Channel,
    pub full: &'static str,
    pub commit: &'static str,
    pub date: Option<&'static str>,
    pub official: bool,
    pub updates: Option<Updates>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Updates {
    pub url: &'static str,
    pub key: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/build.rs"));

pub const VERSION: &str = BUILD.full;
pub const COMMIT: &str = BUILD.commit;

impl Build {
    pub fn label(&self) -> String {
        let label = self.version.label();
        match self.channel {
            Channel::Nightly => format!("{label} · {}", self.short_commit()),
            Channel::Dev if self.commit != "unknown" => format!("{label} · {}", self.commit),
            _ => label,
        }
    }

    pub fn short_commit(&self) -> &'static str {
        &self.commit[..self.commit.len().min(7)]
    }

    pub fn sdk(&self) -> Sdk {
        self.version.sdk()
    }

    pub const fn app_id(&self) -> &'static str {
        self.channel.app_id()
    }

    pub const fn app_name(&self) -> &'static str {
        self.channel.app_name()
    }

    pub const fn settings_folder(&self) -> &'static str {
        self.channel.settings_folder(Os::current())
    }

    pub fn json(&self) -> String {
        format!(
            "{{\"version\":{:?},\"label\":{:?},\"channel\":{:?},\"sdk\":\"{}\",\"commit\":{:?},\"date\":{},\"official\":{},\"updates\":{},\"androidVersionCode\":{}}}",
            self.full,
            self.label(),
            self.channel.id(),
            self.sdk(),
            self.commit,
            self.date
                .map_or("null".to_owned(), |date| format!("{date:?}")),
            self.official,
            self.updates.is_some(),
            self.version.android_version_code()
        )
    }
}

impl serde::Serialize for Version {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for Version {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        Version::parse(&text).map_err(serde::de::Error::custom)
    }
}

impl serde::Serialize for Sdk {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for Sdk {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        Sdk::parse(&text).map_err(serde::de::Error::custom)
    }
}

impl serde::Serialize for Channel {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> serde::Deserialize<'de> for Channel {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        Channel::from_id(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown channel {text:?}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn version_string_round_trip() {
        for text in [
            "26.1.0",
            "26.1.12",
            "27.0.0",
            "26.2.0-beta.3",
            "26.2.0-nightly.20261206",
            "26.2.0-nightly.20261206.2",
            "26.2.0-dev",
        ] {
            assert_eq!(v(text).to_string(), text);
        }
        assert_eq!(
            v("26.2.0-nightly.20261206+a1b2c3d").to_string(),
            "26.2.0-nightly.20261206"
        );
        for bad in [
            "2026.1.0",
            "26.1",
            "26.1.0-pre.1",
            "26.1.0-beta.0",
            "26.01.0",
            "26.1.0-nightly.2026126",
            "26.1.0-nightly.20261306",
        ] {
            assert!(Version::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn versions_order_by_number_then_dev_nightly_beta_release() {
        let order = [
            "26.1.0-dev",
            "26.1.0-nightly.20261201",
            "26.1.0-nightly.20261201.2",
            "26.1.0-nightly.20261202",
            "26.1.0-beta.1",
            "26.1.0-beta.10",
            "26.1.0",
            "26.1.1",
            "26.2.0-beta.1",
            "26.10.0",
            "27.0.0",
            "27.1.0",
        ];
        for pair in order.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{} < {}", pair[0], pair[1]);
        }
        assert_eq!(
            v("26.2.0-nightly.20261206+aaaaaaa"),
            v("26.2.0-nightly.20261206+bbbbbbb")
        );
    }

    #[test]
    fn labels_identify_release_channel() {
        assert_eq!(v("26.1.2").label(), "26.1.2");
        assert_eq!(v("26.1.0").label(), "26.1.0");
        assert_eq!(v("26.2.0-beta.3").label(), "26.2 Beta 3");
        assert_eq!(v("26.2.0-nightly.20261206").label(), "Nightly · 6 Dec");
        assert_eq!(v("26.2.0-dev").label(), "26.2 Dev");
    }

    #[test]
    fn version_determines_sdk_and_android_code() {
        assert_eq!(v("26.1.3").sdk().to_string(), "26.1");
        assert_eq!(v("26.1.0").android_version_code(), 26010099);
        assert_eq!(v("27.0.0").android_version_code(), 27000099);
        assert_eq!(Sdk::parse("27.0").unwrap(), v("27.0.0").sdk());
        assert_eq!(v("26.2.1-beta.4").android_version_code(), 26020104);
        assert_eq!(v("26.2.0-dev").android_version_code(), 26020000);
        assert!(Sdk::parse("26.1").unwrap() < Sdk::parse("26.10").unwrap());
        assert!(Sdk::parse("2026.1").is_err());
    }

    #[test]
    fn channels_use_distinct_application_ids() {
        assert_eq!(Channel::Beta.app_id(), "com.asterune.Studio.Beta");
        assert_eq!(Channel::Nightly.app_name(), "Asterune Studio Nightly");
        assert_eq!(Channel::Beta.settings_folder(Os::Linux), "asterune-beta");
        assert_eq!(Channel::Dev.settings_folder(Os::Windows), "Asterune");
        assert_eq!(Channel::from_id("nightly"), Some(Channel::Nightly));
        assert_eq!(
            serde_json::to_string(&v("26.2.0-beta.1")).unwrap(),
            "\"26.2.0-beta.1\""
        );
    }

    #[test]
    fn build_info_matches_version() {
        assert_eq!(BUILD.channel, BUILD.version.channel());
        let json: serde_json::Value = serde_json::from_str(&BUILD.json()).unwrap();
        assert_eq!(json["version"], VERSION);
        assert_eq!(json["sdk"], BUILD.sdk().to_string());
        if BUILD.channel == Channel::Dev {
            assert!(BUILD.updates.is_none());
        }
    }
}
