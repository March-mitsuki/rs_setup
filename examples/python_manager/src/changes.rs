//! What is changed in a Python after unpacking it. Everything else is exactly what is
//! in the archive.

use std::fs;
use std::path::{Path, PathBuf};

use crate::{Minor, Problem, Result};

/// Tells pip and others not to install packages into this Python. See
/// <https://packaging.python.org/en/latest/specifications/externally-managed-environments/>.
const MANAGED: &str = "EXTERNALLY-MANAGED";
const MANAGED_CONTENTS: &str = "\
[externally-managed]
Error=This Python belongs to rs_setup Python Manager, and upgrading it deletes the
    packages in it. Create a virtual environment instead:

        python -m venv .venv
";

/// The program to run, below the directory of a Python.
pub fn program(minor: Minor) -> String {
    match cfg!(windows) {
        true => "python.exe".into(),
        false => format!("bin/python{minor}"),
    }
}

fn library(dir: &Path, minor: Minor) -> PathBuf {
    match cfg!(windows) {
        true => dir.join("Lib"),
        false => dir.join(format!("lib/python{minor}")),
    }
}

/// Packages installed into this Python itself, which an upgrade deletes. What came
/// with Python does not count.
pub fn packages(dir: &Path, minor: Minor) -> Vec<String> {
    let entries = fs::read_dir(library(dir, minor).join("site-packages"));
    let mut packages = Vec::new();
    for entry in entries.into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let name = name.strip_suffix(".dist-info");
        let Some((name, version)) = name.and_then(|name| name.rsplit_once('-')) else {
            continue;
        };
        let bundled = name == "pip" || name == "setuptools" && minor.minor < 12;
        if !bundled {
            packages.push(format!("{name} {version}"));
        }
    }
    packages.sort_by_key(|name| name.to_lowercase());
    packages
}

/// Changes what was unpacked to `dir`, before it is installed to `target`.
pub fn apply(dir: &Path, minor: Minor, target: &Path) -> Result<()> {
    let library = library(dir, minor);
    let managed = library.join(MANAGED);
    fs::write(&managed, MANAGED_CONTENTS).map_err(Problem::io(managed))?;
    if cfg!(windows) {
        return Ok(());
    }
    for entry in fs::read_dir(&library).map_err(Problem::io(&library))? {
        let path = entry.map_err(Problem::io(&library))?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with("_sysconfigdata_") && name.ends_with(".py") {
            let contents = fs::read_to_string(&path).map_err(Problem::io(&path))?;
            let contents = move_prefix(&contents, &target.to_string_lossy());
            fs::write(&path, contents).map_err(Problem::io(&path))?;
        }
    }
    Ok(())
}

/// It was built for `/install`, and extensions are compiled with the paths and flags
/// that are written down here. They are strings in a Python file.
fn move_prefix(contents: &str, prefix: &str) -> String {
    const BUILT_FOR: &str = "/install";
    let mut escaped = String::new();
    for c in prefix.chars() {
        if matches!(c, '\\' | '\'' | '"') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    let mut moved = String::with_capacity(contents.len());
    let mut rest = contents;
    while let Some(at) = rest.find(BUILT_FOR) {
        let (before, after) = (&rest[..at], &rest[at + BUILT_FOR.len()..]);
        moved.push_str(before);
        // Only a whole path, such as in "-I/install/include", but not
        // "/usr/install" or "/installer".
        let flag = before.ends_with("-I") || before.ends_with("-L");
        let starts = flag || before.ends_with([' ', '\'', '"', '=', ':', ',']);
        let ends = after.is_empty() || after.starts_with(['/', ' ', '\'', '"', ':', ',']);
        moved.push_str(if starts && ends { &escaped } else { BUILT_FOR });
        rest = after;
    }
    moved.push_str(rest);
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_prefix_is_moved() {
        let before = "\
{'BINDIR': '/install/bin',
 'CFLAGS': '-I/install/include -L/install/lib -O3 '
           '/install',
 'LIBDIR': \"/install/lib\",
 'OTHER': '/usr/install/bin /installer $(x)/install/y --prefix=/install',
 'NUMBER': 1}";
        let after = "\
{'BINDIR': '/o\\'x/3.14/bin',
 'CFLAGS': '-I/o\\'x/3.14/include -L/o\\'x/3.14/lib -O3 '
           '/o\\'x/3.14',
 'LIBDIR': \"/o\\'x/3.14/lib\",
 'OTHER': '/usr/install/bin /installer $(x)/install/y --prefix=/o\\'x/3.14',
 'NUMBER': 1}";
        assert_eq!(move_prefix(before, "/o'x/3.14"), after);
    }

    #[test]
    fn packages_of_the_user_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let minor: Minor = "3.14".parse().unwrap();
        assert!(packages(dir.path(), minor).is_empty());
        let site = library(dir.path(), minor).join("site-packages");
        for name in ["pip-26.1", "setuptools-80.0", "six-1.17.0", "Black-26.1b2"] {
            fs::create_dir_all(site.join(format!("{name}.dist-info"))).unwrap();
        }
        fs::create_dir(site.join("six")).unwrap();
        let found = packages(dir.path(), minor);
        assert_eq!(found, ["Black 26.1b2", "setuptools 80.0", "six 1.17.0"]);
        // This one came with setuptools.
        let old: Minor = "3.11".parse().unwrap();
        let site = library(dir.path(), old).join("site-packages");
        fs::create_dir_all(site.join("setuptools-80.0.dist-info")).unwrap();
        let found = packages(dir.path(), old);
        assert!(!found.contains(&"setuptools 80.0".into()), "{found:?}");
    }
}
