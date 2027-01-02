//! Which versions of Python there are, from the list that
//! [astral-sh/versions](https://github.com/astral-sh/versions) publishes for
//! python-build-standalone.
//!
//! The list has all releases ever made, newest first and one version per line. It is
//! over 20 MB, so only its start is read, until the newest release is complete.

use semver::Version;
use serde::Deserialize;

use crate::{Minor, Problem, Result};

pub const LIST: &str =
    "https://raw.githubusercontent.com/astral-sh/versions/main/v1/python-build-standalone.ndjson";

#[cfg(all(windows, target_arch = "x86_64"))]
pub const PLATFORM: &str = "x86_64-pc-windows-msvc";
#[cfg(all(windows, target_arch = "aarch64"))]
pub const PLATFORM: &str = "aarch64-pc-windows-msvc";
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub const PLATFORM: &str = "aarch64-apple-darwin";
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
pub const PLATFORM: &str = "x86_64-apple-darwin";
#[cfg(not(any(windows, target_os = "macos")))]
pub const PLATFORM: &str = "none";

/// Ready to run, and without debug symbols.
const VARIANT: &str = "install_only_stripped";

/// A Python that can be installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub minor: Minor,
    /// With the date of the build, such as 3.14.2+20261215. The same version is built
    /// again when something in it, such as OpenSSL, was fixed.
    pub version: Version,
    pub url: String,
    pub sha256: String,
}

#[derive(Deserialize)]
struct Row {
    version: String,
    artifacts: Vec<Artifact>,
}

#[derive(Deserialize)]
struct Artifact {
    platform: String,
    variant: String,
    url: String,
    archive_format: String,
    sha256: String,
}

/// The versions in the newest release, newest first, or `None` if more of the list is
/// needed. `whole` says that there is no more.
pub fn parse(start: &[u8], whole: bool) -> Result<Option<Vec<Offer>>> {
    let complete = match start.iter().rposition(|byte| *byte == b'\n') {
        _ if whole => start,
        Some(end) => &start[..end],
        None => return Ok(None),
    };
    let wrong = |error: &dyn std::fmt::Display| Problem::List(error.to_string());
    let mut newest = None;
    let mut offers = Vec::<Offer>::new();
    let mut finished = whole;
    for line in complete.split(|byte| *byte == b'\n') {
        if line.trim_ascii().is_empty() {
            continue;
        }
        let row: Row = serde_json::from_slice(line).map_err(|e| wrong(&e))?;
        let (_, build) = row.version.split_once('+').ok_or_else(|| {
            let version = &row.version;
            wrong(&format_args!("{version:?} has no date"))
        })?;
        if *newest.get_or_insert_with(|| build.to_owned()) != build {
            finished = true;
            break;
        }
        // Previews look like 3.15.0a1, which is not a version to semver.
        let Ok(version) = row.version.parse::<Version>() else {
            continue;
        };
        let Some(minor) = Minor::of(&version).filter(|_| version.pre.is_empty()) else {
            continue;
        };
        let artifact = row.artifacts.into_iter().find(|artifact| {
            artifact.platform == PLATFORM
                && artifact.variant == VARIANT
                && artifact.archive_format == "tar.gz"
        });
        offers.extend(artifact.map(|artifact| Offer {
            minor,
            version,
            url: artifact.url,
            sha256: artifact.sha256,
        }));
    }
    if !finished {
        return Ok(None);
    }
    if newest.is_none() {
        return Err(wrong(&"it is empty"));
    }
    offers.sort_by(|a, b| b.version.cmp(&a.version));
    offers.dedup_by_key(|offer| offer.minor);
    Ok(Some(offers))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(version: &str) -> String {
        let artifact = |platform: &str, variant: &str| {
            format!(
                r#"{{"platform":"{platform}","variant":"{variant}","archive_format":"tar.gz",
                    "url":"https://example.com/{version}_{platform}_{variant}","sha256":"00"}}"#
            )
            .replace('\n', "")
        };
        let artifacts = [
            artifact("sparc-sun-solaris", VARIANT),
            artifact(PLATFORM, "freethreaded+install_only_stripped"),
            artifact(PLATFORM, VARIANT),
        ];
        let artifacts = artifacts.join(",");
        format!(r#"{{"version":"{version}","date":"x","artifacts":[{artifacts}]}}"#) + "\n"
    }

    fn versions(list: &str, whole: bool) -> Option<Vec<String>> {
        let offers = parse(list.as_bytes(), whole).unwrap()?;
        Some(offers.iter().map(|o| o.version.to_string()).collect())
    }

    #[test]
    fn only_the_newest_release_counts() {
        let new = ["3.16.0a3", "3.9.20", "3.15.3", "3.15.2"].map(|v| row(&format!("{v}+20261215")));
        let list = new.concat() + &row("3.15.3+20261211") + &row("3.8.1+20261211");
        let expected = ["3.15.3+20261215", "3.9.20+20261215"].map(String::from);
        assert_eq!(versions(&list, true), Some(expected.into()));
        // As soon as the next release begins, this one is complete.
        let enough = new.concat() + &row("3.15.3+20261211");
        assert_eq!(versions(&enough, false), Some(expected_of(&enough)));
        assert_eq!(versions(&enough[..enough.len() - 1], false), None);
        assert_eq!(versions(&new.concat(), false), None);
        assert_eq!(versions("{\"ver", false), None);

        let offer = &parse(list.as_bytes(), true).unwrap().unwrap()[0];
        let url = format!("https://example.com/3.15.3+20261215_{PLATFORM}_{VARIANT}");
        assert_eq!(offer.url, url);
    }

    fn expected_of(list: &str) -> Vec<String> {
        versions(list, true).unwrap()
    }

    #[test]
    fn nonsense_is_an_error() {
        for list in [
            "",
            "<html>",
            "{}",
            "{\"version\":\"3.14.0\",\"artifacts\":[]}",
        ] {
            assert!(parse(list.as_bytes(), true).is_err(), "{list}");
        }
    }
}
