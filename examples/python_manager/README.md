# Python manager example

[English](README.md) | [中文](README.zh.md)

A small app with a window that installs many versions of Python side by side, and its installer. This example is for testing several installations, apps that update themselves, deep links, and archives that somebody else published.

It manages which versions are installed, not which one is used: there is no default version, `PATH` is left alone, and it does not manage packages or projects. The installers are only for testing, so **please do not publish them**.

## Running it without installing

```sh
cargo run -p python_manager -- --data examples/python_manager/sandbox
```

Run like this, it keeps everything in that directory. The Pythons come from [python-build-standalone](https://github.com/astral-sh/python-build-standalone) and have about 25 MB each. A manager that was started like this cannot update itself.

## Packing

```sh
cargo run -p python_manager --bin package_manager -- --version 1.0.0
```

The results are in `target/python_manager`:

| File | What it is for |
|---|---|
| `python_manager_1.0.0_setup.exe` (a `.dmg` on macOS) | The offline installer |
| `python_manager_1.0.0_online_setup.exe` (a `.dmg` on macOS) | The online installer, which downloads the manager |
| `server/` | The manifests and packs to upload to a server. `latest.manifest` is the one of the newest version, where the manager looks for updates |
| `secret.key` | The key, made the first time. A real project keeps it in a safe place |

## Updating itself

1. Pack 1.0.0 and install it.
2. Pack a new version and name the old one with `--previous`:

   ```sh
   cargo run -p python_manager --bin package_manager -- --version 1.1.0 --previous 1.0.0
   ```

3. Start the local server and open the manager, which then says that there is a new version:

   ```sh
   cargo run -p example_tools --bin serve -- target/python_manager/server
   ```

The address of the server is fixed when packing. `--url` changes it.

## Deep links

Once it is installed, `rs-setup-python://version/3.14` opens the manager at Python 3.14. A link never installs, upgrades or uninstalls anything.

## Compared with uv

Both install the same archives. For Python 3.14.10 on Windows, every file was compared, and apart from what is listed here they are the same.

| | This example | [uv](https://docs.astral.sh/uv/concepts/python-versions/) |
|---|---|---|
| Directories | One per minor version, which stays the same | One per patch version, and a link to the newest one |
| Upgrading | Replaces the directory, so programs that use it have to be closed first | Keeps the old patch version until the user uninstalls it |
| Packages installed into Python itself | Listed before an upgrade, and deleted once the user agrees | Stay in the old patch version |
| `EXTERNALLY-MANAGED` | Yes, and it says how to create a virtual environment | Yes |
| A `BUILD` file | No, the date of the build is in the receipt | Yes |
| sysconfig on macOS | Only the installation paths are corrected | The compiler and other settings too |
| libpython on macOS | Not changed | Its install name is corrected |
| Commands in `PATH`, the Windows registry | No | Yes |

## The code

| File | What is in it |
|---|---|
| [`src/pythons.rs`](src/pythons.rs) | Downloading, unpacking, installing, upgrading and uninstalling Pythons |
| [`src/offers.rs`](src/offers.rs) | Which versions can be installed |
| [`src/changes.rs`](src/changes.rs) | What is changed after unpacking |
| [`src/manager.rs`](src/manager.rs) | Updating and uninstalling the manager itself |
| [`src/instance.rs`](src/instance.rs) | Having one window only, and handing links to it |
| [`src/manager_window.rs`](src/manager_window.rs) | The manager's window |
| [`src/setup_window.rs`](src/setup_window.rs) | The installer's window, which only uses the core |
