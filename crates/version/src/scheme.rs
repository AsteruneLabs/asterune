use std::cmp::Ordering;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub year: u16,
    pub release: u16,
    pub patch: u16,
    pub pre: Pre,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pre {
    None,
    Beta(u16),
    Nightly { date: u32, n: u16 },
    Dev,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Channel {
    Stable,
    Beta,
    Nightly,
    Dev,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sdk {
    pub year: u16,
    pub release: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

fn number<T: std::str::FromStr>(text: &str, what: &str, whole: &str) -> Result<T, ParseError> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ParseError(format!(
            "{whole:?}: {what} {text:?} is not a number"
        )));
    }
    if text.len() > 1 && text.starts_with('0') {
        return Err(ParseError(format!(
            "{whole:?}: {what} {text:?} has a leading zero"
        )));
    }
    text.parse()
        .map_err(|_| ParseError(format!("{whole:?}: {what} {text:?} is too large")))
}

impl Version {
    pub const fn new(year: u16, release: u16, patch: u16, pre: Pre) -> Self {
        Self {
            year,
            release,
            patch,
            pre,
        }
    }

    pub fn parse(text: &str) -> Result<Self, ParseError> {
        let whole = text.trim();
        let core = whole.split_once('+').map_or(whole, |(core, _)| core);
        let (numbers, pre) = match core.split_once('-') {
            Some((numbers, pre)) => (numbers, Some(pre)),
            None => (core, None),
        };
        let mut parts = numbers.split('.');
        let (Some(year), Some(release), Some(patch), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(ParseError(format!(
                "{whole:?} is not a version: expected YY.R.P, such as 26.1.0"
            )));
        };
        let year: u16 = number(year, "year", whole)?;
        if !(20..100).contains(&year) {
            return Err(ParseError(format!(
                "{whole:?}: the year is two digits (26 for 2026), not {year}"
            )));
        }
        let release: u16 = number(release, "release", whole)?;
        let patch: u16 = number(patch, "patch", whole)?;
        let pre = match pre {
            None => Pre::None,
            Some("dev") => Pre::Dev,
            Some(pre) => {
                if let Some(n) = pre.strip_prefix("beta.") {
                    let n: u16 = number(n, "beta", whole)?;
                    if n == 0 {
                        return Err(ParseError(format!("{whole:?}: betas count from 1")));
                    }
                    Pre::Beta(n)
                } else if let Some(rest) = pre.strip_prefix("nightly.") {
                    let (date, n) = match rest.split_once('.') {
                        Some((date, n)) => (date, number(n, "nightly number", whole)?),
                        None => (rest, 1),
                    };
                    if date.len() != 8 {
                        return Err(ParseError(format!(
                            "{whole:?}: a nightly's date is yyyymmdd"
                        )));
                    }
                    let date: u32 = number(date, "date", whole)?;
                    let (month, day) = (date / 100 % 100, date % 100);
                    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || n == 0 {
                        return Err(ParseError(format!("{whole:?}: not a nightly date")));
                    }
                    Pre::Nightly { date, n }
                } else {
                    return Err(ParseError(format!(
                        "{whole:?}: the pre-release is beta.N, nightly.YYYYMMDD or dev, not {pre:?}"
                    )));
                }
            }
        };
        Ok(Self {
            year,
            release,
            patch,
            pre,
        })
    }

    pub const fn channel(&self) -> Channel {
        match self.pre {
            Pre::None => Channel::Stable,
            Pre::Beta(_) => Channel::Beta,
            Pre::Nightly { .. } => Channel::Nightly,
            Pre::Dev => Channel::Dev,
        }
    }

    pub const fn sdk(&self) -> Sdk {
        Sdk {
            year: self.year,
            release: self.release,
        }
    }

    pub const fn base(&self) -> Self {
        Self {
            pre: Pre::None,
            ..*self
        }
    }

    pub const fn android_version_code(&self) -> u32 {
        let tail = match self.pre {
            Pre::None => 99,
            Pre::Beta(n) => {
                if n > 98 {
                    98
                } else {
                    n as u32
                }
            }
            Pre::Nightly { .. } | Pre::Dev => 0,
        };
        ((self.year as u32 * 100 + self.release as u32) * 100 + self.patch as u32) * 100 + tail
    }

