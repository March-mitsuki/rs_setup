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
- **detect** tells whether the app is not installed, older, the same or newer. A Receipt whose install directory is gone counts as not installed, for example after the user dragged the `.app` to the Trash.
- **plan** does not touch the system, so a UI can show the plan before the user confirms.
- **execute** works in the order given below.
- The **Journal** reaches the disk before each change. One found at startup means the last run crashed, and recovering from that comes before anything else.
- The **Receipt** records the version, the install directory and what each `Action` returned.

### Replacing the whole directory

**The install directory belongs to the installer.** Upgrading and repairing replace all of it with the new version, and uninstalling deletes all of it. Anything the app or the user put there is lost, so an app must keep its data elsewhere.

The rule is the same on every platform. On macOS the install directory is the `.app` itself, where a single extra file can break the signature, so nothing else would work there.

The order is:

1. Unpack the new version into a staging directory next to the install directory, and check the hashes.
2. Wait until no program runs from the install directory. If that takes too long, ask the `Observer`.
3. Replace the old directory with the new one.
4. Write shortcuts and registry entries, and record what was there before.
5. Apply each `Action` in turn.
6. Write the Receipt. The installation has now succeeded and is no longer rolled back.
7. Revert the `Action`s the new version no longer uses, and delete the old directory. If it cannot be deleted, leave it for the next run.

If any of the first six steps fails, the previous state is restored. During an upgrade both versions are on the disk.

### The install directory

- The default is `%LOCALAPPDATA%\<publisher>\<name>`, and on macOS `/Applications/<name>.app`, or `~/Applications` without write permission. An app can change the default in its `Definition`.
- The Windows default is also where some libraries keep app data, such as Rust's `directories`. An app has to either write its data elsewhere or change the default. The engine does not check this.
- A directory is replaced without asking only if it does not exist, is empty, or is ours according to the Receipt. Otherwise the plan reports a conflict, and the caller has to agree explicitly.
- When users choose a location, they choose the parent. The app's directory is created inside it.

### The installer's own files

The Receipt, the Journal and the uninstaller are kept outside the install directory, in a directory below `Locations::state` that is named after the app id. The default is `%LOCALAPPDATA%\rs_setup\<app id>` on Windows and `~/Library/Application Support/rs_setup/<app id>` on macOS.

- Only the developer can change `state`, not the user, because this is where the installer finds the Receipt that says where the app is.
- **Do not change `state` once an app has been released.** A new installer looks for the Receipt only in the new place. Without one it treats the app as not installed, and the old uninstaller stays behind. The engine cannot detect this.
- `state` must not be inside the install directory. The engine reports an error if it is.

### Custom actions

An `Action` does what copying files cannot, such as registering a driver.

- What `apply` returns is kept in the Receipt. On an upgrade it is given what the previous version returned.
- `revert` goes back to the previous version's state, or to never having been applied if there is none. Running it twice must be safe.
- An `Action` the new version no longer uses has to be declared as retired in the `Definition`. Otherwise no code is left to revert it, and the plan fails.
- Files that other programs keep in use for long, such as a shell extension's DLL loaded by Explorer, should be installed by an `Action` outside the install directory, with versions told apart by hash. On Windows, one file in use stops the whole directory from being replaced.

### Other rules

- If another program has taken over a URL scheme since, uninstalling leaves it alone.
- The engine opens no windows and asks no questions. When the directory is in use it asks the `Observer`, which decides to retry or abort.
- The engine blocks. The caller chooses the thread.
- Only one installer can run at a time for the same app.
- Downgrades are refused unless the caller agrees explicitly.
- Recovery is only guaranteed after the process was killed. Losing power is handled as well as possible, without a guarantee.
- Paths inside a payload are `RelPath`s, which cannot point outside the install directory.
- The common API holds only what means the same on every platform. The rest lives in `os::windows` and `os::macos`.

## Packaging

