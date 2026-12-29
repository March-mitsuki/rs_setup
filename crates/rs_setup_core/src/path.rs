use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A path inside the install directory, written with `/` on every platform.
///
/// It can never leave that directory: absolute paths, `..`, and names Windows
/// reads specially are rejected on every platform, so a manifest is portable.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelPath(String);

#[derive(Debug, thiserror::Error)]
#[error("invalid relative path {0:?}")]
pub struct InvalidPath(pub String);

impl RelPath {
    pub fn new(path: impl Into<String>) -> Result<Self, InvalidPath> {
        let path = path.into();
        if path.split('/').all(valid_component) {
            Ok(Self(path))
        } else {
            Err(InvalidPath(path))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn under(&self, root: &Path) -> PathBuf {
        let mut path = root.to_path_buf();
        path.extend(self.0.split('/'));
        path
    }

    /// Whether a symlink at this path that points to `target` stays inside the
    /// root all the way.
    pub fn contains_link(&self, target: &str) -> bool {
        let mut depth = self.0.split('/').count() - 1;
        for component in target.split('/') {
            match component {
                "." => {}
                ".." if depth > 0 => depth -= 1,
                ".." => return false,
                name if valid_component(name) => depth += 1,
                _ => return false,
            }
        }
        true
    }
}

fn valid_component(name: &str) -> bool {
    // Windows drops trailing dots and spaces, and `:` starts a drive or a stream.
    let special = |c: char| c.is_control() || r#"\:*?"<>|"#.contains(c);
    !name.is_empty() && !name.ends_with(['.', ' ']) && !name.contains(special) && !reserved(name)
}

fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
    })
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for RelPath {
    type Error = InvalidPath;
    fn try_from(path: String) -> Result<Self, InvalidPath> {
        Self::new(path)
    }
}

impl From<RelPath> for String {
    fn from(path: RelPath) -> Self {
        path.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_paths_inside_the_root() {
        for path in [
            "app.exe",
            "Demo.app/Contents/MacOS/demo",
            ".hidden",
            "字幕/a b.txt",
        ] {
            assert!(RelPath::new(path).is_ok(), "{path}");
        }
    }

    #[test]
    fn rejects_paths_that_escape_or_change_meaning() {
        for path in [
            "", "/etc", "../a", "a/../b", "a//b", "a/", "./a", r"a\b", "C:/a", "a:stream", "a.",
            "a ", "NUL", "con.txt", "COM1", "a\0b",
        ] {
            assert!(RelPath::new(path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn links_stay_inside() {
        let link = RelPath::new("a/b/link").unwrap();
        for target in ["c", "../c", "../../c", "./c/d", "../b/../../c"] {
            assert!(link.contains_link(target), "{target}");
        }
        for target in [
            "",
            "/c",
            "../../../c",
            "../../../a/c",
            "c//d",
            r"..\..\..\c",
        ] {
            assert!(!link.contains_link(target), "{target:?}");
        }
    }

    #[test]
    fn deserializing_validates() {
        assert!(serde_json::from_str::<RelPath>(r#""../a""#).is_err());
    }
}
