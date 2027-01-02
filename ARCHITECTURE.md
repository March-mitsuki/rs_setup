# rs_setup architecture

[English](ARCHITECTURE.md) | [中文](ARCHITECTURE.zh.md)

rs_setup is a transactional install engine with an optional shell. Inno Setup is a reference for which features to cover, not for how to design them.

## Crates

| Crate | Purpose |
|---|---|
| `rs_setup` | The facade. Exports only the core by default; the `shell`, `fetch` and `archive` features add the shell, downloading and unpacking as `rs_setup::shell`, `rs_setup::fetch` and `rs_setup::archive` |
| `rs_setup_core` | The engine, the payload format and the platform code. Depends on neither a UI nor async |
| `rs_setup_shell` | The default shell, built on eframe and egui_component |
| `rs_setup_bundle` | Packaging: collects, compresses, assembles and calls the signing step. Runs only on a developer's machine or in CI |
| `rs_setup_fetch` | Downloads in parallel, resumes and retries. It blocks, and the HTTP client can be replaced |
| `rs_setup_archive` | Unpacks archives that others published, only `.tar.gz` for now |

The shell is a crate of its own because egui often has breaking releases, which should not affect those who only use the core. Downloading is a crate of its own because the core does not use the network, and unpacking because most apps have no use for it.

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
2. Install the runtimes that are missing.
3. Wait until no program runs from the install directory. If that takes too long, ask the `Observer`.
4. Replace the old directory with the new one.
5. Write shortcuts and registry entries, and record what was there before.
6. Apply each `Action` in turn.
7. Write the Receipt. The installation has now succeeded and is no longer rolled back.
8. Revert the `Action`s the new version no longer uses, and delete the old directory. If it cannot be deleted, leave it for the next run.

If any of the first seven steps fails, the previous state is restored, except that runtimes stay once they are installed. During an upgrade both versions are on the disk.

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

Changing `PATH` is also up to the app. An installation is only a directory, and whether its commands should be found everywhere, and which version wins when there are several, is something only the app knows. What is set while installing belongs in an `Action`, so that rolling back and uninstalling undo it.

### Other rules

- If another program has taken over a URL scheme since, uninstalling leaves it alone.
- The engine opens no windows and asks no questions. When the directory is in use it asks the `Observer`, which decides to retry or abort.
- The engine blocks. The caller chooses the thread.
- Only one installer can run at a time for the same app.
- Downgrades are refused unless the caller agrees explicitly.
- Recovery is only guaranteed after the process was killed. Losing power is handled as well as possible, without a guarantee.
- Paths inside a payload are `RelPath`s, which cannot point outside the install directory.
- The common API holds only what means the same on every platform. The rest lives in `os::windows` and `os::macos`.

## Online installation and delta updates

> This section belongs to 0.2, which is not released yet. See [ROADMAP.md](ROADMAP.md) for the progress.

```text
get the signed manifest → detect → plan → fetch → execute → Receipt
```

**fetch** is a new step. It only writes to a cache and does not touch the installed app. execute still needs no network, and still replaces the whole directory.

- The network cannot fail in the middle of a transaction. Rolling back does not lose what was downloaded.
- fetch can be cancelled, resumed, and run while the app is running, so downloading ahead of time needs nothing extra.
- fetch scans the installed files first, and then reports how much there is to download. Scanning a large directory takes time, so a plan only gives the size once installed.
- The cache is below `Locations::cache`, by default in `%LOCALAPPDATA%\rs_setup\<app id>\cache` or `~/Library/Caches/rs_setup/<app id>/cache`, and is emptied after installing or uninstalling. It can be deleted at any time, at the cost of downloading again.
- The core does not know where the files come from. It says which parts of which packs it needs, and checks and keeps what it is given. `rs_setup_fetch` downloads them, and a directory can be used as it is.
- `rs_setup_fetch` uses several connections at once. If one breaks or times out, or the server has a passing problem, it tries again and only gets what is still missing. If the server does not support Range or sends the wrong contents, it reports an error right away.
- HTTPS relies on the system's certificates. The ready-made client prefers to agree on keys with X25519MLKEM768, which withstands quantum computers. Whether it is used is also up to the server.
- fetch writes down where each installed chunk is, so execute does not search again. execute still checks every chunk it uses. If an installed file has changed since, or something in the cache is missing or damaged, it reports an error before changing the app, and fetching again gets what is missing now.

### Chunks

Files are cut into chunks based on their contents. Each chunk is identified by its SHA-256 and compressed on its own. The installer cuts the installed files in the same way, uses the chunks it already has, and downloads only the missing ones.