| | Windows | macOS |
|---|---|---|
| Output | A single `setup.exe` | A `.dmg` with the installer `.app` inside |
| Payload | Attached to the end of the exe | `Contents/Resources` |
| Signing order | Sign the uninstaller and put it in the payload, attach the payload, then sign the whole | Sign and notarize the inner app, pack it, then sign and notarize the outer one |

- On Windows the uninstaller is kept outside the install directory, with the Receipt. It is the same installer with a payload that has no files. A running program cannot delete itself but can move itself, so when uninstalling it moves to the temporary directory, where it stays behind.
- On Windows an installer should embed a manifest that asks for `asInvoker` and Common-Controls 6, as [the demo's build.rs](examples/demo/build.rs) does. Without it, a program with `setup` in its name may demand elevation.
- macOS has no place to uninstall from. Users drag the `.app` to the Trash, or run the installer with `--uninstall`.
- macOS may ask the user whether the installer may change other apps (App Management).
- Signing is done by a function of the project's own. The bundler only calls it at the right moments.
- The payload is streamed. It is not embedded with `include_bytes!`.
- Symlinks and executable bits must be kept, or macOS frameworks break.
- Compression starts with zstd. The format records the codec, and sizes will be compared with LZMA2.

## Scope of the first version

**Included:** installing, upgrading, repairing and uninstalling for the current user; rolling back failures; Windows shortcuts, the "Installed apps" entry, URL schemes and finding who uses a file; running a single command elevated; English, Chinese and Japanese; logs; an unattended command line.

**Not included:** installing for all users, moving an existing installation, downloading components, delta updates, multi-volume packages, a standalone CLI, Linux.

Checking for and downloading updates is up to the app. Once it has downloaded a new installer, it runs:

```text
setup.exe --silent --wait-pid <pid> --relaunch
```

The command line is parsed with clap, and `--help` lists all options. An app can add its own by putting `cli::Args` into its own type with `#[command(flatten)]`. An installer on Windows usually has no terminal, so the shell's `parse_args` shows errors and help in a native dialog.

On Linux, `rs_setup_bundle` will later produce a `.deb` and leave the files to dpkg.

## Testing

| Where | When | What |
|---|---|---|
| macOS, locally | Before pushing | All tests, the full run of the packaged demo, and how the shell looks |
| Windows on GitHub Actions | Pull requests and pushes to `main` | All tests. Also an install, upgrade and uninstall of the packaged demo, with the real registry and directories |
| A real x64 Windows PC | Before a release, by hand | The checklist below |

Wine and Windows virtual machines are not used. CI does not run macOS, so the tests have to be run locally before pushing.

On macOS, this checks that the Windows code compiles:

```sh
CC_x86_64_pc_windows_gnu=true AR_x86_64_pc_windows_gnu=true \
  cargo clippy --workspace --all-targets --all-features --target x86_64-pc-windows-gnu
```

The two variables skip zstd's C code, which checking the Rust code does not need.

The full run of the packaged demo is off by default and has to be started on its own. On macOS it only writes to a temporary directory. On Windows it uses the real registry and directories:

```sh
cargo test -p demo --test packaged -- --ignored
```

The file system is not mocked. Tests use temporary directories, passed in through `Locations`. They make the engine fail at every step, and also kill it at every step, to verify rolling back and recovering. On Windows they keep their registry entries under a temporary key, which they delete afterwards.

### Windows checklist before a release

- [x] Installing on a clean system works, and SmartScreen and the signature look right
- [x] The window looks right at 100% and 150% scaling, with no missing Chinese or Japanese glyphs
- [x] Upgrading while the app is running reports the files in use correctly
- [x] Answering No to the UAC prompt restores the previous state
- [x] Uninstalling from "Installed apps" leaves nothing behind
- [x] Migrating from an Inno Setup version of the same app works
- [x] A large app with a custom `Action` goes through every step

## To be verified

- Whether the window opens in virtual machines, over remote desktop and on old graphics cards. If it cannot, fall back to native dialogs.
- How the native dialogs look on macOS.
- Signing with a real certificate and notarizing on macOS. So far only ad-hoc signing has been tested.
