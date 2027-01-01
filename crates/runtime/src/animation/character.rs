use super::pose::RigLayout;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Side {
    Center,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum HumanBone {
    Hips,
    Spine,
    Chest,
    UpperChest,
    Neck,
    Head,
    Shoulder(Side),
    UpperArm(Side),
    LowerArm(Side),
    Hand(Side),
    UpperLeg(Side),
    LowerLeg(Side),
    Foot(Side),
    Toes(Side),
    Tail,
}

impl HumanBone {
    pub const ALL: &'static [HumanBone] = &[
        Self::Hips,
        Self::Spine,
        Self::Chest,
        Self::UpperChest,
        Self::Neck,
        Self::Head,
        Self::Shoulder(Side::Left),
        Self::UpperArm(Side::Left),
        Self::LowerArm(Side::Left),
        Self::Hand(Side::Left),
        Self::Shoulder(Side::Right),
        Self::UpperArm(Side::Right),
        Self::LowerArm(Side::Right),
        Self::Hand(Side::Right),
        Self::UpperLeg(Side::Left),
        Self::LowerLeg(Side::Left),
        Self::Foot(Side::Left),
        Self::Toes(Side::Left),
        Self::UpperLeg(Side::Right),
        Self::LowerLeg(Side::Right),
        Self::Foot(Side::Right),
        Self::Toes(Side::Right),
        Self::Tail,
    ];

    pub fn side(self) -> Side {
        match self {
            Self::Shoulder(side)
            | Self::UpperArm(side)
            | Self::LowerArm(side)
            | Self::Hand(side)
            | Self::UpperLeg(side)
            | Self::LowerLeg(side)
            | Self::Foot(side)
            | Self::Toes(side) => side,
            _ => Side::Center,
        }
    }

    pub fn is_arm(self) -> bool {
        matches!(
            self,
            Self::Shoulder(_) | Self::UpperArm(_) | Self::LowerArm(_) | Self::Hand(_)
        )
    }

    pub fn is_leg(self) -> bool {
        matches!(
            self,
            Self::UpperLeg(_) | Self::LowerLeg(_) | Self::Foot(_) | Self::Toes(_)
        )
    }

    pub fn name(self) -> String {
        let side = match self.side() {
            Side::Left => "Left",
            Side::Right => "Right",
            Side::Center => "",
        };
        let part = match self {
            Self::Hips => "Hips",
            Self::Spine => "Spine",
            Self::Chest => "Chest",
            Self::UpperChest => "UpperChest",
            Self::Neck => "Neck",
            Self::Head => "Head",
            Self::Shoulder(_) => "Shoulder",
            Self::UpperArm(_) => "UpperArm",
            Self::LowerArm(_) => "LowerArm",
            Self::Hand(_) => "Hand",
            Self::UpperLeg(_) => "UpperLeg",
            Self::LowerLeg(_) => "LowerLeg",
            Self::Foot(_) => "Foot",
            Self::Toes(_) => "Toes",
            Self::Tail => "Tail",
        };
        format!("{side}{part}")
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|bone| bone.name().eq_ignore_ascii_case(name))
    }

    pub fn mirrored(self) -> Self {
        let flip = |side: Side| match side {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
            Side::Center => Side::Center,
        };
        match self {
            Self::Shoulder(side) => Self::Shoulder(flip(side)),
            Self::UpperArm(side) => Self::UpperArm(flip(side)),
            Self::LowerArm(side) => Self::LowerArm(flip(side)),
            Self::Hand(side) => Self::Hand(flip(side)),
            Self::UpperLeg(side) => Self::UpperLeg(flip(side)),
            Self::LowerLeg(side) => Self::LowerLeg(flip(side)),
            Self::Foot(side) => Self::Foot(flip(side)),
            Self::Toes(side) => Self::Toes(flip(side)),
            other => other,
        }
    }
}

pub fn normalise(name: &str) -> (Side, String) {
    let mut text = name.to_ascii_lowercase();
    for prefix in [
        "mixamorig:",
        "mixamorig_",
        "mixamorig",
        "bip01 ",
        "bip01_",
        "bip001 ",
        "bip001_",
        "def-",
        "def_",
        "org-",
        "mch-",
        "armature|",
        "armature_",
        "character_",
        "rig_",
        "j_bip_c_",
        "j_bip_l_",
        "j_bip_r_",
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            let side = if prefix == "j_bip_l_" {
                Some(Side::Left)
            } else if prefix == "j_bip_r_" {
                Some(Side::Right)
            } else {
                None
            };
            text = rest.to_owned();
            if let Some(side) = side {
                return (side, squash(&text));
            }
        }
    }
    let mut side = Side::Center;
    let words: Vec<&str> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let mut kept: Vec<String> = Vec::new();
    let last = words.len().saturating_sub(1);
    for (index, word) in words.iter().enumerate() {
        match *word {
            "l" | "lf" | "lft" if index == 0 || index == last => side = Side::Left,
            "r" | "rt" | "rgt" if index == 0 || index == last => side = Side::Right,
            "left" => side = Side::Left,
            "right" => side = Side::Right,
            _ => kept.push((*word).to_owned()),
        }
    }
    let mut joined = kept.concat();
    if side == Side::Center {
        for (marker, found) in [("left", Side::Left), ("right", Side::Right)] {
            if let Some(at) = joined.find(marker) {
                joined.replace_range(at..at + marker.len(), "");
                side = found;
                break;
            }
        }
    }
    if side == Side::Center && words.len() == 1 {
        let raw: Vec<char> = name
            .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
            .chars()
            .collect();
        if raw.len() > 2 && raw[1].is_ascii_uppercase() {
            match raw[0] {
                'L' => {
                    side = Side::Left;
                    joined = joined[1..].to_owned();
                }
                'R' => {
                    side = Side::Right;
                    joined = joined[1..].to_owned();
                }
                _ => {}
            }
        }
    }
    (side, joined)
}