- Any old version can be upgraded directly, without a patch for every pair of versions.
- The old version's manifest is not needed, so apps installed by 0.1 can be upgraded. Files that were changed or damaged simply do not match, so repairing works the same way.
- Files that did not change are not copied. macOS clones them on APFS and Windows hard-links them; they are only copied where neither works.
- The uninstaller is always copied, because it may be the program that is running.
- With a hard link, the old and the new version are the same file. An `Action` that changes a file in the install directory has to write a new file and put it in place. Otherwise the old version is still changed after rolling back.
- In a large file that is compressed or encrypted as a whole, a small change may mean downloading most of it again. Apps should split such files, or leave them uncompressed.
- The algorithm is FastCDC in its 2020 version, with chunks from a quarter of the average size up to four times as large. It is part of the format and cannot change after a release. The average size can: it is an option when packing, a power of two from 64 KB to 4 MB, and the installer takes it from the signed manifest. Users hardly download more after a change, but the chunks in older packs are of little use, so that version has to upload almost everything again.
- There is no option to download an app as a whole, not even for small ones. Chunks that are next to each other in a pack are fetched in one request, so a first installation from one pack comes down to the same thing.

The default of 256 KB comes from upgrading SuperTuxKart 1.5-beta1 to 1.5, without debug symbols and for x86_64 only, which is 848 MB:

| Average size | Download | Manifest, compressed |
|---|---|---|
| 64 KB | 47.3 MB | 650 KB |
| **256 KB** | **51.5 MB** | **340 KB** |
| 1 MB | 56.2 MB | 272 KB |
| 4 MB | 63.1 MB | 259 KB |
| Comparing whole files | 63.1 MB | |

Upgrading it with the engine downloads the same 51.5 MB and gives exactly the new version.

Most of its files are small. Apps with very large files may do better with smaller chunks, which has not been measured.

### Publishing

The server only has to offer static files and support HTTP Range. Each version uploads a signed manifest and one pack, which holds only the chunks that the version before it does not have. Unchanged chunks still point to older packs, so a pack must not be deleted while anything refers to it.

One packaging run can produce three things:

- An **offline installer** that contains everything, as in 0.1
- An **online installer** that contains only the installer and downloads the rest. It always installs its own version, because it only has that version's `Action`s
- The **update files**: the manifest and the pack to upload to the server

An online installer carries the signed manifest of its version, so it does not have to download that first. The server's URL is in the installer's code. On Windows the uninstaller is almost the same program as the installer, so the parts they share are taken from the installer instead of downloaded.

### Trust

