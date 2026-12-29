# rs_setup architecture

[English](ARCHITECTURE.md) | [中文](ARCHITECTURE.zh.md)

rs_setup is a transactional install engine with an optional shell. Inno Setup is a reference for which features to cover, not for how to design them.

## Crates

| Crate | Purpose |
|---|---|
| `rs_setup` | The facade. Exports only the core by default; the `shell` feature adds the shell as `rs_setup::shell` |
| `rs_setup_core` | The engine, the payload format and the platform code. Depends on neither a UI nor async |
| `rs_setup_shell` | The default shell, built on eframe and egui_component |
| `rs_setup_bundle` | Packaging: collects, compresses, assembles and calls the signing step. Runs only on a developer's machine or in CI |

The shell is a crate of its own because egui often has breaking releases, which should not affect those who only use the core.

## One installation

```text
Definition + Payload → detect → plan → execute → Receipt
                                          └ Journal (undone after a failure or crash)
```

- The **Definition** is written in Rust and describes the app itself. The file list, hashes and version come from the payload's **Manifest**, so they are never written twice.
- **detect** tells whether the app is not installed, older, the same or newer.
- **plan** does not touch the system, so a UI can show the plan before the user confirms.
- **execute** first unpacks the files into a staging directory on the same volume and checks their hashes, then replaces them one by one.
- The **Journal** reaches the disk before each change. One found at startup means the last run crashed, and it is undone from last to first.
- The **Receipt** records what was installed. Upgrading and uninstalling remove only the paths listed in it.

### Rules

- The engine opens no windows and asks no questions. When a file is in use it asks the `Observer`, which decides to retry, defer or abort.
- The engine blocks. The caller chooses the thread.
- A file whose content is already right is not rewritten, even if it is in use.
- Nothing outside the Receipt is deleted, so data the app keeps in its install directory is safe.
- Paths inside a payload are `RelPath`s, which cannot point outside the install directory.
- What a custom `Action` returns is kept in the Receipt, so that later versions can revert it. Running `revert` twice must be safe.
- The common API holds only what means the same on every platform. The rest lives in `os::windows` and `os::macos`.

## Packaging

| | Windows | macOS |
|---|---|---|
| Output | A single `setup.exe` | A `.dmg` with the installer `.app` inside |
| Payload | Attached to the end of the exe | `Contents/Resources` |
| Default location | `%LOCALAPPDATA%\<publisher>\<name>` | `/Applications`, or `~/Applications` without permission |
| Signing order | Sign the uninstaller and put it in the payload, attach the payload, then sign the whole | Sign and notarize the inner app, pack it, then sign and notarize the outer one |

- The payload is streamed. It is not embedded with `include_bytes!`.
- Symlinks and executable bits must be kept, or macOS frameworks break.
- Compression starts with zstd. The format records the codec, and sizes will be compared with LZMA2 on a real app.

## Scope of the first version

**Included:** installing, upgrading, repairing and uninstalling for the current user; rolling back failures; Windows shortcuts, the "Installed apps" entry, URL schemes and finding who uses a file; running a single command elevated; English, Chinese and Japanese; logs; an unattended command line.

**Not included:** installing for all users, moving an existing installation, downloading components, delta updates, multi-volume packages, a standalone CLI, Linux.

Checking for and downloading updates is up to the app. Once it has downloaded a new installer, it runs:

```text
setup.exe --silent --wait-pid <pid> --relaunch
```

On Linux, `rs_setup_bundle` will later produce a `.deb` and leave the files to dpkg.

## Testing

| Where | When | What |
|---|---|---|
| macOS, locally | Before pushing | All tests, and how the shell looks |
| Windows on GitHub Actions | Pull requests and pushes to `main` | All tests. Once the engine works, also an unattended install, upgrade and uninstall of the demo |
| A real x64 Windows PC | Before a release, by hand | The checklist below |

Wine and Windows virtual machines are not used. CI does not run macOS, so the tests have to be run locally before pushing.

On macOS, this checks that the Windows code compiles:

```sh
cargo check --workspace --all-features --target x86_64-pc-windows-gnu
```

The file system is not mocked. Tests use temporary directories, passed in through `Locations`. The engine must allow a failure to be injected at every step, to verify rolling back.

### Windows checklist before a release

- [ ] Installing on a clean system works, and SmartScreen and the signature look right
- [ ] The window looks right at 100% and 150% scaling, with no missing Chinese or Japanese glyphs
- [ ] Upgrading while the app is running reports the files in use correctly
- [ ] Answering No to the UAC prompt restores the previous state
- [ ] Uninstalling from "Installed apps" leaves nothing behind
- [ ] Migrating from an Inno Setup version of the same app works
- [ ] A large real app with a custom `Action` goes through every step

## Progress

Done: scanning files into a manifest, path validation, detect, plan, reading and writing Receipts, command-line parsing, and the shell's page flow.

Every other entry point returns `Error::NotImplemented`. Next, in this order:

1. The engine's execute and uninstall, with rollback, crash recovery and fault injection.
2. The Windows and macOS platform code, side by side.
3. Packaging.
4. Trying it with a real app, on Windows first and then macOS.

## To be verified

- Whether the window opens in virtual machines, over remote desktop and on old graphics cards. If it cannot, fall back to native dialogs.
- Windows may demand elevation because a file name contains `setup` (error 740), which would affect `cargo test`. If so, embed an `asInvoker` manifest in the executables.
