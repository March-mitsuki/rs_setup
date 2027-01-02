# SuperTuxKart example

[English](README.md) | [中文](README.zh.md)

An installer for a game that already exists, [SuperTuxKart](https://supertuxkart.net), and knows nothing about it. This example is for testing large files: the offline and online installers, delta updates and components.

The game's files are not in this repository. The installers are only for testing, so **please do not publish them**.

## Packing

1. Download the game from [its releases](https://github.com/supertuxkart/stk-code/releases) and unpack it. Take `-win.zip` on Windows and `-mac-signed.zip` on macOS. Each has about 750 MB.
2. Run the packer:

   ```sh
   cargo run -p supertuxkart --bin package_game -- --version 1.5.0 --game <path>
   ```

   `<path>` is the directory with `stk-code` on Windows, and `SuperTuxKart.app` on macOS.

The results are in `target/supertuxkart`:

| File | What it is for |
|---|---|
| `supertuxkart_1.5.0_setup.exe` (a `.dmg` on macOS) | The offline installer, with the whole game |
| `supertuxkart_1.5.0_online_setup.exe` (a `.dmg` on macOS) | The online installer, which downloads it |
| `server/` | The manifest and the pack to upload to a server |
| `secret.key` | The key, made the first time. A real project keeps it in a safe place |

## Installing online

The online installer downloads from `http://127.0.0.1:8000`, which `--url` of `package_game` changes. Start the local server, then run the installer:

```sh
cargo run -p example_tools --bin serve -- target/supertuxkart/server
```

## Upgrading

Pack the old version first. Then pack the new one and name the old one with `--previous`:

```sh
cargo run -p supertuxkart --bin package_game -- --version 1.5.0-beta1 --game <old>
cargo run -p supertuxkart --bin package_game -- --version 1.5.0 --previous 1.5.0-beta1 --game <new>
```

With the old version installed, the online installer of the new one only downloads what changed.

## Components

On Windows, the music and some of the arenas can be left out. Running the installer again adds or removes them. The game does not start without its `music` directory, even if that is empty, so the directory is always installed. So are all the tracks that grand prix and challenges use.

On macOS there are no components, because the signature of an `.app` covers every file.