- Code signing covers the whole offline installer, but not what is downloaded, so the manifest has a signature of its own. The public key is in the `Definition`. There can be several, so that a key can be replaced.
- Keys and signatures are those of [minisign](https://jedisct1.github.io/minisign/) 2, with SLH-DSA-SHA2-128s only. Keys stay in released installers for years, so they have to withstand quantum computers, and SLH-DSA relies on nothing but the hash function. Ed25519 keys are refused. The signatures are larger and slower to make, which does not matter for one per version.
- The signature is inside the manifest file, so the two cannot get out of step on the server. Signing is up to a function of the project's own, like code signing, and rs_setup never sees the private key.
- The signature covers the app id, the version and the hashes of all chunks. Nothing in a manifest is used before its signature is verified, and every chunk is checked before it is used.
- If someone replays an old manifest, refusing downgrades by default stops it from being installed, but the user does not get to see the new version.

### Updating itself

An update is carried out by the **new version's installer**, because only that has the new version's `Action`s. The app fetches the new version, which includes its installer, starts the installer and exits. The installer then waits, replaces the app and starts it again:

```rust
let setup = Setup::from_release(definition, &manifest, locations)?;
let update = setup.fetch_update(observer)?; // The app goes on working.
update.command().spawn()?; // Then it quits.
```

- The installer has to call `Setup::with_args`. That reads the manifest the app has downloaded, checks its signature again, and wants the same version as the installer's own.
- If any step fails, the old version is started again. Users do not see the installer, so the app should have it write down the reason with `--log`.
- On Windows the installer is the program that is left behind as the uninstaller. For an update, a copy runs from the cache. It cannot delete itself, so it stays until the next time something is installed or uninstalled.
- On macOS the bundler can put the installer into the app, at `Contents/Helpers/Installer.app`. An update runs a copy of it, and the app can use it to uninstall itself. This changes the `.app`, so it is only for apps you sign yourself. Apps that others have signed go on using the `.dmg`.

When to check for updates, staged rollouts and release channels are up to the app.

### Components and runtimes

- **Components** are optional parts of the app itself, such as language packs. The manifest says which component each file belongs to, `Options` say which to add or remove, and the Receipt records which are installed. Adding or removing one means installing again with other options, which are `--with` and `--without` on the command line. Upgrading keeps the choice, and components that are new get the developer's default.
- An `.app` cannot have components: its signature covers every file, so leaving one out breaks it. The bundler reports an error. On macOS, optional content has to be an installation of its own, in a directory outside the `.app`.
- **Runtimes** are other people's installers, such as VC++. The `Definition` gives the URL, the size and the hash. fetch downloads it, and it is run before the app is replaced, unless a function of the developer's finds that it is already there. If it needs a restart, the user is told, and nothing restarts by itself. Other programs may use it too, so it stays when the app is uninstalled or installing the app fails.
- Offline installers do not contain runtimes, so one that is missing is still downloaded.

### Managing several installations

One program can manage many pieces of content, such as several versions of a language. Each has its own id, Receipt and install directory, and is upgraded, rolled back and uninstalled on its own.

- On macOS such an install directory can be a plain directory instead of an `.app`. The `Definition` has to say so.
- `Locations::app_ids` lists what is installed. `Setup::for_installed` can look at it, recover it and uninstall it without the files to install it.
- The content can come from a `.tar.gz` that someone else published. The archive is downloaded as a whole, without chunks. It is checked and unpacked, `Manifest::scan` makes a manifest from the result, and everything continues as usual. A program can change what was unpacked before it makes the manifest.
- Unpacking refuses paths and links that lead outside the directory, and device files.
- Such an archive is only as trustworthy as the place its hash comes from. Signed manifests do not cover it.
- Downloading can also be used on its own. It only needs a URL, a size and a hash. The server can be asked for the size if it is not known.

## Packaging

| | Windows | macOS |
|---|---|---|
| Output | A single `setup.exe` | A `.dmg` with the installer `.app` inside |
| Payload | Attached to the end of the exe | `Contents/Resources` |
| Signing order | Sign the uninstaller and put it in the payload, attach the payload, then sign the whole | Sign and notarize the inner app, after the installer in it if there is one, pack it, then sign and notarize the outer one |

- On Windows the uninstaller is kept outside the install directory, with the Receipt. It is the same installer with a payload that has no files. A running program cannot delete itself but can move itself, so when uninstalling it moves to the temporary directory, where it stays behind.
- On Windows an installer should embed a manifest that asks for `asInvoker` and Common-Controls 6, as [the demo's build.rs](examples/demo/build.rs) does. Without it, a program with `setup` in its name may demand elevation.
- macOS has no place to uninstall from. Users drag the `.app` to the Trash, or run the installer with `--uninstall`. An app that carries its installer can offer it too.
- macOS may ask the user whether the installer may change other apps (App Management).
- Signing is done by a function of the project's own. The bundler only calls it at the right moments.
- The payload is streamed. It is not embedded with `include_bytes!`.
- Symlinks and executable bits must be kept, or macOS frameworks break.
- Compression starts with zstd. The format records the codec, and sizes will be compared with LZMA2.

## Scope

The aim is to provide everything a modern installer needs underneath, plus a shell that can be customized. rs_setup provides the mechanisms, and the app decides the policy.

**In 0.1:** installing, upgrading, repairing and uninstalling for the current user; rolling back failures; Windows shortcuts, the "Installed apps" entry, URL schemes and finding who uses a file; running a single command elevated; English, Chinese and Japanese; logs; an unattended command line.

**Added in 0.2:** downloading, delta updates, online installers, components, runtimes, apps that update themselves, and managing several installations.

**Not for now:** installing for all users, moving an existing installation, multi-volume packages, a standalone CLI, Linux.

An app can also download a complete new installer itself, and then run:

```text
setup.exe --silent --wait-pid <pid> --relaunch
```

The command line is parsed with clap, and `--help` lists all options. An app can add its own by putting `cli::Args` into its own type with `#[command(flatten)]`. An installer on Windows usually has no terminal, so the shell's `parse_args` shows errors and help in a native dialog.

On Linux, `rs_setup_bundle` will later produce a `.deb` and leave the files to dpkg.

## Testing

| Where | When | What |
|---|---|---|
| macOS, locally | Before pushing | All tests, the full runs of the packaged demo and Python manager, and how the windows look |
| Windows on GitHub Actions | Pull requests and pushes to `main` | All tests. Also an install, upgrade and uninstall of the packaged demo and Python manager, with the real registry and directories |
| A real x64 Windows PC | Before a release, by hand | The checklist below |

The download tests for 0.2 use a local server and do not reach the internet. Delta updates of large files are tested locally with a real open source game, whose files go into neither the repository nor CI.

Wine and Windows virtual machines are not used. CI does not run macOS, so the tests have to be run locally before pushing.

On macOS, this checks that the Windows code compiles:

```sh
CC_x86_64_pc_windows_gnu=true AR_x86_64_pc_windows_gnu=true \
  cargo clippy --workspace --all-targets --all-features --target x86_64-pc-windows-gnu
```

The two variables skip zstd's C code, which checking the Rust code does not need.

The full runs are off by default and have to be started on their own. On macOS they only write to a temporary directory. On Windows they use the real registry and directories:

```sh
cargo test -p demo --test packaged -- --ignored
cargo test -p python_manager --test packaged -- --ignored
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
- Whether a copy of the installer inside an app runs on macOS when it is signed with a real certificate.
