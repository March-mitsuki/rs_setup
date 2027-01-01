//! What the installer has to know about the game's files.

use std::path::{Path, PathBuf};
use std::{fs, io};

use rs_setup::InvalidPath;
use rs_setup_bundle::Component;

/// The program inside the install directory on Windows.
pub const PROGRAM: &str = "stk-code/build-x86_64/bin/supertuxkart.exe";

const DATA: &str = "stk-code/data";
/// Where the music and the tracks are. Some releases, such as 1.5-beta1, have
/// them in a directory of their own.
const ASSETS: [&str; 2] = ["stk-assets", DATA];

/// No challenge and no grand prix takes place here. `battleisland`, `stadium` and
/// `soccer_field` are always installed, so that there is a place for every kind
/// of game.
const ARENAS: [&str; 12] = [
    "alien_signal",
    "ancient_colosseum_labyrinth",
    "arena_candela_city",
    "cave",
    "hole_drop",
    "icy_soccer_field",
    "lasdunasarena",
    "lasdunassoccer",
    "oasis",
    "pumpkin_park",
    "temple",
    "xr_soccer",
];

/// Picks the files to install from a Windows release, which has the game for
/// several processors, and the debug symbols. The new directory `target` gets
/// links to them, so this takes no space.
pub fn prepare(release: &Path, target: &Path) -> io::Result<()> {
    let program = release.join(PROGRAM);
    if !program.is_file() {
        let message = format!("{} is missing", program.display());
        return Err(io::Error::new(io::ErrorKind::NotFound, message));
    }
    let program = Path::new(PROGRAM).parent().unwrap_or(Path::new(""));
    for dir in [program, DATA.as_ref(), assets(release)?.as_ref()] {
        // The assets may be in the data.
        if !target.join(dir).exists() {
            link(&release.join(dir), &target.join(dir))?;
        }
    }
    Ok(())
}

fn assets(dir: &Path) -> io::Result<&'static str> {
    let assets = ASSETS.into_iter();
    let mut assets = assets.filter(|assets| dir.join(assets).join("music").is_dir());
    assets.next().ok_or_else(|| {
        let message = format!("{} has no music directory", dir.display());
        io::Error::new(io::ErrorKind::NotFound, message)
    })
}

fn link(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type()?.is_dir() {
            link(&from, &to)?;
        } else if from.extension() != Some("pdb".as_ref()) && fs::hard_link(&from, &to).is_err() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// What can be left out of an app made by [`prepare`]. The game copes with both.
pub fn components(app: &Path) -> io::Result<Vec<Component>> {
    let path = |path: String| {
        let invalid = |e: InvalidPath| io::Error::new(io::ErrorKind::InvalidData, e);
        rs_setup::RelPath::new(path).map_err(invalid)
    };
    let assets = assets(app)?;
    let mut music = Vec::new();
    for entry in fs::read_dir(app.join(assets).join("music"))? {
        let name = PathBuf::from(entry?.file_name());
        // Without the directory itself, the game does not start.
        if name.extension() == Some("ogg".as_ref()) || name.extension() == Some("music".as_ref()) {
            music.push(path(format!("{assets}/music/{}", name.display()))?);
        }
    }
    music.sort();
    let arenas = ARENAS
        .iter()
        .map(|arena| format!("{assets}/tracks/{arena}"));
    // Other versions may have others.
    let arenas = arenas.filter(|arena| app.join(arena).exists());
    Ok(vec![
        Component {
            id: "music".into(),
            default: true,
            paths: music,
        },
        Component {
            id: "arenas".into(),
            default: true,
            paths: arenas.map(path).collect::<io::Result<_>>()?,
        },
    ])
}