    pub fn label(&self) -> String {
        match self.pre {
            Pre::None => format!("{}.{}.{}", self.year, self.release, self.patch),
            Pre::Beta(n) => format!("{}.{} Beta {n}", self.year, self.release),
            Pre::Nightly { date, .. } => {
                const MONTHS: [&str; 12] = [
                    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov",
                    "Dec",
                ];
                let month = MONTHS[(date / 100 % 100) as usize - 1];
                format!("Nightly · {} {month}", date % 100)
            }
            Pre::Dev => format!("{}.{} Dev", self.year, self.release),
        }
    }
}

impl Pre {
    fn rank(&self) -> (u8, u32, u16) {
        match *self {
            Pre::Dev => (0, 0, 0),
            Pre::Nightly { date, n } => (1, date, n),
            Pre::Beta(n) => (2, 0, n),
            Pre::None => (3, 0, 0),
        }
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.year, self.release, self.patch)
            .cmp(&(other.year, other.release, other.patch))
            .then_with(|| self.pre.rank().cmp(&other.pre.rank()))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.year, self.release, self.patch)?;
        match self.pre {
            Pre::None => Ok(()),
            Pre::Beta(n) => write!(f, "-beta.{n}"),
            Pre::Nightly { date, n: 1 } => write!(f, "-nightly.{date}"),
            Pre::Nightly { date, n } => write!(f, "-nightly.{date}.{n}"),
            Pre::Dev => f.write_str("-dev"),
        }
    }
}

impl std::str::FromStr for Version {
    type Err = ParseError;
    fn from_str(text: &str) -> Result<Self, ParseError> {
        Self::parse(text)
    }
}

impl Channel {
    pub const ALL: [Channel; 4] = [
        Channel::Stable,
        Channel::Beta,
        Channel::Nightly,
        Channel::Dev,
    ];
    pub const PUBLISHED: [Channel; 3] = [Channel::Stable, Channel::Beta, Channel::Nightly];

    pub const fn id(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Beta => "beta",
            Channel::Nightly => "nightly",
            Channel::Dev => "dev",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|channel| channel.id() == id)
    }

    pub const fn suffix(self) -> Option<&'static str> {
        match self {
            Channel::Stable => None,
            Channel::Beta => Some("Beta"),
            Channel::Nightly => Some("Nightly"),
            Channel::Dev => Some("Dev"),
        }
    }

    pub const fn app_id(self) -> &'static str {
        match self {
            Channel::Stable | Channel::Dev => "com.asterune.Studio",
            Channel::Beta => "com.asterune.Studio.Beta",
            Channel::Nightly => "com.asterune.Studio.Nightly",
        }
    }

    pub const fn app_name(self) -> &'static str {
        match self {
            Channel::Stable | Channel::Dev => "Asterune Studio",
            Channel::Beta => "Asterune Studio Beta",
            Channel::Nightly => "Asterune Studio Nightly",
        }
    }

    pub const fn settings_folder(self, os: Os) -> &'static str {
        match (os, self) {
            (Os::Linux, Channel::Stable | Channel::Dev) => "asterune",
            (Os::Linux, Channel::Beta) => "asterune-beta",
            (Os::Linux, Channel::Nightly) => "asterune-nightly",
            (_, Channel::Stable | Channel::Dev) => "Asterune",
            (_, Channel::Beta) => "Asterune Beta",
            (_, Channel::Nightly) => "Asterune Nightly",
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Macos,
    Linux,
}

impl Os {
    pub const fn current() -> Self {
        if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else {
            Os::Linux
        }
    }
}

impl Sdk {
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        let whole = text.trim();
        let Some((year, release)) = whole.split_once('.') else {
            return Err(ParseError(format!(
                "{whole:?} is not an SDK: expected YY.R, such as 26.1"
            )));
        };
        let year: u16 = number(year, "year", whole)?;
        let release: u16 = number(release, "release", whole)?;
        if !(20..100).contains(&year) {
            return Err(ParseError(format!(
                "{whole:?} is not an SDK: expected YY.R, such as 26.1"
            )));
        }
        Ok(Self { year, release })
    }
}

impl fmt::Display for Sdk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.year, self.release)
    }
}

impl std::str::FromStr for Sdk {
    type Err = ParseError;
    fn from_str(text: &str) -> Result<Self, ParseError> {
        Self::parse(text)
    }
}