fn squash(text: &str) -> String {
    text.chars().filter(char::is_ascii_alphanumeric).collect()
}

pub fn bone_of(name: &str) -> Option<HumanBone> {
    let (side, body) = normalise(name);
    let limb = |make: fn(Side) -> HumanBone| (side != Side::Center).then(|| make(side));
    let body = body.trim_end_matches(|c: char| c.is_ascii_digit());
    match body {
        "characterrootpart" | "root" | "rootpart" => None,
        "hips" | "hip" if side == Side::Center => Some(HumanBone::Hips),
        "pelvis" | "lowertorso" | "torso" | "cog" | "centerofmass" => Some(HumanBone::Hips),
        "spine" | "waist" | "abdomen" | "stomach" | "belly" => Some(HumanBone::Spine),
        "chest" | "uppertorso" | "ribcage" | "thorax" => Some(HumanBone::Chest),
        "upperchest" => Some(HumanBone::UpperChest),
        "neck" => Some(HumanBone::Neck),
        "head" | "skull" => Some(HumanBone::Head),
        "tail" => Some(HumanBone::Tail),
        "shoulder" | "clavicle" | "collar" | "collarbone" => limb(HumanBone::Shoulder),
        "arm" | "upperarm" | "uparm" | "humerus" => limb(HumanBone::UpperArm),
        "forearm" | "lowerarm" | "elbow" | "loarm" => limb(HumanBone::LowerArm),
        "hand" | "wrist" | "palm" => limb(HumanBone::Hand),
        "leg" | "upperleg" | "upleg" | "thigh" | "femur" | "hip" => limb(HumanBone::UpperLeg),
        "lowerleg" | "calf" | "shin" | "knee" | "crus" => limb(HumanBone::LowerLeg),
        "foot" | "ankle" => limb(HumanBone::Foot),
        "toe" | "toes" | "toebase" | "ball" => limb(HumanBone::Toes),
        _ => None,
    }
}

pub fn classify(layout: &RigLayout) -> Vec<Option<HumanBone>> {
    let mut bones: Vec<Option<HumanBone>> = layout
        .joints
        .iter()
        .map(|joint| bone_of(&joint.child).or_else(|| bone_of(&joint.name)))
        .collect();

    let spine_like: Vec<usize> = layout
        .joints
        .iter()
        .enumerate()
        .filter(|(_, joint)| {
            let (side, body) = normalise(&joint.child);
            side == Side::Center && body.starts_with("spine")
        })
        .map(|(index, _)| index)
        .collect();
    if spine_like.len() > 1 {
        let order = [HumanBone::Spine, HumanBone::Chest, HumanBone::UpperChest];
        let mut sorted = spine_like.clone();
        sorted.sort_by_key(|index| layout.joints[*index].depth);
        let extra = sorted.len().saturating_sub(order.len());
        for (rank, index) in sorted.iter().enumerate() {
            let slot = if rank == 0 {
                Some(order[0])
            } else if rank + 1 == sorted.len() {
                Some(order[order.len().min(sorted.len()) - 1])
            } else if rank <= extra {
                None
            } else {
                order.get(rank - extra).copied()
            };
            bones[*index] = slot;
        }
    }

    for index in 0..bones.len() {
        let lower = match bones[index] {
            Some(HumanBone::UpperLeg(side)) => HumanBone::LowerLeg(side),
            Some(HumanBone::UpperArm(side)) => HumanBone::LowerArm(side),
            _ => continue,
        };
        let above = layout
            .ancestry(index)
            .into_iter()
            .skip(1)
            .any(|up| bones[up] == bones[index]);
        if above && !bones.contains(&Some(lower)) {
            bones[index] = Some(lower);
        }
    }

    let mut seen: std::collections::BTreeMap<HumanBone, usize> = std::collections::BTreeMap::new();
    for index in 0..bones.len() {
        let Some(bone) = bones[index] else {
            continue;
        };
        match seen.get(&bone).copied() {
            Some(other) if layout.joints[other].depth <= layout.joints[index].depth => {
                bones[index] = None;
            }
            Some(other) => {
                bones[other] = None;
                seen.insert(bone, index);
            }
            None => {
                seen.insert(bone, index);
            }
        }
    }
    bones
}
