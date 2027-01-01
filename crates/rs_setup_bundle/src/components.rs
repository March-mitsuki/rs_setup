use std::path::Path;

use rs_setup_core::{Manifest, RelPath};

use crate::{Error, Result};

/// A part of the app that users can leave out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Component {
    /// Identifies it across versions, so it has to stay the same.
    pub id: String,
    /// Whether it is installed if the user does not say anything about it.
    pub default: bool,
    /// The files and directories that belong to it, relative to the app. A
    /// directory includes everything in it.
    pub paths: Vec<RelPath>,
}

/// Notes in a manifest from [`scan`](crate::scan) which entries belong to which
/// component.
pub fn add_components(manifest: &mut Manifest, components: &[Component]) -> Result<()> {
    if components.is_empty() {
        return Ok(());
    }
    let info = Path::new("Contents/Info.plist");
    let mut entries = manifest.entries.iter();
    if entries.any(|entry| Path::new(entry.path.as_str()) == info) {
        return Err(Error::ComponentsInApp);
    }
    for (i, component) in components.iter().enumerate() {
        let id = &component.id;
        let invalid = |problem: String| Error::Component {
            id: id.clone(),
            problem,
        };
        // The command line separates them with commas.
        if id.is_empty() || id.contains([',', ' ']) {
            return Err(invalid("has an invalid id".into()));
        }
        if components[..i].iter().any(|other| other.id == *id) {
            return Err(invalid("is there twice".into()));
        }
        for path in &component.paths {
            let path = Path::new(path.as_str());
            let mut found = false;
            for entry in &mut manifest.entries {
                // Compares whole parts, so `a` does not contain `ab`.
                if !Path::new(entry.path.as_str()).starts_with(path) {
                    continue;
                }
                found = true;
                match &entry.component {
                    Some(other) if other != id => {
                        let problem = format!("shares {} with {other:?}", entry.path);
                        return Err(invalid(problem));
                    }
                    _ => entry.component = Some(id.clone()),
                }
            }
            if !found {
                let problem = format!("has {}, which is not in the app", path.display());
                return Err(invalid(problem));
            }
        }
        let belongs = |entry: &rs_setup_core::Entry| entry.component.as_ref() == Some(id);
        if !manifest.entries.iter().any(belongs) {
            return Err(invalid("is empty".into()));
        }
        manifest.components.push(rs_setup_core::Component {
            id: id.clone(),
            default: component.default,
        });
    }
    Ok(())
}
