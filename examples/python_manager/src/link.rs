//! Minor versions of Python, and links to them.

use std::fmt;
use std::str::FromStr;

use semver::Version;

use crate::SCHEME;

/// A minor version such as 3.14, which has one directory for all its patch versions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Minor {
    pub major: u8,
    pub minor: u8,
}

impl Minor {
    pub fn of(version: &Version) -> Option<Self> {
        Some(Self {
            major: version.major.try_into().ok()?,
            minor: version.minor.try_into().ok()?,
        })
    }

    /// For the engine, which wants a name like `com.example.app`.
    pub fn id(self) -> String {
        format!("python.{self}")
    }

    pub fn from_id(id: &str) -> Option<Self> {
        id.strip_prefix("python.")?.parse().ok()
    }

    /// Any web page can have such a link, so it only says what to show.
    pub fn from_link(link: &str) -> Option<Self> {
        let rest = link.strip_prefix(SCHEME)?.strip_prefix("://version/")?;
        rest.strip_suffix('/').unwrap_or(rest).parse().ok()
    }
}

impl fmt::Display for Minor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

impl FromStr for Minor {
    type Err = ();

    /// Takes nothing but the way it is displayed, so neither `3.014` nor `+3.14`.
    fn from_str(text: &str) -> Result<Self, ()> {
        let (major, minor) = text.split_once('.').ok_or(())?;
        let parsed = Self {
            major: major.parse().map_err(drop)?,
            minor: minor.parse().map_err(drop)?,
        };
        (parsed.to_string() == text).then_some(parsed).ok_or(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_only_name_a_version() {
        let minor = |major, minor| Some(Minor { major, minor });
        let link = Minor::from_link;
        assert_eq!(link("rs-setup-python://version/3.14"), minor(3, 14));
        // Some browsers add this.
        assert_eq!(link("rs-setup-python://version/3.9/"), minor(3, 9));
        for wrong in [
            "",
            "rs-setup-python://",
            "rs-setup-python://version/",
            "rs-setup-python://version/3",
            "rs-setup-python://version/3.14.1",
            "rs-setup-python://version/3.014",
            "rs-setup-python://version/+3.14",
            "rs-setup-python://version/3.999",
            "rs-setup-python://version/3.14/install",
            "rs-setup-python://version/3.14?install",
            "rs-setup-python://version/../3.14",
            "rs-setup-python://install/3.14",
            "https://version/3.14",
            "--uninstall",
        ] {
            assert_eq!(link(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn ids_go_both_ways() {
        let minor = Minor {
            major: 3,
            minor: 14,
        };
        assert_eq!(Minor::from_id(&minor.id()), Some(minor));
        assert_eq!(Minor::from_id("com.example.app"), None);
    }
}
