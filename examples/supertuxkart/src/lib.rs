//! An installer for [SuperTuxKart](https://supertuxkart.net), a game that knows
//! nothing about it. See the readme for how to try it.
//!
//! This is what the installer and the program that packs it have in common.

pub mod game;
pub mod server;

use rs_setup::{Definition, PublicKey, Result};

pub const ID: &str = "com.example.supertuxkart";
/// Not the game's name alone, so that nobody takes it for the official one.
pub const NAME: &str = "SuperTuxKart (rs_setup example)";

/// Where the installer downloads from, and the key it trusts. They are fixed when
/// it is built.
pub const URL_VARIABLE: &str = "SUPERTUXKART_URL";
pub const KEY_VARIABLE: &str = "SUPERTUXKART_KEY";

pub fn definition(key: &str) -> Result<Definition> {
    let definition = Definition::new(ID, NAME).public_key(PublicKey::new(key)?);
    #[cfg(windows)]
    let definition = {
        use rs_setup::RelPath;
        use rs_setup::os::windows::{DefinitionExt, Shortcut};
        definition
            .executable(RelPath::new(game::PROGRAM)?)
            .shortcut(Shortcut::StartMenu)
            .shortcut(Shortcut::Desktop)
    };
    Ok(definition)
}
