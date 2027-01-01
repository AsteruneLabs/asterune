use asterune_version::Version;

use crate::manifest::{Manifest, Release};

#[derive(Clone, Copy, Debug)]
pub struct Situation<'a> {
    pub current: Version,
    pub target: &'a str,
    pub bucket: u8,
    pub manual: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    UpToDate,
    Update(Release),
    Download(Release),
    Yanked {
        reason: String,
        offer: Option<Release>,
        in_place: bool,
    },
}

pub fn admitted(release: &Release, situation: &Situation) -> bool {
    situation.manual
        || release
            .rollout
            .as_ref()
            .is_none_or(|rollout| situation.bucket < rollout.percent.min(100))
}

pub fn decide(manifest: &Manifest, situation: &Situation) -> Decision {
    let usable = |release: &&Release| {
        release.target(situation.target).is_some() && manifest.yank(&release.version).is_none()
    };
    if let Some(yank) = manifest.yank(&situation.current) {
        let named = yank
            .offer
            .and_then(|version| manifest.release(&version))
            .filter(usable);
        let newer = || {
            manifest
                .releases()
                .filter(usable)
                .filter(|release| release.version > situation.current)
                .max_by_key(|release| release.version)
        };
        let older = || {
            manifest
                .releases()
                .filter(usable)
                .filter(|release| release.version < situation.current)
                .max_by_key(|release| release.version)
        };
        let offer = named.or_else(newer).or_else(older).cloned();
        let in_place = offer.as_ref().is_none_or(|offer| {
            offer
                .minimum_direct
                .is_none_or(|minimum| situation.current >= minimum)
        });
        return Decision::Yanked {
            reason: yank.reason.clone(),
            offer,
            in_place,
        };
    }
    let Some(release) = manifest
        .releases()
        .filter(usable)
        .filter(|release| release.version > situation.current)
        .filter(|release| admitted(release, situation))
        .max_by_key(|release| release.version)
    else {
        return Decision::UpToDate;
    };
    if release
        .minimum_direct
        .is_some_and(|minimum| situation.current < minimum)
    {
        return Decision::Download(release.clone());
    }
    Decision::Update(release.clone())
}

pub fn rollback<'a>(
    manifest: &'a Manifest,
    current: &Version,
    target: &str,
) -> Option<&'a Release> {
    manifest
        .releases()
        .filter(|release| release.target(target).is_some())
        .filter(|release| manifest.yank(&release.version).is_none())
        .filter(|release| &release.version < current)
        .max_by_key(|release| release.version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Rollout;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn manifest() -> Manifest {
        crate::manifest::tests::sample()
    }

    fn situation(current: &str, bucket: u8, manual: bool) -> Situation<'static> {
        Situation {
            current: v(current),
            target: "linux-x86_64",
            bucket,
            manual,
        }
    }

    fn version(decision: &Decision) -> Option<Version> {
        match decision {
            Decision::Update(release) | Decision::Download(release) => Some(release.version),
            Decision::Yanked { offer, .. } => offer.as_ref().map(|release| release.version),
            Decision::UpToDate => None,
        }
    }

    #[test]
    fn rollout_excludes_buckets_above_threshold() {
        let manifest = manifest();
        assert_eq!(
            version(&decide(&manifest, &situation("26.1.1", 10, false))),
            Some(v("26.1.3"))
        );
        assert_eq!(
            decide(&manifest, &situation("26.1.1", 60, false)),
            Decision::UpToDate
        );
        assert_eq!(
            version(&decide(&manifest, &situation("26.1.1", 60, true))),
            Some(v("26.1.3"))
        );
        assert_eq!(
            version(&decide(&manifest, &situation("26.1.0", 60, false))),
            Some(v("26.1.1"))
        );
    }

    #[test]
    fn unsupported_upgrade_requires_manual_download() {
        let mut manifest = manifest();
        manifest.previous.clear();
        manifest.latest.as_mut().unwrap().rollout = None;
        manifest.latest.as_mut().unwrap().minimum_direct = Some(v("26.1.1"));
        assert!(matches!(
            decide(&manifest, &situation("26.1.0", 0, false)),
            Decision::Download(_)
        ));
        assert!(matches!(
            decide(&manifest, &situation("26.1.1", 0, false)),
            Decision::Update(_)
        ));
        assert_eq!(
            decide(&manifest, &situation("26.1.3", 0, false)),
            Decision::UpToDate
        );
    }

    #[test]
    fn yanked_build_offers_replacement() {
        let mut manifest = manifest();
        let decision = decide(&manifest, &situation("26.1.2", 99, false));
        assert!(matches!(&decision, Decision::Yanked { reason, .. } if reason.contains("terrain")));
        assert_eq!(version(&decision), Some(v("26.1.3")));
        assert!(matches!(decision, Decision::Yanked { in_place: true, .. }));
        let mut far = manifest.clone();
        far.latest.as_mut().unwrap().minimum_direct = Some(v("26.1.3"));
        assert!(matches!(
            decide(&far, &situation("26.1.2", 99, false)),
            Decision::Yanked {
                in_place: false,
                ..
            }
        ));
        manifest.latest = None;
        manifest.yanked[0].offer = None;
        assert_eq!(
            version(&decide(&manifest, &situation("26.1.2", 99, false))),
            Some(v("26.1.1"))
        );
        manifest.latest = Some(manifest.previous[0].clone());
        manifest.latest.as_mut().unwrap().version = v("26.1.2");
        manifest.latest.as_mut().unwrap().rollout = Some(Rollout {
            percent: 100,
            since: String::new(),
        });
        assert_eq!(
            decide(&manifest, &situation("26.1.1", 0, true)),
            Decision::UpToDate
        );
    }

    #[test]
    fn releases_are_filtered_by_target() {
        let manifest = manifest();
        let mut elsewhere = situation("26.1.0", 0, true);
        elsewhere.target = "windows-x86_64";
        assert_eq!(decide(&manifest, &elsewhere), Decision::UpToDate);
        assert_eq!(
            rollback(&manifest, &v("26.1.3"), "linux-x86_64").map(|r| r.version),
            Some(v("26.1.1"))
        );
    }
}
